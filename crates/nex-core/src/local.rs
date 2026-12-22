//! Simulated channel on disk, used by demo mode and tests. No account needed.
use crate::model::now;
use crate::remote::*;
use async_trait::async_trait;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

#[derive(Serialize, Deserialize, Clone)]
struct Msg {
    date: i64,
    text: String,
    file: Option<(String, u64)>,
}
#[derive(Default)]
struct Inner {
    msgs: BTreeMap<i32, Msg>,
    parts: HashMap<i64, BTreeMap<i32, Vec<u8>>>,
    seen: HashSet<i64>,
    next: i32,
}
pub struct LocalRemote {
    dir: PathBuf,
    s: Mutex<Inner>,
    max_parts: u32,
    /// Delay per part, so progress is visible in the demo.
    pub delay_ms: AtomicU64,
    /// Number of upcoming calls that fail with a network error (tests).
    pub fail_next: AtomicU32,
    pub parts_sent: AtomicU32,
}

impl LocalRemote {
    pub fn open(dir: impl Into<PathBuf>, max_parts: u32) -> std::io::Result<Self> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir)?;
        let msgs: BTreeMap<i32, Msg> = std::fs::read(dir.join("messages.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let next = msgs.keys().last().map_or(1, |k| k + 1);
        Ok(Self {
            dir,
            s: Mutex::new(Inner { msgs, next, ..Default::default() }),
            max_parts,
            delay_ms: 0.into(),
            fail_next: 0.into(),
            parts_sent: 0.into(),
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
        self.s.lock().parts.entry(file_id).or_default().insert(part, bytes);
        Ok(())
    }
    async fn send_file(&self, up: &Uploaded, caption: &str, thumb: Option<Vec<u8>>, rid: i64) -> RResult<i32> {
        self.lag().await?;
        assert!(caption.encode_utf16().count() <= 1024, "caption too long");
        let mut s = self.s.lock();
        if s.parts.get(&up.file_id).map_or(0, |p| p.len()) != up.parts as usize {
            return Err(RemoteErr::PartsExpired);
        }
        if !s.seen.insert(rid) {
            return Err(RemoteErr::Duplicate);
        }
        let data: Vec<u8> = s.parts.remove(&up.file_id).unwrap().into_values().flatten().collect();
        let id = s.next;
        std::fs::write(self.blob(id), &data).map_err(io)?;
        if let Some(t) = thumb {
            std::fs::write(self.dir.join(format!("{id}.jpg")), t).map_err(io)?;
        }
        Ok(self.push(&mut s, Msg { date: now(), text: caption.into(), file: Some((up.name.clone(), data.len() as u64)) }))
    }
    async fn read(&self, msg: i32, offset: u64) -> RResult<Vec<u8>> {
        use std::io::{Read, Seek, SeekFrom};
        self.lag().await?;
        let mut f = std::fs::File::open(self.blob(msg)).map_err(io)?;
        f.seek(SeekFrom::Start(offset)).map_err(io)?;
        let mut v = Vec::new();
        f.take(crate::model::WIRE_CHUNK).read_to_end(&mut v).map_err(io)?;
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
}
