//! Simulated channel on disk, used by demo mode and tests. No account needed.
use crate::model::now;
use crate::remote::*;
use async_trait::async_trait;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

#[derive(Serialize, Deserialize, Clone)]
struct Msg {
    date: i64,
    text: String,
    file: Option<(String, u64)>,
}
#[derive(Default)]
struct Inner {
    msgs: BTreeMap<i32, Msg>,
    staged: HashMap<i64, (Uploaded, Option<Vec<u8>>)>,
    seen: HashSet<i64>,
    next: i32,
}
/// The share channels that several simulated accounts can see.
struct Hub {
    dir: PathBuf,
    /// Unfinished uploads belong to the account, not to a channel.
    parts: Mutex<HashMap<i64, BTreeMap<i32, Vec<u8>>>>,
    open: Mutex<HashMap<i64, Arc<LocalRemote>>>,
}
pub struct LocalRemote {
    dir: PathBuf,
    hub: Arc<Hub>,
    /// Number of the share channel, 0 for a vault.
    chan: i64,
    /// Share channels whose owner approves everyone (tests).
    pub closed: AtomicBool,
    /// How every upload was posted.
    pub looks: Mutex<Vec<Look>>,
    s: Mutex<Inner>,
    max_parts: u32,
    /// Delay per part, so progress is visible in the demo.
    pub delay_ms: AtomicU64,
    /// Number of upcoming calls that fail with a network error (tests).
    pub fail_next: AtomicU32,
    pub parts_sent: AtomicU32,
    /// Full parts and small ranges read so far.
    pub reads: AtomicU32,
    pub ranges: AtomicU32,
    /// Number of upcoming sends answered with a flood wait of `flood_secs` (tests).
    pub flood_sends: AtomicU32,
    pub flood_secs: AtomicU64,
    pub reject_groups: AtomicBool,
    /// Size of every group posted.
    pub groups: Mutex<Vec<usize>>,
}

impl LocalRemote {
    pub fn open(dir: impl Into<PathBuf>, max_parts: u32) -> std::io::Result<Self> {
        let dir = dir.into();
        let hub = dir.join("shares");
        Self::with_hub(dir, hub, max_parts)
    }
    /// An account that shares through the folder `hub`.
    pub fn with_hub(dir: impl Into<PathBuf>, hub: impl Into<PathBuf>, max_parts: u32) -> std::io::Result<Self> {
        Self::make(dir.into(), Arc::new(Hub { dir: hub.into(), parts: Default::default(), open: Default::default() }), 0, max_parts)
    }
    /// Another account that can open the shares of this one.
    pub fn friend(&self, dir: impl Into<PathBuf>) -> std::io::Result<Self> {
        Self::make(dir.into(), self.hub.clone(), 0, self.max_parts)
    }
    pub fn share(&self, chan: Chan) -> Arc<LocalRemote> {
        let mut m = self.hub.open.lock();
        let new = || Arc::new(Self::make(self.hub.dir.join(chan.0.to_string()), self.hub.clone(), chan.0, self.max_parts).expect("share folder"));
        let c = m.entry(chan.0).or_insert_with(new).clone();
        c.delay_ms.store(self.delay_ms.load(Ordering::Relaxed), Ordering::Relaxed);
        c
    }
    fn make(dir: PathBuf, hub: Arc<Hub>, chan: i64, max_parts: u32) -> std::io::Result<Self> {
        std::fs::create_dir_all(&dir)?;
        let msgs: BTreeMap<i32, Msg> = std::fs::read(dir.join("messages.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let next = msgs.keys().last().map_or(1, |k| k + 1);
        Ok(Self {
            dir,
            hub,
            chan,
            closed: false.into(),
            looks: Default::default(),
            s: Mutex::new(Inner { msgs, next, ..Default::default() }),
            max_parts,
            delay_ms: 0.into(),
            fail_next: 0.into(),
            parts_sent: 0.into(),
            reads: 0.into(),
            ranges: 0.into(),
            flood_sends: 0.into(),
            flood_secs: 1.into(),
            reject_groups: false.into(),
            groups: Default::default(),
        })
    }
    fn blob(&self, id: i32) -> PathBuf {
        self.dir.join(format!("{id}.bin"))
    }
    fn push(&self, s: &mut Inner, m: Msg) -> i32 {
        let id = s.next;
        s.next += 1;
        s.msgs.insert(id, m);
        let _ = std::fs::write(self.dir.join("messages.json"), serde_json::to_vec(&s.msgs).unwrap_or_default());
        id
    }
    /// Simulates the user posting a file straight to the channel from a phone.
    pub fn inject(&self, name: &str, data: &[u8]) -> i32 {
        let mut s = self.s.lock();
        let id = self.push(&mut s, Msg { date: now(), text: String::new(), file: Some((name.into(), data.len() as u64)) });
        std::fs::write(self.blob(id), data).unwrap();
        id
    }
    fn post(&self, s: &mut Inner, up: &Uploaded, caption: &str, thumb: Option<Vec<u8>>, rid: i64) -> RResult<i32> {
        assert!(caption.encode_utf16().count() <= 1024, "caption too long");
        if self.hub.parts.lock().get(&up.file_id).map_or(0, |p| p.len()) != up.parts as usize {
            return Err(RemoteErr::PartsExpired);
        }
        if !s.seen.insert(rid) {
            return Err(RemoteErr::Duplicate);
        }
        let data: Vec<u8> = self.hub.parts.lock().remove(&up.file_id).unwrap().into_values().flatten().collect();
        let id = s.next;
        std::fs::write(self.blob(id), &data).map_err(io)?;
        if let Some(t) = thumb {
            std::fs::write(self.dir.join(format!("{id}.jpg")), t).map_err(io)?;
        }
        Ok(self.push(s, Msg { date: now(), text: caption.into(), file: Some((up.name.clone(), data.len() as u64)) }))
    }
    /// Fails with a flood wait while the counter lasts.
    fn flood(&self, left: &AtomicU32) -> RResult<()> {
        let hit = left.try_update(Ordering::SeqCst, Ordering::SeqCst, |v| v.checked_sub(1)).is_ok();
        if hit { Err(RemoteErr::Flood(self.flood_secs.load(Ordering::Relaxed))) } else { Ok(()) }
    }
    async fn lag(&self) -> RResult<()> {
        let d = self.delay_ms.load(Ordering::Relaxed);
        if d > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(d)).await;
        }
        let fail = self.fail_next.try_update(Ordering::SeqCst, Ordering::SeqCst, |v| v.checked_sub(1)).is_ok();
        if fail { Err(RemoteErr::Net("simulated".into())) } else { Ok(()) }
    }
}

