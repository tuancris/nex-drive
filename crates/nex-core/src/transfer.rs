//! Upload/download queue: parallel within each file, resumable, integrity-checked.
use crate::engine::{Event, Inner, Kind, Live, free_path};
use crate::lang::t;
use crate::mail::Waiting;
use crate::model::*;
use crate::remote::*;
use crate::store::{FileInfo, TPart, TRow};
use anyhow::{Result, anyhow, bail};
use std::collections::HashSet;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tokio::task::JoinSet;

const PARALLEL_FILES: usize = 3;
pub(crate) const PARALLEL_PARTS: usize = 8;
/// Files uploaded ahead while posting to the channel has to wait.
const MAX_WAITING: usize = 60;

fn bit(b: &[u8], i: usize) -> bool {
    b.get(i / 8).is_some_and(|x| x & (1 << (i % 8)) != 0)
}
fn set(b: &mut [u8], i: usize) {
    b[i / 8] |= 1 << (i % 8);
}

pub(crate) fn part_path(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".nxpart");
    s.into()
}

pub(crate) fn read_at(f: &File, off: u64, len: usize) -> std::io::Result<Vec<u8>> {
    let mut buf = vec![0; len];
    let mut n = 0;
    while n < len {
        #[cfg(windows)]
        let r = std::os::windows::fs::FileExt::seek_read(f, &mut buf[n..], off + n as u64)?;
        #[cfg(unix)]
        let r = std::os::unix::fs::FileExt::read_at(f, &mut buf[n..], off + n as u64)?;
        if r == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        n += r;
    }
    Ok(buf)
}
fn write_at(f: &File, mut data: &[u8], mut off: u64) -> std::io::Result<()> {
    while !data.is_empty() {
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_write(f, data, off)?;
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::write_at(f, data, off)?;
        data = &data[n..];
        off += n as u64;
    }
    Ok(())
}

pub(crate) async fn hash_file(p: PathBuf, open: fn(&Path) -> std::io::Result<File>) -> Result<String> {
    tokio::task::spawn_blocking(move || {
        let mut h = blake3::Hasher::new();
        h.update_reader(open(&p)?)?;
        Ok(h.finalize().to_hex().to_string())
    })
    .await?
}

fn changed_err() -> anyhow::Error {
    anyhow!("{}", t("File gốc thay đổi trong lúc tải lên, hãy thử lại", "The source file changed during upload, retry"))
}

impl Inner {
    pub(crate) async fn schedule(self: &Arc<Self>) {
        let mut set: JoinSet<()> = JoinSet::new();
        loop {
            loop {
                let waiting = self.mail.waiting.load(Ordering::SeqCst);
                self.mail.busy.store(set.len(), Ordering::SeqCst);
                if waiting >= MAX_WAITING || set.len() >= PARALLEL_FILES + waiting {
                    break;
                }
                let Ok(Some(row)) = self.store.next_transfer() else { break };
                let id = row.id;
                let src = row.path.clone();
                let me = self.clone();
                self.live.lock().insert(id, Live::default());
                let h = set.spawn(async move {
                    let up = row.up;
                    let r = if up { me.upload(row).await } else { me.download(row).await };
                    let (st, err) = match r {
                        Ok(()) => (TState::Done, String::new()),
                        Err(e) => (TState::Failed, e.to_string()),
                    };
                    let _ = me.store.set_tstate(Some(id), &[TState::Running], st, &err);
                    if up && st == TState::Done {
                        me.drop_copy(&src);
                        me.changed();
                    }
                });
                self.running.lock().insert(id, h);
                // A pause command may have arrived between taking the job and registering it.
                self.transfers_dirty.store(true, Ordering::Relaxed);
            }
            tokio::select! {
                _ = self.work.notified() => {}
                Some(_) = set.join_next(), if !set.is_empty() => {}
            }
            let mut run = self.running.lock();
            run.retain(|_, h| !h.is_finished());
            self.live.lock().retain(|id, _| run.contains_key(id));
            drop(run);
            self.transfers_dirty.store(true, Ordering::Relaxed);
        }
    }

    async fn stat(&self, p: &Path) -> Result<(u64, i64)> {
        let (f, p) = (self.hooks.os.stat, p.to_path_buf());
        Ok(tokio::task::spawn_blocking(move || f(&p)).await??)
    }

    fn progress(&self, id: i64, done: u64) {
        if let Some(l) = self.live.lock().get_mut(&id) {
            l.done = done;
        }
    }

