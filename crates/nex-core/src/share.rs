//! Sharing. Every share is a private channel of its own, so ending it takes nothing else with it.
//!
//! An album is made for people who only have Telegram: pictures are sent as pictures, from the screen-sized copies that
//! are in the vault anyway. A link is for NexDrive: the files, encrypted and unchanged, are posted again by reference,
//! which uploads nothing. A sealed list in the same channel names them and holds the key of each one. The key of that
//! list is made from the part of the link after `#` and the password, if there is one. The vault key is never given away.
use crate::crypto::{self, FileCipher, Master};
use crate::engine::{Engine, Event, Inner, Kind, safe_id};
use crate::lang::t;
use crate::model::*;
use crate::remote::*;
use crate::store::{FileInfo, SnapNode, Snapshot};
use crate::transfer::{PARALLEL_PARTS, read_at};
use anyhow::{Result, anyhow, bail};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::task::{JoinHandle, JoinSet};

/// Captions inside a link share: a file (its number and volume), a pack of thumbnails, the list.
const FILE: &str = "nx1p ";
const THUMBS: &str = "nx1t ";
const LIST: &str = "nx1h";
const LIST_MAX: u64 = 64 << 20;
/// One pack is read at once by [`Inner::pack_thumb`].
const THUMB_PACK: usize = 3 << 20;
const GUEST_POLL: Duration = Duration::from_secs(120);
const RETRY: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Default)]
pub struct ShareOpts {
    /// For Telegram apps instead of NexDrive.
    pub album: bool,
    /// Album: the original pictures.
    pub full: bool,
    /// Link: empty for none.
    pub pass: String,
    /// The link stops working after this many days. 0: never.
    pub days: u32,
    pub ask: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShareInfo {
    pub share: Share,
    pub done: u32,
    pub total: u32,
    pub done_bytes: u64,
    pub bytes: u64,
    pub error: String,
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    v: u32,
    name: String,
    files: Snapshot,
}

pub(crate) fn key_of(s: &str) -> Option<Master> {
    B64.decode(s).ok()?.try_into().ok()
}

/// `https://t.me/+invite#nx1k<secret>`, or `#nx1p<secret><check>` if it needs a password.
#[derive(Clone, Debug, PartialEq)]
pub struct ShareLink {
    pub invite: String,
    pub secret: Master,
    pub check: Option<[u8; 4]>,
}

/// The part of an invite link that identifies it.
fn invite_of(link: &str) -> Option<String> {
    let rest = ["t.me/+", "t.me/joinchat/", "telegram.me/+", "telegram.me/joinchat/", "join?invite="].iter().find_map(|p| Some(&link[link.find(p)? + p.len()..]))?;
    let h: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    (h.len() >= 8).then_some(h)
}

impl ShareLink {
    /// Finds the link anywhere in a pasted text.
    pub fn parse(text: &str) -> Option<ShareLink> {
        text.split_whitespace().find_map(|w| {
            let (link, frag) = w.split_once('#')?;
            let invite = invite_of(link)?;
            let code = |s: &str| B64.decode(s.trim_end_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))).ok();
            if let Some(s) = frag.strip_prefix("nx1k") {
                return Some(ShareLink { invite, secret: code(s)?.try_into().ok()?, check: None });
            }
            let b = code(frag.strip_prefix("nx1p")?)?;
            let (s, c) = b.split_at_checked(32)?;
            Some(ShareLink { invite, secret: s.try_into().ok()?, check: Some(c.try_into().ok()?) })
        })
    }
    fn write(link: &str, secret: &Master, check: Option<[u8; 4]>) -> String {
        match check {
            Some(c) => format!("{link}#nx1p{}", B64.encode([&secret[..], &c].concat())),
            None => format!("{link}#nx1k{}", B64.encode(secret)),
        }
    }
}

/// The same message always gets the same number, so nothing is posted twice after an interruption.
fn rid(share: &str, what: &str, n: u64) -> i64 {
    let h = blake3::hash(format!("{share}\0{what}\0{n}").as_bytes());
    i64::from_le_bytes(h.as_bytes()[..8].try_into().unwrap())
}

/// The channel itself is the problem, not one file.
fn no_channel(e: &RemoteErr) -> bool {
    matches!(e, RemoteErr::Other(s) if s.contains("CHANNEL_") || s.contains("CHAT_") || s.contains("PEER_ID") || s.contains("USER_BANNED"))
}
/// Errors after which no other file will do better.
fn fatal(e: &anyhow::Error) -> bool {
    e.downcast_ref::<RemoteErr>().is_some_and(|e| matches!(e, RemoteErr::Net(_) | RemoteErr::Auth) || no_channel(e))
}

struct Held<T>(JoinHandle<T>);
impl<T> Drop for Held<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Bytes on their way, taken back when the file is finished or given up.
struct Moving<'a>(&'a Inner, &'a str, u64);
impl Moving<'_> {
    fn add(&mut self, n: u64) {
        self.2 += n;
        *self.0.share_live.lock().entry(self.1.into()).or_default() += n;
    }
}
impl Drop for Moving<'_> {
    fn drop(&mut self) {
        let mut l = self.0.share_live.lock();
        if let Some(v) = l.get_mut(self.1) {
            *v = v.saturating_sub(self.2);
            if *v == 0 {
                l.remove(self.1);
            }
        }
        self.0.shares_dirty.store(true, Ordering::Relaxed);
    }
}

impl Inner {
    pub(crate) fn share_dir(&self, id: &str) -> PathBuf {
        self.dir.join("shares").join(id)
    }

    pub(crate) fn tell_shares(&self) {
        if self.guest {
            return;
        }
        let Ok(all) = self.store.shares() else { return };
        let v = all
            .into_iter()
            .map(|share| {
                let (done, total, done_bytes, bytes, _) = self.store.share_progress(&share.id).unwrap_or_default();
                let live = self.share_live.lock().get(&share.id).copied().unwrap_or(0);
                let error = self.store.share_error(&share.id).unwrap_or_default();
                ShareInfo { share, done, total, done_bytes: (done_bytes + live).min(bytes), bytes, error }
            })
            .collect();
        self.emit(Event::Shares(v));
    }

    fn unlocked(&self) -> Result<()> {
        if self.key.lock().is_none() && self.store.key_info()?.is_some() {
            bail!("{}", crate::sync::need_key());
        }
        Ok(())
    }

