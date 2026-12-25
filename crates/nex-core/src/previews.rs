//! Small copies of files: a thumbnail for lists and, for pictures, a larger copy that fills a screen.
//!
//! Many are packed into one message, because Telegram limits the number of messages far more than their size. All
//! thumbnails of a pack come first, so one read brings a whole screen of them. In an encrypted vault every copy is
//! sealed on its own with the vault key. A journal entry says which file is where ([`Op::Previews`]).
use crate::crypto;
use crate::engine::{Inner, Kind, safe_id};
use crate::model::*;
use crate::remote::*;
use crate::sync::S;
use anyhow::{Result, anyhow};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinSet;

/// Files per pack. Their journal entry has to fit in one message.
pub const PACK: usize = 36;
const PACK_BYTES: usize = 12 << 20;
/// Pictures smaller than this are quick to load as they are.
const SMALL: u64 = 400 << 10;
/// Originals up to this size may be downloaded just to make a thumbnail.
pub(crate) const THUMB_FROM: u64 = 3 << 20;

type Copies = (Option<Vec<u8>>, Option<Vec<u8>>);

impl Inner {
    pub(crate) fn preview_path(&self, id: &str) -> PathBuf {
        self.dir.join("previews").join(format!("{id}.jpg"))
    }

    /// The original, if this device already has it. `any`: also at an address only the system can open.
    pub(crate) fn local(&self, it: &Item, any: bool) -> Option<PathBuf> {
        let kept = self.dir.join("cache").join(&it.id).join(safe_name(&it.name));
        if safe_id(&it.id) && std::fs::metadata(&kept).is_ok_and(|m| m.len() == it.size) {
            return Some(kept);
        }
        let (path, size, mt) = self.store.source(&it.id).ok()??;
        let p = PathBuf::from(path);
        let same = size == it.size && (any || p.is_absolute()) && (self.hooks.os.stat)(&p).is_ok_and(|s| s == (size, mt));
        same.then_some(p)
    }

    /// Reads any range of a message.
    pub(crate) async fn span(&self, msg: i32, from: u64, len: u64) -> Result<Vec<u8>> {
        const K: u64 = 1024;
        const M: u64 = 1 << 20;
        let (start, end) = (from / K * K, from + len);
        let (mut at, mut out) = (start, Vec::with_capacity((end - start) as usize));
        while at < end {
            // Telegram never serves a range that crosses a megabyte.
            let n = (end - at).div_ceil(K) * K;
            let n = n.min(WIRE_CHUNK).min(M - at % M);
            let b = self.call(Kind::View, || self.remote.read_at(msg, at, n as u32)).await?;
            let short = (b.len() as u64) < n;
            out.extend(b);
            at += n;
            if short {
                break;
            }
        }
        let a = (from - start) as usize;
        Ok(out.get(a..a + len as usize).ok_or_else(|| anyhow!("pack"))?.to_vec())
    }

    fn unseal(&self, id: &str, enc: bool, b: &[u8]) -> Option<Vec<u8>> {
        if !enc {
            return Some(b.to_vec());
        }
        let k = (*self.key.lock())?;
        let p = crypto::open(&k, b)?;
        // The file ID inside proves that the copy belongs to this file.
        Some(p.strip_prefix(id.as_bytes())?.strip_prefix(b"\0")?.to_vec())
    }