fn io(e: std::io::Error) -> RemoteErr {
    if e.kind() == std::io::ErrorKind::NotFound { RemoteErr::NotFound } else { RemoteErr::Other(e.to_string()) }
}

#[async_trait]
impl Remote for LocalRemote {
    async fn history(&self, min_id: i32, before: i32) -> RResult<Vec<RemoteMsg>> {
        let s = self.s.lock();
        let hi = if before == 0 { i32::MAX } else { before };
        Ok(s.msgs
            .iter()
            .rev()
            .filter(|(id, _)| **id > min_id && **id < hi)
            .take(100)
            .map(|(id, m)| RemoteMsg { id: *id, date: m.date, text: m.text.clone(), file: m.file.clone() })
            .collect())
    }
    async fn send_text(&self, text: &str, rid: i64) -> RResult<()> {
        self.lag().await?;
        assert!(text.encode_utf16().count() <= 4096, "message too long");
        let mut s = self.s.lock();
        if !s.seen.insert(rid) {
            return Err(RemoteErr::Duplicate);
        }
        self.push(&mut s, Msg { date: now(), text: text.into(), file: None });
        Ok(())
    }
    async fn save_part(&self, file_id: i64, part: i32, _total: i32, _big: bool, bytes: Vec<u8>) -> RResult<()> {
        self.lag().await?;
        self.parts_sent.fetch_add(1, Ordering::Relaxed);
        self.hub.parts.lock().entry(file_id).or_default().insert(part, bytes);
        Ok(())
    }
    async fn send_file(&self, up: &Uploaded, caption: &str, thumb: Option<Vec<u8>>, rid: i64) -> RResult<i32> {
        self.lag().await?;
        self.flood(&self.flood_sends)?;
        let mut s = self.s.lock();
        self.post(&mut s, up, caption, thumb, rid)
    }
    async fn stage(&self, up: &Uploaded, thumb: Option<Vec<u8>>) -> RResult<Staged> {
        self.lag().await?;
        let mut s = self.s.lock();
        if self.hub.parts.lock().get(&up.file_id).map_or(0, |p| p.len()) != up.parts as usize {
            return Err(RemoteErr::PartsExpired);
        }
        s.staged.insert(up.file_id, (up.clone(), thumb));
        self.looks.lock().push(up.look);
        Ok(Staged { id: up.file_id, access_hash: 0, reference: vec![], photo: up.look == Look::Photo })
    }
    async fn send_group(&self, items: &[Outgoing]) -> RResult<Vec<Option<i32>>> {
        self.lag().await?;
        assert!((1..=GROUP_MAX).contains(&items.len()));
        self.flood(&self.flood_sends)?;
        let mut s = self.s.lock();
        // Like Telegram: one bad message rejects the whole group.
        if items.iter().any(|x| s.seen.contains(&x.random_id)) {
            return Err(RemoteErr::Duplicate);
        }
        if items.len() > 1 && self.reject_groups.load(Ordering::Relaxed) {
            return Err(RemoteErr::Other("MEDIA_INVALID".into()));
        }
        self.groups.lock().push(items.len());
        items
            .iter()
            .map(|x| {
                // Posted again from another channel, like a document that Telegram already has.
                if !x.media.reference.is_empty() {
                    let from = String::from_utf8_lossy(&x.media.reference).into_owned();
                    let (path, name) = from.split_once('|').ok_or(RemoteErr::NotFound)?;
                    s.seen.insert(x.random_id);
                    let size = std::fs::copy(path, self.blob(s.next)).map_err(io)?;
                    return Ok(Some(self.push(&mut s, Msg { date: now(), text: x.caption.clone(), file: Some((name.into(), size)) })));
                }
                let (up, thumb) = s.staged.remove(&x.media.id).ok_or(RemoteErr::PartsExpired)?;
                self.post(&mut s, &up, &x.caption, thumb, x.random_id).map(Some)
            })
            .collect()
    }
    async fn read(&self, msg: i32, offset: u64) -> RResult<Vec<u8>> {
        use std::io::{Read, Seek, SeekFrom};
        self.lag().await?;
        self.reads.fetch_add(1, Ordering::Relaxed);
        let mut f = std::fs::File::open(self.blob(msg)).map_err(io)?;
        f.seek(SeekFrom::Start(offset)).map_err(io)?;
        let mut v = Vec::new();
        f.take(crate::model::WIRE_CHUNK).read_to_end(&mut v).map_err(io)?;
        Ok(v)
    }
    async fn read_at(&self, msg: i32, offset: u64, len: u32) -> RResult<Vec<u8>> {
        use std::io::{Read, Seek, SeekFrom};
        assert!(offset % 1024 == 0 && len % 1024 == 0 && len > 0 && len <= 512 << 10);
        assert!(offset >> 20 == (offset + len as u64 - 1) >> 20, "crosses a megabyte");
        self.lag().await?;
        self.ranges.fetch_add(1, Ordering::Relaxed);
        let mut f = std::fs::File::open(self.blob(msg)).map_err(io)?;
        f.seek(SeekFrom::Start(offset)).map_err(io)?;
        let mut v = Vec::new();
        f.take(len as u64).read_to_end(&mut v).map_err(io)?;
        Ok(v)
    }
    async fn thumb(&self, msg: i32) -> RResult<Option<Vec<u8>>> {
        Ok(std::fs::read(self.dir.join(format!("{msg}.jpg"))).ok())
    }
    async fn delete(&self, msgs: &[i32]) -> RResult<()> {
        let mut s = self.s.lock();
        for m in msgs {
            s.msgs.remove(m);
            let _ = std::fs::remove_file(self.blob(*m));
            let _ = std::fs::remove_file(self.dir.join(format!("{m}.jpg")));
        }
        let _ = std::fs::write(self.dir.join("messages.json"), serde_json::to_vec(&s.msgs).unwrap_or_default());
        Ok(())
    }
    fn max_parts(&self) -> u32 {
        self.max_parts
    }
    async fn refer(&self, msgs: &[i32]) -> RResult<Vec<Option<Staged>>> {
        self.lag().await?;
        let s = self.s.lock();
        let one = |id: &i32| {
            let (name, _) = s.msgs.get(id)?.file.clone()?;
            let reference = format!("{}|{name}", self.blob(*id).display()).into_bytes();
            Some(Staged { id: *id as i64, access_hash: 0, reference, photo: false })
        };
        Ok(msgs.iter().map(one).collect())
    }
    async fn new_channel(&self, title: &str, about: &str) -> RResult<Chan> {
        self.lag().await?;
        assert!(about.contains(SHARE_MARK));
        let id = crate::model::random_i64().unsigned_abs() as i64 >> 12;
        self.share((id, 1));
        std::fs::write(self.hub.dir.join(id.to_string()).join("title"), title).map_err(io)?;
        Ok((id, 1))
    }
    fn channel(&self, chan: Chan) -> Arc<dyn Remote> {
        self.share(chan)
    }
    async fn invite(&self, _until: i64, ask: bool) -> RResult<String> {
        self.closed.store(ask, Ordering::Relaxed);
        Ok(format!("https://t.me/+local{:020}", self.chan))
    }
    async fn join(&self, hash: &str) -> RResult<Joined> {
        self.lag().await?;
        let gone = || RemoteErr::Other("INVITE_HASH_EXPIRED".into());
        let id: i64 = hash.strip_prefix("local").and_then(|h| h.parse().ok()).ok_or_else(gone)?;
        let title = std::fs::read_to_string(self.hub.dir.join(id.to_string()).join("title")).map_err(|_| gone())?;
        if self.share((id, 1)).closed.load(Ordering::Relaxed) {
            return Ok(Joined::Waiting);
        }
        Ok(Joined::In { chan: (id, 1), title })
    }
    async fn destroy(&self) -> RResult<()> {
        self.lag().await?;
        assert_ne!(self.chan, 0, "a vault must never be deleted");
        let mut s = self.s.lock();
        *s = Inner { next: s.next, ..Default::default() };
        std::fs::remove_dir_all(&self.dir).map_err(io)
    }
    async fn leave(&self) -> RResult<()> {
        self.lag().await
    }
}