    /// Everything below `ids`: files before folders, in the order of their names.
    fn collect(&self, ids: &[Id]) -> Result<Vec<Item>> {
        let mut tops = vec![];
        for id in ids {
            tops.extend(self.store.item(id)?.filter(|i| i.trashed == 0));
        }
        // People who get a single folder want to see what is in it, not the folder.
        if let [one] = &tops[..]
            && one.is_folder()
        {
            tops = self.store.children(&one.id)?;
        }
        let sort = |v: &mut Vec<Item>| {
            // The last one is taken first: files, then folders.
            v.sort_by(|a, b| b.is_folder().cmp(&a.is_folder()).then_with(|| natural_cmp(&fold(&b.name), &fold(&a.name))));
        };
        sort(&mut tops);
        let (mut stack, mut seen, mut out) = (tops, HashSet::new(), vec![]);
        while let Some(it) = stack.pop() {
            if !seen.insert(it.id.clone()) {
                continue;
            }
            if it.is_folder() {
                let mut kids = self.store.children(&it.id)?;
                sort(&mut kids);
                stack.extend(kids);
            } else if !self.store.file(&it.id)?.is_some_and(|f| f.complete) {
                continue;
            }
            out.push(it);
        }
        Ok(out)
    }

    pub(crate) async fn share_new(self: &Arc<Self>, ids: Vec<Id>, name: String, o: ShareOpts) -> Result<()> {
        self.unlocked()?;
        let me = self.clone();
        let items = tokio::task::spawn_blocking(move || me.collect(&ids)).await??;
        let files = items.iter().filter(|i| !i.is_folder()).count() as u32;
        if files == 0 {
            bail!("{}", t("Không có file nào để chia sẻ", "There is nothing to share here"));
        }
        let name: String = name.trim().chars().take(100).collect();
        let name = if name.is_empty() { "NexDrive".to_string() } else { name };
        let secret = random::<32>();
        let pass = (!o.album && !o.pass.is_empty()).then(|| o.pass.clone());
        let locked = pass.is_some();
        let key = tokio::task::spawn_blocking(move || crypto::share_key(&secret, pass.as_deref())).await??;
        // Telegram sees the title, so an encrypted share does not put its name there.
        let title = if o.album { &name } else { "NexDrive share" };
        let about = format!("{} · {SHARE_MARK}", t("Chia sẻ bằng NexDrive", "Shared with NexDrive"));
        let chan = self.call(Kind::Other, || self.remote.new_channel(title, &about)).await.map_err(|e| match e {
            RemoteErr::Other(s) if s.contains("CHANNELS_TOO_MUCH") => {
                anyhow!("{}", t("Tài khoản Telegram đã có quá nhiều kênh và nhóm. Hãy rời bớt rồi thử lại.", "This Telegram account is in too many channels and groups. Leave some and try again."))
            }
            e => e.into(),
        })?;
        let there = self.remote.channel(chan);
        let until = if o.days > 0 { now() + o.days as i64 * 86400 } else { 0 };
        let made = async {
            let link = self.call(Kind::Other, || there.invite(until, o.ask)).await?;
            let s = Share {
                id: new_id(),
                kind: if o.album { ShareKind::Album } else { ShareKind::Link },
                name,
                chan,
                link: if o.album { link } else { ShareLink::write(&link, &secret, locked.then(|| crypto::share_check(&key))) },
                key: if o.album { String::new() } else { B64.encode(key) },
                ts: now(),
                locked,
                until,
                ask: o.ask,
                files,
                bytes: items.iter().map(|i| i.size).sum(),
                skipped: 0,
                ready: false,
                full: o.full,
            };
            self.store.share_begin(&s.id, &items)?;
            self.commit(vec![Op::Share(Box::new(s.clone()))])?;
            anyhow::Ok(s)
        }
        .await;
        match made {
            Ok(s) => {
                self.share_work.notify_one();
                self.emit(Event::Shared(s));
                Ok(())
            }
            Err(e) => {
                let _ = there.destroy().await; // do not leave an empty channel behind
                Err(e)
            }
        }
    }