    /// Fetches the thumbnail of `id`, and those of its neighbors in the pack while at it.
    pub(crate) async fn pack_thumb(&self, id: &str) -> Result<bool> {
        let Some((msg, enc, one)) = self.store.preview(id)?.filter(|p| p.2.2 > 0) else { return Ok(false) };
        let _turn = self.turn(format!("pack {msg}")).await;
        if self.thumb_path(id).exists() {
            return Ok(true);
        }
        let mut all: Vec<Prev> = self.store.pack(msg)?.into_iter().map(|p| p.2).filter(|p| p.2 > 0).collect();
        let mut a = all.iter().map(|p| p.1 as u64).min().unwrap_or(0);
        let mut b = all.iter().map(|p| p.1 as u64 + p.2 as u64).max().unwrap_or(0);
        if b - a > 4 << 20 {
            (a, b) = (one.1 as u64, one.1 as u64 + one.2 as u64);
            all = vec![one];
        }
        let data = self.span(msg, a, b - a).await?;
        for p in all {
            let at = (p.1 as u64 - a) as usize;
            if let Some(j) = data.get(at..at + p.2 as usize).and_then(|b| self.unseal(&p.0, enc, b))
                && !self.thumb_path(&p.0).exists()
            {
                self.put_thumb(&p.0, &j);
            }
        }
        Ok(self.thumb_path(id).exists())
    }

    /// The copy of a picture that fills a screen, or `None` if there is none.
    pub(crate) async fn medium(self: &Arc<Self>, id: &str) -> Result<Option<PathBuf>> {
        let path = self.preview_path(id);
        if !safe_id(id) {
            return Ok(None);
        }
        let _turn = self.turn(format!("medium {id}")).await;
        if path.exists() {
            return Ok(Some(path));
        }
        let Some((msg, enc, p)) = self.store.preview(id)?.filter(|p| p.2.4 > 0) else { return Ok(None) };
        let b = self.span(msg, p.3 as u64, p.4 as u64).await?;
        let Some(j) = self.unseal(id, enc, &b) else { return Ok(None) };
        self.put_preview(id, &j);
        let me = self.clone();
        tokio::task::spawn_blocking(move || me.trim_previews());
        Ok(Some(path))
    }
    pub(crate) fn put_preview(&self, id: &str, jpg: &[u8]) {
        let tmp = self.dir.join("previews").join(format!("{id}.tmp"));
        if safe_id(id) && std::fs::write(&tmp, jpg).is_ok() {
            let _ = std::fs::rename(tmp, self.preview_path(id));
        }
    }
    fn trim_previews(&self) {
        let _one = self.sizes.lock();
        let Ok(rd) = std::fs::read_dir(self.dir.join("previews")) else { return };
        let mut v: Vec<_> = rd.flatten().filter_map(|f| f.metadata().ok().and_then(|m| Some((m.modified().ok()?, m.len(), f.path())))).collect();
        let mut total: u64 = v.iter().map(|x| x.1).sum();
        if total <= self.hooks.os.cache_limit / 2 {
            return;
        }
        v.sort();
        for (_, n, p) in v {
            // Some room, so that this does not run for every picture.
            if total <= self.hooks.os.cache_limit / 5 * 2 {
                break;
            }
            if std::fs::remove_file(p).is_ok() {
                total -= n;
            }
        }
    }

    /// Makes the small copies from what is on this device. Blocks.
    pub(crate) fn copies(&self, it: &Item) -> Copies {
        let src = self.local(it, true);
        let thumb = std::fs::read(self.thumb_path(&it.id)).ok().filter(|b| !b.is_empty()).or_else(|| {
            let j = (self.hooks.thumb)(src.as_ref()?)?;
            self.put_thumb(&it.id, &j);
            Some(j)
        });
        if it.cat != Cat::Image || it.size < SMALL {
            return (thumb, None);
        }
        let large = std::fs::read(self.preview_path(&it.id)).ok().filter(|b| !b.is_empty());
        // A copy that is not clearly smaller than the original is useless.
        let large = large.or_else(|| (self.hooks.preview)(src.as_ref()?)).filter(|j| (j.len() as u64) < it.size / 2);
        (thumb, large)
    }