    async fn upload(self: &Arc<Self>, mut row: TRow) -> Result<()> {
        let path = PathBuf::from(&row.path);
        let (size, mt) = self.stat(&path).await.map_err(|e| anyhow!("{}: {e}", t("Không đọc được file", "Cannot read file")))?;
        if size == 0 {
            bail!("{}", t("File rỗng, Telegram không nhận", "Empty file: Telegram does not accept it"));
        }
        let encrypt = self.store.key_info()?.is_some();
        // New content needs a new ID, because the encryption key is derived from the ID.
        if row.node.is_empty() || row.size != size || row.mtime != mt || row.hash.is_empty() || row.enc != encrypt {
            self.store.clear_tparts(row.id)?;
            row.hash = hash_file(path.clone(), self.hooks.os.open).await?;
            row.node = new_id();
            row.size = size;
            row.mtime = mt;
            row.enc = encrypt;
            self.store.save_transfer(&row)?;
        }
        if !self.store.folder_ok(&row.parent)? {
            row.parent.clear();
        }
        let old = self.store.find_child(&row.parent, &row.name, false)?;
        if let Some(o) = &old
            && self.store.hash_of(o)? == row.hash
        {
            self.store.set_tdone(row.id, size)?;
            self.mark_backup(&row)?;
            self.keep_source(&row, o)?;
            return Ok(()); // this exact file is already in the right place
        }
        if old.is_some() && !row.replace {
            row.name = self.store.free_name(&row.parent, &row.name)?;
        }

        let cipher = self.cipher(&row.node, row.enc)?.map(Arc::new);
        let (open, p2) = (self.hooks.os.open, path.clone());
        let file = Arc::new(tokio::task::spawn_blocking(move || open(&p2)).await??);
        let chunk = plain_chunk(row.enc);
        let total = size.div_ceil(chunk);
        let per_vol = self.remote.max_parts() as u64;
        let vols = total.div_ceil(per_vol) as u32;
        let me = self.clone();
        let p2 = path.clone();
        let thumb = if matches!(Cat::of(&row.name), Cat::Image | Cat::Video | Cat::Doc) {
            tokio::task::spawn_blocking(move || (me.hooks.thumb)(&p2)).await?
        } else {
            None
        };
        if let Some(j) = &thumb {
            self.put_thumb(&row.node, j);
        }
        // On a phone the source may be gone as soon as the upload ends. On a PC the packer reads it later.
        if self.hooks.os.inbox.is_some() && Cat::of(&row.name) == Cat::Image && !self.preview_path(&row.node).exists() {
            let (me, p, n) = (self.clone(), path.clone(), row.node.clone());
            tokio::task::spawn_blocking(move || (me.hooks.preview)(&p).map(|j| me.put_preview(&n, &j))).await?;
        }
        let now_ts = now();
        let mut done_bytes = 0;
        let mut sent = vec![];
        let mut resets = 0;
        let mut v = 0;
        while v < vols {
            let first = v as u64 * per_vol;
            let n = (total - first).min(per_vol) as usize;
            let plain: u64 = (size - first * chunk).min(n as u64 * chunk);
            let wire = plain + if row.enc { n as u64 * TAG } else { 0 };
            let fresh = || TPart { file_id: random_i64(), rid: random_i64(), bits: vec![0; n.div_ceil(8)], msg: 0 };
            let mut st = self.store.tpart(row.id, v)?.filter(|p| p.bits.len() == n.div_ceil(8)).unwrap_or_else(fresh);
            if st.msg == 0 {
                let big = wire > 10 << 20;
                let len_of = move |i: usize| chunk.min(size - (first + i as u64) * chunk);
                let mut todo = (0..n).filter(|i| !bit(&st.bits, *i)).collect::<Vec<_>>().into_iter();
                let mut vol_done: u64 = (0..n).filter(|i| bit(&st.bits, *i)).map(len_of).sum();
                self.progress(row.id, done_bytes + vol_done);
                let mut js: JoinSet<Result<usize>> = JoinSet::new();
                loop {
                    while js.len() < PARALLEL_PARTS {
                        let Some(i) = todo.next() else { break };
                        let (me, file, cipher, fid) = (self.clone(), file.clone(), cipher.clone(), st.file_id);
                        js.spawn(async move {
                            let abs = first + i as u64;
                            let buf = tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
                                let b = read_at(&file, abs * chunk, len_of(i) as usize)?;
                                Ok(match cipher {
                                    Some(c) => c.seal(abs, &b),
                                    None => b,
                                })
                            })
                            .await??;
                            me.call(Kind::Data, || me.remote.save_part(fid, i as i32, n as i32, big, buf.clone())).await?;
                            Ok(i)
                        });
                    }
                    let Some(r) = js.join_next().await else { break };
                    let i = r??;
                    set(&mut st.bits, i);
                    self.store.save_tpart(row.id, v, &st)?;
                    vol_done += len_of(i);
                    self.progress(row.id, done_bytes + vol_done);
                    self.store.set_tdone(row.id, done_bytes + vol_done)?;
                }
                if self.stat(&path).await? != (size, mt) {
                    return Err(changed_err());
                }
                let meta = FileMeta { i: v, ..self.meta_of(&row, now_ts, vols) };
                let base = if row.enc { format!("{}.nxe", row.node) } else { row.name.clone() };
                let up = Uploaded {
                    file_id: st.file_id,
                    parts: n as i32,
                    big,
                    name: if vols > 1 { format!("{base}.{:03}", v + 1) } else { base },
                    mime: if row.enc || vols > 1 { "application/octet-stream" } else { mime(&row.name) }.into(),
                    look: Look::File,
                };
                let cap = self.caption(&meta)?;
                let th = if row.enc || v > 0 { None } else { thumb.clone() };
                let waiting = Waiting::new(self);
                let r = match self.call(Kind::Stage, || self.remote.stage(&up, th.clone())).await {
                    Ok(media) => self.post(Outgoing { media, caption: cap, random_id: st.rid }).await,
                    Err(e) => Err(e),
                };
                drop(waiting);
                match r {
                    // Unknown ID, or sent before the connection dropped: the next sync will see that message.
                    Ok(m) => st.msg = m.unwrap_or(-1),
                    Err(RemoteErr::PartsExpired) if resets < 2 => {
                        resets += 1;
                        self.store.save_tpart(row.id, v, &fresh())?;
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                }
                self.store.save_tpart(row.id, v, &st)?;
            }
            done_bytes += plain;
            self.progress(row.id, done_bytes);
            sent.push((st.msg, wire));
            v += 1;
        }
        self.store.set_tdone(row.id, size)?;
        if sent.iter().all(|s| s.0 > 0) {
            self.store.add_file(&self.meta_of(&row, now_ts, vols), &sent)?;
        }
        if let Some(o) = old.filter(|_| row.replace) {
            self.commit(vec![Op::Trash { ids: vec![o], ts: now() }])?;
        }
        self.mark_backup(&row)?;
        self.keep_source(&row, &row.node)?;
        self.sync_now.notify_one();
        Ok(())
    }

    /// Lets the viewer use the file on this device, and queues its small copies.
    fn keep_source(&self, r: &TRow, id: &str) -> Result<()> {
        if !self.hooks.os.inbox.as_ref().is_some_and(|d| Path::new(&r.path).starts_with(d)) {
            self.store.set_source(id, &r.path, r.size, r.mtime)?;
        }
        if matches!(Cat::of(&r.name), Cat::Image | Cat::Video | Cat::Doc) {
            self.store.want_preview(id)?;
        }
        Ok(())
    }

    fn meta_of(&self, r: &TRow, ts: i64, n: u32) -> FileMeta {
        FileMeta {
            id: r.node.clone(),
            name: r.name.clone(),
            parent: r.parent.clone(),
            size: r.size,
            mtime: r.mtime,
            ts,
            hash: r.hash.clone(),
            enc: r.enc,
            i: 0,
            n,
        }
    }

    fn mark_backup(&self, r: &TRow) -> Result<()> {
        for b in self.store.backups()? {
            if Path::new(&r.path).starts_with(&b.path) {
                self.store.backup_mark(b.id, &r.path, r.size, r.mtime)?;
            }
        }
        Ok(())
    }

    async fn download(self: &Arc<Self>, row: TRow) -> Result<()> {
        let mut dest = PathBuf::from(&row.path);
        let id = row.id;
        let state = self.store.tpart(id, 0)?.map(|p| p.bits);
        let me = self.clone();
        let me2 = self.clone();
        let tmp = part_path(&dest);
        self.fetch_parts(
            &row.node,
            Kind::Down,
            &tmp,
            state,
            move |d| {
                me.progress(id, d);
            },
            move |bits, d| {
                let p = TPart { file_id: 0, rid: 0, bits: bits.to_vec(), msg: 0 };
                me2.store.save_tpart(id, 0, &p)?;
                me2.store.set_tdone(id, d)
            },
        )
        .await?;
        if dest.exists() {
            dest = free_path(&dest, &HashSet::new());
        }
        tokio::fs::rename(&tmp, &dest).await?;
        self.emit(Event::Saved(dest));
        Ok(())
    }

    /// Downloads a whole file to `dest` without going through the queue (preview, quick open).
    pub(crate) async fn fetch_to(self: &Arc<Self>, node: &str, k: Kind, dest: &Path, progress: impl Fn(u64)) -> Result<()> {
        let tmp = part_path(dest);
        // Which parts are here, so that a picture the user left continues where it stopped.
        let mut have = tmp.clone().into_os_string();
        have.push("s");
        let bits = std::fs::read(&have).ok();
        self.fetch_parts(node, k, &tmp, bits, progress, |b, _| Ok(std::fs::write(&have, b)?)).await?;
        tokio::fs::rename(&tmp, dest).await?;
        let _ = std::fs::remove_file(&have);
        Ok(())
    }

    async fn fetch_parts(
        self: &Arc<Self>,
        node: &str,
        k: Kind,
        tmp: &Path,
        bits: Option<Vec<u8>>,
        progress: impl Fn(u64),
        save: impl Fn(&[u8], u64) -> Result<()>,
    ) -> Result<()> {
        let info = self.store.file(node)?.ok_or(RemoteErr::NotFound)?;
        if !info.complete {
            bail!("{}", t("File chưa tải lên đủ các phần", "Some parts of this file are missing"));
        }
        let info = Arc::new(info);
        let (size, chunk) = (info.item.size, plain_chunk(info.item.enc));
        let n = size.div_ceil(chunk) as usize;
        let mut bits = bits.filter(|b| b.len() == n.div_ceil(8) && tmp.exists()).unwrap_or_else(|| vec![0; n.div_ceil(8)]);
        let file = std::fs::OpenOptions::new().create(true).write(true).truncate(false).open(tmp)?;
        file.set_len(size)?;
        let file = Arc::new(file);
        let len_of = move |i: usize| chunk.min(size - i as u64 * chunk);
        let mut done: u64 = (0..n).filter(|i| bit(&bits, *i)).map(len_of).sum();
        progress(done);
        let mut todo = (0..n).filter(|i| !bit(&bits, *i)).collect::<Vec<_>>().into_iter();
        let mut js: JoinSet<Result<usize>> = JoinSet::new();
        loop {
            while js.len() < PARALLEL_PARTS {
                let Some(i) = todo.next() else { break };
                let (me, info, file) = (self.clone(), info.clone(), file.clone());
                js.spawn(async move {
                    let b = me.read_chunk(&info, i as u64, k).await?;
                    if b.len() as u64 != len_of(i) {
                        bail!("{}", t("Dữ liệu tải về bị thiếu", "Downloaded data is short"));
                    }
                    tokio::task::spawn_blocking(move || write_at(&file, &b, i as u64 * chunk)).await??;
                    Ok(i)
                });
            }
            let Some(r) = js.join_next().await else { break };
            let i = r??;
            set(&mut bits, i);
            done += len_of(i);
            save(&bits, done)?;
            progress(done);
        }
        drop(file);
        if !info.hash.is_empty() && hash_file(tmp.into(), |p| File::open(p)).await? != info.hash {
            save(&vec![0; n.div_ceil(8)], 0)?;
            let _ = std::fs::remove_file(tmp);
            bail!("{}", t("Sai mã kiểm tra, hãy tải lại", "Checksum mismatch, download again"));
        }
        Ok(())
    }

    /// One decrypted part, numbered continuously across all volumes of the file.
    pub(crate) async fn read_chunk(&self, f: &FileInfo, idx: u64, k: Kind) -> Result<Vec<u8>> {
        let mut i = idx;
        for v in &f.vols {
            let n = v.size.div_ceil(WIRE_CHUNK);
            if i < n {
                let b = self.call(k, || self.remote.read(v.msg, i * WIRE_CHUNK)).await?;
                return match self.cipher(&f.item.id, f.item.enc)? {
                    Some(c) => c
                        .open(idx, &b)
                        .ok_or_else(|| anyhow!("{}", t("Không giải mã được dữ liệu", "Cannot decrypt this data"))),
                    None => Ok(b),
                };
            }
            i -= n;
        }
        Err(RemoteErr::NotFound.into())
    }
}