    pub(crate) async fn share_stop(self: &Arc<Self>, id: &str) -> Result<()> {
        let Some(s) = self.store.share(id)? else { return Ok(()) };
        let there = self.remote.channel(s.chan);
        let guest = s.kind == ShareKind::Guest;
        let r = self.call(Kind::Other, || async { if guest { there.leave().await } else { there.destroy().await } }).await;
        match r {
            Ok(()) | Err(RemoteErr::NotFound) => {}
            Err(e) if no_channel(&e) => {} // already gone
            Err(e) => return Err(e.into()),
        }
        self.commit(vec![Op::ShareDel { id: id.into() }])?;
        if guest && safe_id(id) {
            let d = self.share_dir(id);
            // Files may still be open for a moment.
            for _ in 0..10 {
                let d = d.clone();
                if tokio::task::spawn_blocking(move || !d.exists() || std::fs::remove_dir_all(d).is_ok()).await? {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
        self.toast(true, if guest { t("Đã bỏ khỏi danh sách", "Removed from the list") } else { t("Đã ngừng chia sẻ", "No longer shared") });
        Ok(())
    }

    // ---- posting ----

    /// Posts what is left of every share, one after the other.
    pub(crate) async fn sharer(self: &Arc<Self>) {
        loop {
            let next = self.store.shares().unwrap_or_default().into_iter().rev().find(|s| {
                let has = |s: &Share| self.store.share_progress(&s.id).is_ok_and(|p| p.1 > 0);
                !s.ready && s.kind != ShareKind::Guest && has(s) && self.store.share_error(&s.id).is_ok_and(|e| e.is_empty())
            });
            let Some(s) = next else {
                self.share_work.notified().await;
                continue;
            };
            let r = tokio::select! {
                r = self.share_run(&s) => r,
                _ = self.share_gone(&s.id) => continue,
            };
            self.shares_dirty.store(true, Ordering::Relaxed);
            let Err(e) = r else { continue };
            if matches!(e.downcast_ref(), Some(RemoteErr::Net(_) | RemoteErr::Auth)) {
                let _ = tokio::time::timeout(RETRY, self.share_work.notified()).await;
            } else if self.store.share(&s.id).is_ok_and(|s| s.is_some()) {
                let gone = e.downcast_ref().is_some_and(no_channel);
                let text = if gone { t("Kênh chia sẻ không còn trên Telegram", "The share's channel is gone from Telegram").into() } else { e.to_string() };
                let _ = self.store.share_failed(&s.id, &text);
            }
        }
    }
    async fn share_gone(&self, id: &str) {
        while !self.store.share(id).is_ok_and(|s| s.is_none()) {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    async fn share_run(self: &Arc<Self>, s: &Share) -> Result<()> {
        self.unlocked()?;
        let there = self.remote.channel(s.chan);
        match s.kind {
            ShareKind::Album => self.run_album(s, &there).await?,
            ShareKind::Link => self.run_link(s, &there).await?,
            ShareKind::Guest => return Ok(()),
        }
        let (_, total, _, _, skipped) = self.store.share_progress(&s.id)?;
        let Some(mut s) = self.store.share(&s.id)? else { return Ok(()) };
        s.files = total - skipped;
        s.skipped = skipped;
        s.ready = true;
        let id = s.id.clone();
        self.commit(vec![Op::Share(Box::new(s))])?;
        self.store.share_finish(&id)
    }

    /// Posts one group. If Telegram rejects it, its messages go one by one, so a bad one cannot block the rest.
    async fn post_all(&self, there: &Arc<dyn Remote>, outs: &[Outgoing]) -> Result<Vec<RResult<()>>> {
        let mut out = vec![];
        for g in outs.chunks(GROUP_MAX) {
            let send = async |g: &[Outgoing]| {
                self.ready(Kind::Send).await;
                self.pace().await;
                let r = self.call(Kind::Send, || there.send_group(g)).await.map(|_| ());
                if r.is_ok() {
                    self.sent(g.len() as u64);
                }
                r
            };
            match send(g).await {
                Ok(()) => out.extend(g.iter().map(|_| Ok(()))),
                Err(e) if fatal(&e.clone().into()) => return Err(e.into()),
                Err(e) if g.len() == 1 => out.push(if matches!(e, RemoteErr::Duplicate) { Ok(()) } else { Err(e) }),
                Err(_) => {
                    for one in g.chunks(1) {
                        match send(one).await {
                            Ok(()) | Err(RemoteErr::Duplicate) => out.push(Ok(())),
                            Err(e) if fatal(&e.clone().into()) => return Err(e.into()),
                            Err(e) => out.push(Err(e)),
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    async fn put_bytes(&self, body: &[u8], name: &str, look: Look) -> Result<Uploaded> {
        let parts = body.len().div_ceil(WIRE_CHUNK as usize) as i32;
        let up = Uploaded {
            file_id: random_i64(),
            parts,
            big: body.len() > 10 << 20,
            name: name.into(),
            mime: mime(name).into(),
            look,
        };
        for (i, b) in body.chunks(WIRE_CHUNK as usize).enumerate() {
            self.call(Kind::Data, || self.remote.save_part(up.file_id, i as i32, parts, up.big, b.to_vec())).await?;
        }
        Ok(up)
    }

    /// Uploads a file of the vault again: readable, or sealed with `key`. Nothing is written to this device.
    /// Returns one upload per volume.
    async fn copy_up(self: &Arc<Self>, f: &Arc<FileInfo>, key: Option<Master>, name: &str, look: Look, share: &str) -> Result<Vec<Uploaded>> {
        let size = f.item.size;
        let (from, to) = (plain_chunk(f.item.enc), plain_chunk(key.is_some()));
        let cipher = key.map(|k| Arc::new(FileCipher::from_key(&k)));
        let me = self.clone();
        let it = f.item.clone();
        let local = tokio::task::spawn_blocking(move || me.local(&it, true).and_then(|p| (me.hooks.os.open)(&p).ok())).await?.map(Arc::new);
        let read = |i: u64| {
            let (me, f, local) = (self.clone(), f.clone(), local.clone());
            Held(tokio::spawn(async move {
                match local {
                    Some(l) => Ok(tokio::task::spawn_blocking(move || read_at(&l, i * from, from.min(size - i * from) as usize)).await??),
                    None => me.read_chunk(&f, i, Kind::Down).await,
                }
            }))
        };
        let (chunks, parts, per) = (size.div_ceil(from), size.div_ceil(to), self.remote.max_parts() as u64);
        let vols: Vec<Uploaded> = (0..parts.div_ceil(per))
            .map(|v| {
                let n = (parts - v * per).min(per);
                Uploaded {
                    file_id: random_i64(),
                    parts: n as i32,
                    big: n * WIRE_CHUNK > 10 << 20,
                    name: name.into(),
                    mime: if key.is_some() { "application/octet-stream" } else { mime(name) }.into(),
                    look,
                }
            })
            .collect();
        let mut moving = Moving(self, share, 0);
        let mut ahead: VecDeque<Held<Result<Vec<u8>>>> = VecDeque::new();
        let (mut next, mut buf, mut hash) = (0, Vec::<u8>::new(), blake3::Hasher::new());
        let mut js: JoinSet<RResult<u64>> = JoinSet::new();
        for i in 0..parts {
            let want = to.min(size - i * to) as usize;
            while buf.len() < want {
                while ahead.len() < PARALLEL_PARTS && next < chunks {
                    ahead.push_back(read(next));
                    next += 1;
                }
                let mut h = ahead.pop_front().ok_or_else(|| anyhow!("range"))?;
                let b = (&mut h.0).await??;
                hash.update(&b);
                buf.extend(b);
            }
            let rest = buf.split_off(want);
            let plain = std::mem::replace(&mut buf, rest);
            if js.len() >= PARALLEL_PARTS
                && let Some(r) = js.join_next().await
            {
                moving.add(r??);
            }
            let (me, up, cipher) = (self.clone(), vols[(i / per) as usize].clone(), cipher.clone());
            js.spawn(async move {
                let body = match cipher {
                    Some(c) => c.seal(i, &plain),
                    None => plain,
                };
                me.call(Kind::Data, || me.remote.save_part(up.file_id, (i % per) as i32, up.parts, up.big, body.clone())).await?;
                Ok(want as u64)
            });
        }
        while let Some(r) = js.join_next().await {
            moving.add(r??);
        }
        if !f.hash.is_empty() && hash.finalize().to_hex().as_str() != f.hash {
            bail!("{}", t("Sai mã kiểm tra", "Checksum mismatch"));
        }
        Ok(vols)
    }

    /// Runs `f` for a few files at a time and keeps their order. `None`: this one cannot be shared.
    async fn prepare<T: Send + 'static, F, Fut>(&self, files: &[(u32, Arc<FileInfo>)], f: F) -> Result<Vec<Option<T>>>
    where
        F: Fn(u32, Arc<FileInfo>) -> Fut,
        Fut: Future<Output = Result<T>> + Send + 'static,
    {
        let mut out: Vec<Option<T>> = files.iter().map(|_| None).collect();
        let mut todo = files.iter().enumerate();
        let mut js = JoinSet::new();
        loop {
            while js.len() < 4 {
                let Some((i, (seq, info))) = todo.next() else { break };
                let one = f(*seq, info.clone());
                js.spawn(async move { (i, one.await) });
            }
            match js.join_next().await {
                None => return Ok(out),
                Some(r) => match r? {
                    (i, Ok(v)) => out[i] = Some(v),
                    (_, Err(e)) if fatal(&e) => return Err(e),
                    (_, Err(_)) => {}
                },
            }
        }
    }

    /// What is still to be posted. Files deleted in the meantime are left out.
    fn share_todo(&self, id: &str) -> Result<Vec<(u32, Arc<FileInfo>)>> {
        let (mut out, mut lost) = (vec![], vec![]);
        for (seq, node, _) in self.store.share_items(id)?.into_iter().filter(|i| i.2 < 2) {
            match self.store.file(&node)?.filter(|f| f.complete) {
                Some(f) => out.push((seq, Arc::new(f))),
                None => lost.push(seq),
            }
        }
        self.store.share_mark(id, &lost, 2)?;
        Ok(out)
    }

    // ---- albums ----

    async fn run_album(self: &Arc<Self>, s: &Share, there: &Arc<dyn Remote>) -> Result<()> {
        let names: HashMap<Id, (Id, String)> = {
            let mut m = HashMap::new();
            for (_, node, _) in self.store.share_items(&s.id)?.into_iter().filter(|i| i.2 == 3) {
                if let Some(i) = self.store.item(&node)? {
                    m.insert(node, (i.parent, i.name));
                }
            }
            m
        };
        let path = |id: &str| {
            let (mut cur, mut v) = (id, vec![]);
            while let Some((p, n)) = names.get(cur).filter(|_| v.len() < 50) {
                v.push(n.as_str());
                cur = p;
            }
            v.reverse();
            v.join(" / ")
        };
        let done: HashSet<u32> = self.store.share_items(&s.id)?.into_iter().filter(|i| i.2 == 1).map(|i| i.0).collect();
        let todo: Vec<_> = self.share_todo(&s.id)?.into_iter().filter(|f| !done.contains(&f.0)).collect();
        for same in todo.chunk_by(|a, b| a.1.item.parent == b.1.item.parent) {
            let folder = &same[0].1.item.parent;
            let mut head = Some(path(folder)).filter(|p| !p.is_empty());
            for g in same.chunks(GROUP_MAX) {
                let (me, there2, full, id) = (self.clone(), there.clone(), s.full, s.id.clone());
                let made = self
                    .prepare(g, move |_, f| {
                        let (me, there, id) = (me.clone(), there2.clone(), id.clone());
                        async move { me.album_media(&there, &f, full, &id).await }
                    })
                    .await?;
                if let Some(h) = head.take().filter(|_| made.iter().any(Option::is_some)) {
                    self.pace().await;
                    let (h, r) = (format!("📁 {}", h.chars().take(300).collect::<String>()), rid(&s.id, folder, 0));
                    match self.call(Kind::Send, || there.send_text(&h, r)).await {
                        Ok(()) | Err(RemoteErr::Duplicate) => {}
                        Err(e) => return Err(e.into()),
                    }
                }
                // Telegram does not mix pictures and plain files in one group.
                let (mut see, mut files) = (vec![], vec![]);
                for ((seq, _), m) in g.iter().zip(made) {
                    match m {
                        Some((visual, media)) => {
                            let o = Outgoing { media, caption: String::new(), random_id: rid(&s.id, "file", *seq as u64) };
                            if visual { &mut see } else { &mut files }.push((*seq, o));
                        }
                        None => self.store.share_mark(&s.id, &[*seq], 2)?,
                    }
                }
                for v in [see, files] {
                    let (seqs, outs): (Vec<u32>, Vec<Outgoing>) = v.into_iter().unzip();
                    for (seq, r) in seqs.iter().zip(self.post_all(there, &outs).await?) {
                        self.store.share_mark(&s.id, &[*seq], if r.is_ok() { 1 } else { 2 })?;
                    }
                }
                self.shares_dirty.store(true, Ordering::Relaxed);
            }
        }
        self.any_shared(&s.id)
    }

    fn any_shared(&self, id: &str) -> Result<()> {
        let p = self.store.share_progress(id)?;
        if p.1 == p.4 {
            bail!("{}", t("Không chia sẻ được file nào", "None of the files could be shared"));
        }
        Ok(())
    }

    /// One file as Telegram apps should see it. `true`: it is shown in the chat, not as a file.
    async fn album_media(self: &Arc<Self>, there: &Arc<dyn Remote>, f: &Arc<FileInfo>, full: bool, share: &str) -> Result<(bool, Staged)> {
        let it = &f.item;
        if it.cat == Cat::Image
            && !full
            && let Some(jpg) = self.album_photo(it).await?
        {
            let up = self.put_bytes(&jpg, "photo.jpg", Look::Photo).await?;
            return Ok((true, self.call(Kind::Stage, || there.stage(&up, None)).await?));
        }
        let mut look = Look::File;
        if it.cat == Cat::Video && matches!(ext(&it.name).as_str(), "mp4" | "m4v" | "mov") {
            if let Some((w, h, secs)) = self.probe_video(f).await? {
                look = Look::Video { w, h, secs };
            }
        }
        if !it.enc && f.vols.len() == 1 && look == Look::File {
            let msg = [f.vols[0].msg];
            let r = self.call(Kind::Other, || self.remote.refer(&msg)).await?;
            return Ok((false, r.into_iter().next().flatten().ok_or(RemoteErr::NotFound)?));
        }
        if it.size.div_ceil(WIRE_CHUNK) > self.remote.max_parts() as u64 {
            bail!("too large for one message");
        }
        let thumb = if self.thumb_path(&it.id).exists() || self.pack_thumb(&it.id).await.unwrap_or(false) { std::fs::read(self.thumb_path(&it.id)).ok() } else { None };
        let up = self.copy_up(f, None, &it.name, look, share).await?.remove(0);
        Ok((look != Look::File, self.call(Kind::Stage, || there.stage(&up, thumb.clone())).await?))
    }

    /// A picture that fills a screen, from the closest place that has it.
    async fn album_photo(self: &Arc<Self>, it: &Item) -> Result<Option<Vec<u8>>> {
        let kind = ext(&it.name);
        if matches!(kind.as_str(), "gif" | "ico") {
            return Ok(None); // Telegram would stop the animation
        }
        match self.medium(&it.id).await {
            Ok(Some(p)) => return Ok(Some(tokio::fs::read(p).await?)),
            Err(e) if fatal(&e) => return Err(e),
            _ => {}
        }
        let (me, i) = (self.clone(), it.clone());
        let src = match tokio::task::spawn_blocking(move || me.local(&i, true)).await? {
            Some(p) => p,
            None => self.cached(it, Kind::Down, |_| {}).await?,
        };
        let (me, small) = (self.clone(), it.size < 1 << 20 && matches!(kind.as_str(), "jpg" | "jpeg" | "png" | "webp"));
        Ok(tokio::task::spawn_blocking(move || {
            use std::io::Read;
            if small {
                let mut v = vec![];
                return (me.hooks.os.open)(&src).and_then(|mut f| f.read_to_end(&mut v)).is_ok().then_some(v);
            }
            (me.hooks.preview)(&src)
        })
        .await?)
    }

    // ---- links ----

    /// Which volumes are in the channel, with their messages and sizes.
    async fn share_scan(&self, there: &Arc<dyn Remote>) -> Result<HashMap<(u32, u32), (i32, u64)>> {
        let (mut have, mut before) = (HashMap::new(), 0);
        loop {
            let page = self.call(Kind::Other, || there.history(0, before)).await?;
            let Some(last) = page.last() else { return Ok(have) };
            before = last.id;
            for m in &page {
                let n = m.text.strip_prefix(FILE).and_then(|s| s.split_once(' ')).and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)));
                if let (Some(n), Some(f)) = (n, &m.file) {
                    have.insert(n, (m.id, f.1));
                }
            }
        }
    }

    async fn run_link(self: &Arc<Self>, s: &Share, there: &Arc<dyn Remote>) -> Result<()> {
        let key = key_of(&s.key).ok_or_else(|| anyhow!("key"))?;
        let hello = t(
            "🔐 File ở đây đã được mã hoá. Để xem, hãy mở đường link bạn nhận được bằng ứng dụng NexDrive (Windows, macOS, Android):",
            "🔐 The files here are encrypted. To see them, open the link you were given in the NexDrive app (Windows, macOS, Android):",
        );
        let hello = format!("{hello}\nhttps://github.com/tuancris/nex-drive/releases/latest");
        match self.call(Kind::Send, || there.send_text(&hello, rid(&s.id, "hello", 0))).await {
            Ok(()) | Err(RemoteErr::Duplicate) => {}
            Err(e) => return Err(e.into()),
        }
        // A file that is not encrypted in the vault is encrypted for this share and uploaded.
        let volumes = |f: &FileInfo| match f.item.enc {
            true => f.vols.len() as u64,
            false => f.item.size.div_ceil(plain_chunk(true)).div_ceil(self.remote.max_parts() as u64),
        } as u32;
        for round in 0..4 {
            let have = self.share_scan(there).await?;
            let files = self.share_todo(&s.id)?;
            let there_already = |(seq, f): &&(u32, Arc<FileInfo>)| (0..volumes(f)).all(|v| have.contains_key(&(*seq, v)));
            let (done, todo): (Vec<_>, Vec<_>) = files.iter().partition(there_already);
            self.store.share_mark(&s.id, &done.iter().map(|f| f.0).collect::<Vec<_>>(), 1)?;
            self.store.share_mark(&s.id, &todo.iter().map(|f| f.0).collect::<Vec<_>>(), 0)?;
            if todo.is_empty() {
                self.any_shared(&s.id)?;
                return self.share_publish(s, there, &key, &files, &have).await;
            }
            let (enc, plain): (Vec<_>, Vec<_>) = todo.into_iter().cloned().partition(|f| f.1.item.enc);
            let out = |seq: u32, v: u32, media: Staged| Outgoing {
                media,
                caption: format!("{FILE}{seq} {v}"),
                random_id: if round == 0 { rid(&s.id, "file", (seq as u64) << 32 | v as u64) } else { random_i64() },
            };
            for g in enc.chunks(GROUP_MAX * 3) {
                let want: Vec<(u32, u32, i32)> = g
                    .iter()
                    .flat_map(|(seq, f)| f.vols.iter().enumerate().map(|(v, x)| (*seq, v as u32, x.msg)))
                    .filter(|(seq, v, _)| !have.contains_key(&(*seq, *v)))
                    .collect();
                for w in want.chunks(100) {
                    let ids: Vec<i32> = w.iter().map(|x| x.2).collect();
                    let media = self.call(Kind::Other, || self.remote.refer(&ids)).await?;
                    let (mut seqs, mut outs) = (vec![], vec![]);
                    for ((seq, v, _), m) in w.iter().zip(media) {
                        match m {
                            Some(m) => {
                                seqs.push(*seq);
                                outs.push(out(*seq, *v, m));
                            }
                            None => self.store.share_mark(&s.id, &[*seq], 2)?,
                        }
                    }
                    self.share_note(s, &seqs, self.post_all(there, &outs).await?)?;
                }
            }
            for g in plain.chunks(GROUP_MAX) {
                let (me, there2, id) = (self.clone(), there.clone(), s.id.clone());
                let made = self
                    .prepare(g, move |_, f| {
                        let (me, there, id) = (me.clone(), there2.clone(), id.clone());
                        async move {
                            let k = crypto::shared_file_key(&key, &f.item.id);
                            let mut v = vec![];
                            for up in me.copy_up(&f, Some(k), &format!("{}.nxe", f.item.id), Look::File, &id).await? {
                                v.push(me.call(Kind::Stage, || there.stage(&up, None)).await?);
                            }
                            anyhow::Ok(v)
                        }
                    })
                    .await?;
                let (mut seqs, mut outs) = (vec![], vec![]);
                for ((seq, _), m) in g.iter().zip(made) {
                    match m {
                        Some(m) => {
                            for (v, m) in m.into_iter().enumerate() {
                                seqs.push(*seq);
                                outs.push(out(*seq, v as u32, m));
                            }
                        }
                        None => self.store.share_mark(&s.id, &[*seq], 2)?,
                    }
                }
                self.share_note(s, &seqs, self.post_all(there, &outs).await?)?;
            }
        }
        bail!("{}", t("Telegram chưa nhận đủ file, hãy thử lại", "Telegram did not accept every file, try again"))
    }

    fn share_note(&self, s: &Share, seqs: &[u32], r: Vec<RResult<()>>) -> Result<()> {
        for (seq, r) in seqs.iter().zip(r) {
            match r {
                Ok(()) => self.store.share_mark(&s.id, &[*seq], 1)?,
                // The next round gets a fresh reference.
                Err(RemoteErr::PartsExpired) => {}
                Err(_) => self.store.share_mark(&s.id, &[*seq], 2)?,
            }
        }
        self.shares_dirty.store(true, Ordering::Relaxed);
        Ok(())
    }

    /// Posts something that is not a file of the user, and returns its message.
    async fn post_own(&self, there: &Arc<dyn Remote>, body: &[u8], name: &str, caption: &str) -> Result<i32> {
        let up = self.put_bytes(body, name, Look::File).await?;
        let r = random_i64();
        match self.call(Kind::Send, || there.send_file(&up, caption, None, r)).await {
            Ok(id) => Ok(id),
            Err(RemoteErr::Duplicate) => {
                let page = self.call(Kind::Other, || there.history(0, 0)).await?;
                page.iter().find(|m| m.text == caption).map(|m| m.id).ok_or_else(|| anyhow!("history"))
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Posts the thumbnails and then the list that makes the share usable.
    async fn share_publish(
        self: &Arc<Self>,
        s: &Share,
        there: &Arc<dyn Remote>,
        key: &Master,
        files: &[(u32, Arc<FileInfo>)],
        have: &HashMap<(u32, u32), (i32, u64)>,
    ) -> Result<()> {
        let mut previews = vec![];
        let (mut body, mut items): (Vec<u8>, Vec<Prev>) = (vec![], vec![]);
        for (i, (_, f)) in files.iter().enumerate() {
            let id = &f.item.id;
            if matches!(f.item.cat, Cat::Image | Cat::Video | Cat::Doc) && safe_id(id) {
                if !self.thumb_path(id).exists() {
                    match self.pack_thumb(id).await {
                        Err(e) if fatal(&e) => return Err(e),
                        Ok(true) => {}
                        _ => {
                            let (me, it) = (self.clone(), f.item.clone());
                            tokio::task::spawn_blocking(move || {
                                if let Some(j) = me.local(&it, true).and_then(|p| (me.hooks.thumb)(&p)) {
                                    me.put_thumb(&it.id, &j);
                                }
                            })
                            .await?;
                        }
                    }
                }
                if let Ok(j) = std::fs::read(self.thumb_path(id))
                    && !j.is_empty()
                    && j.len() < 512 << 10
                {
                    let b = crypto::seal(key, &[id.as_bytes(), b"\0", &j[..]].concat());
                    items.push(Prev(id.clone(), body.len() as u32, b.len() as u32, 0, 0));
                    body.extend(b);
                }
            }
            if !items.is_empty() && (body.len() > THUMB_PACK || i + 1 == files.len()) {
                let msg = self.post_own(there, &std::mem::take(&mut body), "nexdrive-previews.bin", &format!("{THUMBS}{i}")).await?;
                previews.extend(items.drain(..).map(|p| (msg, true, p)));
            }
        }
        let folders: Vec<Item> = {
            let ids = self.store.share_items(&s.id)?.into_iter().filter(|i| i.2 == 3);
            ids.filter_map(|i| self.store.item(&i.1).ok().flatten()).collect()
        };
        let known: HashSet<&str> = folders.iter().map(|f| f.id.as_str()).collect();
        let node = |it: &Item| SnapNode {
            i: it.id.clone(),
            p: if known.contains(it.parent.as_str()) { it.parent.clone() } else { String::new() },
            f: it.is_folder(),
            n: it.name.clone(),
            s: it.size,
            m: it.mtime,
            c: it.created,
            h: String::new(),
            e: false,
            t: 0,
            x: false,
            v: 0,
            l: vec![],
        };
        let mut nodes: Vec<SnapNode> = folders.iter().map(node).collect();
        let mut keys = vec![];
        for (seq, f) in files {
            let l: Vec<_> = (0..).map_while(|v| have.get(&(*seq, v)).map(|(m, z)| (v, *m, *z))).collect();
            nodes.push(SnapNode { h: f.hash.clone(), e: true, v: l.len() as u32, l, ..node(&f.item) });
            let k = if f.item.enc { self.file_key(&f.item.id)? } else { crypto::shared_file_key(key, &f.item.id) };
            keys.push((f.item.id.clone(), B64.encode(k)));
        }
        let files = Snapshot { nodes, albums: vec![], items: vec![], previews, keys, shares: vec![] };
        let list = serde_json::to_vec(&Manifest { v: 1, name: s.name.clone(), files })?;
        self.post_own(there, &crypto::seal(key, &list), "nexdrive-share.bin", LIST).await?;
        Ok(())
    }

    // ---- receiving ----

    /// The newest list in a share's channel.
    async fn find_list(&self, there: &Arc<dyn Remote>) -> Result<Option<(i32, u64)>> {
        let mut before = 0;
        loop {
            let page = self.call(Kind::Other, || there.history(0, before)).await?;
            let Some(last) = page.last() else { return Ok(None) };
            if let Some(m) = page.iter().find(|m| m.text == LIST && m.file.is_some()) {
                return Ok(Some((m.id, m.file.as_ref().map_or(0, |f| f.1))));
            }
            before = last.id;
        }
    }
    async fn read_list(&self, there: &Arc<dyn Remote>, (msg, size): (i32, u64), key: &Master) -> Result<Manifest> {
        if size > LIST_MAX {
            bail!("size");
        }
        let mut data = Vec::with_capacity(size as usize);
        while (data.len() as u64) < size {
            let off = data.len() as u64;
            let b = self.call(Kind::View, || there.read(msg, off)).await?;
            if b.is_empty() {
                break;
            }
            data.extend(b);
        }
        let bad = || anyhow!("{}", t("Link này không mở được danh sách file", "This link does not open the list of files"));
        let mut m: Manifest = serde_json::from_slice(&crypto::open(key, &data).ok_or_else(bad)?)?;
        // Somebody else wrote this, so nothing in it is taken on trust.
        m.name = m.name.chars().filter(|c| !c.is_control()).take(100).collect();
        let f = &mut m.files;
        f.nodes.retain(|n| {
            let whole: u64 = n.l.iter().fold(0, |a, l| a.saturating_add(l.2));
            safe_id(&n.i) && (n.f || n.s > 0 && n.s <= whole && n.e && n.l.len() == n.v as usize)
        });
        for n in &mut f.nodes {
            (n.t, n.x) = (0, false);
        }
        f.previews.retain(|(_, _, p)| safe_id(&p.0) && p.2 <= 1 << 20 && p.4 <= 4 << 20);
        f.keys.retain(|k| key_of(&k.1).is_some());
        f.albums.clear();
        f.items.clear();
        f.shares.clear();
        Ok(m)
    }

    pub(crate) async fn share_open(self: &Arc<Self>, text: String, pass: Option<String>) -> Result<()> {
        let Some(l) = ShareLink::parse(&text) else {
            bail!(
                "{}",
                if invite_of(&text).is_some() {
                    t("Link này mở bằng Telegram, không phải NexDrive", "This link opens in Telegram, not in NexDrive")
                } else {
                    t("Đây không phải link chia sẻ của NexDrive", "This is not a NexDrive share link")
                }
            )
        };
        if let Some(mut s) = self.store.shares()?.into_iter().find(|s| invite_of(&s.link).as_ref() == Some(&l.invite)) {
            if s.kind != ShareKind::Guest {
                bail!("{}", t("Đây là link do chính bạn tạo. Hãy gửi nó cho người nhận.", "You made this link yourself. Send it to somebody."));
            }
            if !s.ready && self.share_look(&mut s).await.is_ok() && s.ready {
                self.commit(vec![Op::Share(Box::new(s.clone()))])?;
            }
            self.emit(Event::ShareOpened(s.id));
            return Ok(());
        }
        if l.check.is_some() && pass.is_none() {
            self.emit(Event::SharePass { link: text, wrong: false });
            return Ok(());
        }
        let (secret, p) = (l.secret, pass.filter(|_| l.check.is_some()));
        let key = tokio::task::spawn_blocking(move || crypto::share_key(&secret, p.as_deref())).await??;
        if l.check.is_some_and(|c| c != crypto::share_check(&key)) {
            self.emit(Event::SharePass { link: text, wrong: true });
            return Ok(());
        }
        let chan = match self.call(Kind::Other, || self.remote.join(&l.invite)).await {
            Ok(Joined::In { chan, .. }) => chan,
            Ok(Joined::Waiting) => {
                self.toast(true, t("Đã gửi yêu cầu. Khi người chia sẻ duyệt, hãy mở lại link này.", "Request sent. Open this link again once the owner has approved it."));
                return Ok(());
            }
            Err(RemoteErr::Other(e)) if e.contains("INVITE_HASH") => bail!("{}", t("Link đã hết hạn hoặc đã ngừng chia sẻ", "This link has expired or is no longer shared")),
            Err(RemoteErr::Other(e)) if e.contains("CHANNELS_TOO_MUCH") => {
                bail!("{}", t("Tài khoản Telegram đã có quá nhiều kênh và nhóm. Hãy rời bớt rồi thử lại.", "This Telegram account is in too many channels and groups. Leave some and try again."))
            }
            Err(e) => return Err(e.into()),
        };
        let mut s = Share {
            id: new_id(),
            kind: ShareKind::Guest,
            name: t("Đang được chuẩn bị", "Being prepared").into(),
            chan,
            link: ShareLink::write(&format!("https://t.me/+{}", l.invite), &l.secret, l.check),
            key: B64.encode(key),
            ts: now(),
            locked: l.check.is_some(),
            until: 0,
            ask: false,
            files: 0,
            bytes: 0,
            skipped: 0,
            ready: false,
            full: false,
        };
        // Joined already: whatever goes wrong now, the share has to be in the list.
        let _ = self.share_look(&mut s).await;
        let id = s.id.clone();
        self.commit(vec![Op::Share(Box::new(s))])?;
        self.emit(Event::ShareOpened(id));
        Ok(())
    }

    /// Fills in the name and size of an opened share, once its owner has posted everything.
    async fn share_look(&self, s: &mut Share) -> Result<()> {
        let there = self.remote.channel(s.chan);
        let key = key_of(&s.key).ok_or_else(|| anyhow!("key"))?;
        if let Some(at) = self.find_list(&there).await? {
            let m = self.read_list(&there, at, &key).await?;
            s.name = m.name;
            s.files = m.files.nodes.iter().filter(|n| !n.f).count() as u32;
            s.bytes = m.files.nodes.iter().fold(0, |a, n| a.saturating_add(n.s));
            s.ready = true;
        }
        Ok(())
    }

    /// Keeps an entered share up to date.
    pub(crate) async fn guest_sync(self: &Arc<Self>) {
        loop {
            self.emit(Event::Sync { busy: true, error: None });
            let r = self.guest_pull().await;
            let error = r.err().map(|e| match e.downcast_ref::<RemoteErr>() {
                Some(x) if no_channel(x) => t("Người chia sẻ đã ngừng chia sẻ mục này", "The owner no longer shares this").into(),
                _ => e.to_string(),
            });
            self.emit(Event::Sync { busy: false, error });
            let _ = tokio::time::timeout(GUEST_POLL, self.sync_now.notified()).await;
        }
    }
    async fn guest_pull(self: &Arc<Self>) -> Result<()> {
        let Some(at) = self.find_list(&self.remote).await? else {
            bail!("{}", t("Người chia sẻ vẫn đang đưa file lên, hãy quay lại sau", "The owner is still adding the files. Come back later."))
        };
        if self.store.meta("list")? == Some(at.0.to_string()) {
            return Ok(());
        }
        let key = self.key.lock().ok_or_else(|| anyhow!("key"))?;
        let m = self.read_list(&self.remote, at, &key).await?;
        let me = self.clone();
        tokio::task::spawn_blocking(move || {
            me.store.reset_projection()?;
            me.store.import(&m.files)
        })
        .await??;
        self.store.set_meta("list", &at.0.to_string())?;
        self.changed();
        self.emit(Event::Thumbs);
        Ok(())
    }

    /// Copies files of an entered share into this vault. They are posted by reference, so nothing is transferred.
    async fn share_save(self: &Arc<Self>, g: Arc<Inner>, ids: Vec<Id>, folder: String) -> Result<()> {
        self.unlocked()?;
        self.toast(true, t("Đang lưu vào kho của bạn…", "Saving to your library…"));
        let (me, g2) = (self.clone(), g.clone());
        let files = tokio::task::spawn_blocking(move || {
            let (mut ops, mut made, mut files, mut keys) = (vec![], HashMap::new(), vec![], vec![]);
            let parent = me.ensure_dir("", &folder, &mut ops, &mut made);
            let mut stack: Vec<(Item, Id)> = vec![];
            for id in &ids {
                stack.extend(g2.store.item(id)?.map(|i| (i, parent.clone())));
            }
            while let Some((it, to)) = stack.pop() {
                if it.is_folder() {
                    let id = me.ensure_dir(&to, &it.name, &mut ops, &mut made);
                    stack.extend(g2.store.children(&it.id)?.into_iter().map(|c| (c, id.clone())));
                    continue;
                }
                let Some(f) = g2.store.file(&it.id)?.filter(|f| f.complete) else { continue };
                if let Some(old) = me.store.find_child(&to, &it.name, false)?
                    && !f.hash.is_empty()
                    && me.store.hash_of(&old)? == f.hash
                {
                    continue; // saved before
                }
                let id = new_id();
                keys.push((id.clone(), B64.encode(g2.file_key(&it.id)?)));
                files.push((f, id, to));
            }
            for k in keys.chunks(20) {
                ops.push(Op::FileKeys { keys: k.to_vec() });
            }
            if !ops.is_empty() {
                me.commit(ops)?;
            }
            anyhow::Ok(files)
        })
        .await??;
        let (mut saved, mut failed) = (0, 0);
        for part in files.chunks(20) {
            let msgs: Vec<i32> = part.iter().flat_map(|(f, ..)| f.vols.iter().map(|v| v.msg)).collect();
            let mut media = vec![];
            for m in msgs.chunks(100) {
                media.extend(g.call(Kind::Other, || g.remote.refer(m)).await?);
            }
            let mut media = media.into_iter();
            let mut js = JoinSet::new();
            for (f, id, to) in part {
                let mine: Vec<Option<Staged>> = media.by_ref().take(f.vols.len()).collect();
                let meta = FileMeta {
                    id: id.clone(),
                    name: self.store.free_name(to, &f.item.name)?,
                    parent: to.clone(),
                    size: f.item.size,
                    mtime: f.item.mtime,
                    ts: now(),
                    hash: f.hash.clone(),
                    enc: true,
                    i: 0,
                    n: f.vols.len() as u32,
                };
                let (me, g, f) = (self.clone(), g.clone(), f.clone());
                js.spawn(async move {
                    let mut sent = vec![];
                    for (i, m) in mine.into_iter().enumerate() {
                        let media = m.ok_or(RemoteErr::NotFound)?;
                        let caption = me.caption(&FileMeta { i: i as u32, ..meta.clone() })?;
                        let id = me.post(Outgoing { media, caption, random_id: random_i64() }).await?;
                        sent.push((id.unwrap_or(-1), f.vols[i].size));
                    }
                    if sent.iter().all(|s| s.0 > 0) {
                        me.store.add_file(&meta, &sent)?;
                    }
                    if let Ok(j) = std::fs::read(g.thumb_path(&f.item.id)) {
                        me.put_thumb(&meta.id, &j);
                        me.store.want_preview(&meta.id)?;
                    }
                    anyhow::Ok(())
                });
            }
            while let Some(r) = js.join_next().await {
                match r? {
                    Ok(()) => saved += 1,
                    Err(_) => failed += 1,
                }
            }
            self.changed();
        }
        self.sync_now.notify_one();
        let files = |n: i32| format!("{n} {}", t("file", if n == 1 { "file" } else { "files" }));
        if failed > 0 {
            bail!("{} {}", files(failed), t("chưa lưu được, hãy thử lại", "could not be saved, try again"));
        }
        self.toast(true, format!("{} {}", t("Đã lưu vào kho của bạn:", "Saved to your library:"), files(saved)));
        Ok(())
    }
}

impl Engine {
    /// Copies files from an entered share into a top-level folder of this account's library.
    pub fn save_from(&self, guest: &Engine, ids: Vec<Id>, folder: String) {
        let (me, g) = (self.inner.clone(), guest.inner.clone());
        self.rt.spawn(async move {
            if let Err(e) = me.share_save(g, ids, folder).await {
                me.toast(false, e.to_string());
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links() {
        let secret = [7; 32];
        let open = ShareLink::write("https://t.me/+AbCdEf123456", &secret, None);
        let l = ShareLink::parse(&format!("Look: {open}, bye")).unwrap();
        assert_eq!((l.invite.as_str(), l.secret, l.check), ("AbCdEf123456", secret, None));
        let locked = ShareLink::write("https://t.me/joinchat/AbCdEf-_3456", &secret, Some([1, 2, 3, 4]));
        assert_eq!(ShareLink::parse(&locked).unwrap().check, Some([1, 2, 3, 4]));
        for bad in ["", "https://t.me/+AbCdEf123456", "https://t.me/+AbCdEf123456#nx1kAAAA", "https://example.com/#nx1k", "t.me/+a/../b#nx1k"] {
            assert_eq!(ShareLink::parse(bad), None, "{bad}");
        }
        // A shared key says nothing about the vault, and the password matters.
        let k = crypto::share_key(&secret, Some("mật khẩu")).unwrap();
        assert_ne!(k, crypto::share_key(&secret, Some("mat khau")).unwrap());
        assert_ne!(k, crypto::share_key(&secret, None).unwrap());
    }
}