    /// Packs and uploads small copies in the background: when nothing else is uploading, or when a pack is full.
    pub(crate) async fn packer(self: &Arc<Self>) {
        loop {
            tokio::time::sleep(self.hooks.os.pack_every).await;
            let left = self.store.preview_left().unwrap_or(0) as usize;
            let locked = self.key.lock().is_none() && !matches!(self.store.key_info(), Ok(None));
            let busy = self.store.uploading().unwrap_or(true);
            if left == 0 || locked || (busy && left < PACK) || !(self.hooks.os.may_pack)() {
                continue;
            }
            if self.pack().await.is_err() {
                // Everything still to do is in the database, so nothing is lost.
                tokio::time::sleep(self.hooks.os.pack_every * 10).await;
            }
        }
    }

    async fn pack(self: &Arc<Self>) -> Result<()> {
        let ids = self.store.preview_todo(PACK)?;
        let mut made: Vec<Option<(Id, Copies)>> = vec![None; ids.len()];
        let mut todo = ids.iter().cloned().enumerate();
        let mut js = JoinSet::new();
        // Decoding is heavy; two at a time leave the computer usable.
        loop {
            while js.len() < 2 {
                let Some((i, id)) = todo.next() else { break };
                let me = self.clone();
                js.spawn_blocking(move || {
                    let c = me.store.item(&id).ok().flatten().map(|it| me.copies(&it)).unwrap_or_default();
                    (i, id, c)
                });
            }
            let Some(r) = js.join_next().await else { break };
            // A picture that crashes the decoder is skipped, not tried forever.
            if let Ok((i, id, c)) = r {
                made[i] = Some((id, c));
            }
        }
        let key = *self.key.lock();
        let seal = |id: &str, b: &[u8]| match &key {
            Some(k) => crypto::seal(k, &[id.as_bytes(), b"\0", b].concat()),
            None => b.to_vec(),
        };
        // What does not fit stays for the next pack.
        let (mut size, mut taken, mut files) = (0, vec![], vec![]);
        for (id, m) in ids.iter().zip(made) {
            let (t, p) = m.map(|m| m.1).unwrap_or_default();
            let n = t.as_ref().map_or(0, Vec::len) + p.as_ref().map_or(0, Vec::len);
            if size > 0 && size + n > PACK_BYTES {
                break;
            }
            size += n;
            taken.push(id.clone());
            if t.is_some() || p.is_some() {
                files.push((id.clone(), t.map(|b| seal(id, &b)), p.map(|b| seal(id, &b))));
            }
        }
        if files.is_empty() {
            return self.store.preview_done(&taken);
        }
        let mut body = vec![];
        let mut items: Vec<Prev> = vec![];
        for (id, t, _) in &files {
            let t = t.as_deref().unwrap_or_default();
            items.push(Prev(id.clone(), body.len() as u32, t.len() as u32, 0, 0));
            body.extend_from_slice(t);
        }
        for (i, (_, _, p)) in items.iter_mut().zip(&files) {
            let p = p.as_deref().unwrap_or_default();
            (i.3, i.4) = (body.len() as u32, p.len() as u32);
            body.extend_from_slice(p);
        }
        let parts = body.len().div_ceil(WIRE_CHUNK as usize) as i32;
        let up = Uploaded {
            file_id: random_i64(),
            parts,
            big: body.len() > 10 << 20,
            name: "nexdrive-previews.bin".into(),
            mime: "application/octet-stream".into(),
            look: Look::File,
        };
        for (i, b) in body.chunks(WIRE_CHUNK as usize).enumerate() {
            self.call(Kind::Data, || self.remote.save_part(up.file_id, i as i32, parts, up.big, b.to_vec())).await?;
        }
        // Older versions skip messages that start like a snapshot but are none.
        let cap = format!("{S}{{\"pack\":1}}");
        let rid = random_i64();
        let msg = self.call(Kind::Send, || self.remote.send_file(&up, &cap, None, rid)).await?;
        self.commit(vec![Op::Previews { msg, enc: key.is_some(), items }])?;
        self.store.preview_done(&taken)?;
        self.side()
    }
}

pub(crate) const EVERY: Duration = Duration::from_secs(4);
