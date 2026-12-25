//! Reads and writes the journal on the channel. Message ID order is the shared order for every device.
use crate::crypto;
use crate::engine::{Event, Inner, Kind};
use crate::model::*;
use crate::remote::*;
use crate::store::{Entry, Snapshot};
use anyhow::{Result, anyhow};
use base64::{Engine as _, engine::general_purpose::STANDARD_NO_PAD as B64};
use std::sync::Arc;
use std::sync::atomic::Ordering;

const J: &str = "nx1j ";
const F: &str = "nx1f ";
pub(crate) const S: &str = "nx1s ";
const E: &str = "nx1e ";
/// Write a snapshot after this many new messages, so a new device does not have to read from the beginning.
const SNAP_EVERY: i64 = 500;

enum Parsed {
    Entry(Entry),
    Skip,
    Locked,
}

pub(crate) fn need_key() -> &'static str {
    crate::lang::t("Kho đã mã hoá, cần nhập mật khẩu kho", "This vault is encrypted: enter its password")
}

impl Inner {
    /// If the vault is encrypted and this PC has no key, return an error and never send plaintext.
    pub(crate) fn wrap(&self, text: String, encrypt: bool) -> Result<String> {
        match &*self.key.lock() {
            Some(k) if encrypt => Ok(format!("{E}{}", B64.encode(crypto::seal(k, text.as_bytes())))),
            None if encrypt && self.store.key_info()?.is_some() => Err(anyhow!("{}", need_key())),
            _ => Ok(text),
        }
    }

    pub(crate) fn caption(&self, m: &FileMeta) -> Result<String> {
        let mut m = m.clone();
        loop {
            let s = self.wrap(format!("{F}{}", serde_json::to_string(&m)?), m.enc)?;
            if s.encode_utf16().count() <= 1000 {
                return Ok(s);
            }
            // The full name is always in the journal; the caption is only a fallback.
            let keep = m.name.chars().count() * 3 / 4;
            let e = ext(&m.name);
            m.name = m.name.chars().take(keep.saturating_sub(e.len() + 1)).collect::<String>() + "." + &e;
        }
    }

    fn parse(&self, m: &RemoteMsg) -> Parsed {
        let mut text = m.text.clone();
        if let Some(b) = text.strip_prefix(E) {
            let Some(k) = *self.key.lock() else { return Parsed::Locked };
            match B64.decode(b).ok().and_then(|c| crypto::open(&k, &c)).and_then(|p| String::from_utf8(p).ok()) {
                Some(t) => text = t,
                None => return Parsed::Skip,
            }
        }
        if let Some(j) = text.strip_prefix(J).and_then(|b| serde_json::from_str(b).ok()) {
            return Parsed::Entry(Entry::Journal(j));
        }
        if text.starts_with(S) {
            return Parsed::Skip;
        }
        let Some((name, size)) = &m.file else { return Parsed::Skip };
        if let Some(f) = text.strip_prefix(F).and_then(|b| serde_json::from_str::<FileMeta>(b).ok()) {
            return if crate::engine::safe_id(&f.id) { Parsed::Entry(Entry::File(f, *size)) } else { Parsed::Skip };
        }
        // Files posted straight to the channel from a Telegram app: the ID is derived from the message, so it is the same on every device.
        let meta = FileMeta {
            id: format!("tg{}", m.id),
            name: name.clone(),
            parent: String::new(),
            size: *size,
            mtime: m.date,
            ts: m.date,
            hash: String::new(),
            enc: false,
            i: 0,
            n: 1,
        };
        Parsed::Entry(Entry::File(meta, *size))
    }

    /// Sends all pending operations.
    pub(crate) async fn push(&self) -> Result<()> {
        while let Some((seq, j, rid, ops)) = self.store.outbox_next()? {
            let secret = !ops.iter().any(|o| matches!(o, Op::Key(_)));
            let text = self.wrap(format!("{J}{}", serde_json::to_string(&Journal { j, ops })?), secret)?;
            match self.call(Kind::Send, || self.remote.send_text(&text, rid)).await {
                Ok(()) | Err(RemoteErr::Duplicate) => self.store.outbox_sent(seq)?,
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    /// Pulls new messages. Returns `true` if a full rebuild is needed.
    async fn pull(self: &Arc<Self>) -> Result<bool> {
        let start = self.store.cursor()?;
        let mut msgs: Vec<RemoteMsg> = vec![];
        let mut before = 0;
        let mut floor = start;
        loop {
            let page = self.call(Kind::Other, || self.remote.history(floor, before)).await?;
            let Some(last) = page.last().map(|m| m.id) else { break };
            for m in page {
                if start == 0
                    && floor == 0
                    && let Some(s) = m.text.strip_prefix(S).and_then(|b| serde_json::from_str::<SnapMeta>(b).ok())
                {
                    match self.load_snapshot(&m, &s).await {
                        Ok(true) => floor = s.upto,
                        Ok(false) => {
                            self.emit(Event::NeedKey(false));
                            return Ok(false);
                        }
                        // If a snapshot is corrupt, read the older journal instead of giving up.
                        Err(_) => {}
                    }
                }
                if m.id > floor {
                    msgs.push(m);
                }
            }
            before = last;
            if last <= floor + 1 {
                break;
            }
        }
        msgs.sort_by_key(|m| m.id);
        let mut cursor = floor.max(start);
        let mut entries = vec![];
        let mut locked = false;
        for m in &msgs {
            // The key is in the journal right before the first encrypted data.
            match self.parse(m) {
                Parsed::Entry(e) => entries.push((m.id, e)),
                Parsed::Skip => {}
                Parsed::Locked => {
                    locked = true;
                    break;
                }
            }
            cursor = m.id;
        }
        let was_locked = locked;
        if cursor > start || !entries.is_empty() {
            let me = self.clone();
            let n = msgs.len() as i64;
            let copies = start == 0
                || entries.iter().any(|(_, e)| matches!(e, Entry::Journal(j) if j.ops.iter().any(|o| matches!(o, Op::Previews { .. }))));
            let (changed, rejected) =
                tokio::task::spawn_blocking(move || me.store.apply_log(&entries, cursor)).await??;
            let since = self.store.meta("since_snap")?.and_then(|v| v.parse::<i64>().ok()).unwrap_or(0) + n;
            self.store.set_meta("since_snap", &since.to_string())?;
            if changed || start == 0 {
                self.changed();
            }
            if copies {
                self.emit(Event::Thumbs);
            }
            if rejected && start > 0 {
                return Ok(true);
            }
        }
        if was_locked {
            self.emit(Event::NeedKey(false));
        }
        Ok(false)
    }

    async fn load_snapshot(self: &Arc<Self>, m: &RemoteMsg, s: &SnapMeta) -> Result<bool> {
        if let Some(info) = &s.key {
            self.store.set_meta("key", &serde_json::to_string(info)?)?;
            let k = *self.key.lock();
            if !k.is_some_and(|k| crypto::matches(&k, info)) {
                return Ok(false);
            }
        }
        let size = m.file.as_ref().map_or(0, |f| f.1);
        let mut data = Vec::with_capacity(size as usize);
        while (data.len() as u64) < size {
            let off = data.len() as u64;
            let b = self.call(Kind::Down, || self.remote.read(m.id, off)).await?;
            if b.is_empty() {
                break;
            }
            data.extend(b);
        }
        if s.key.is_some() {
            let k = self.key.lock().ok_or_else(|| anyhow!("missing key"))?;
            data = crypto::open(&k, &data).ok_or_else(|| anyhow!("snapshot"))?;
        }
        let snap: Snapshot = serde_json::from_slice(&data)?;
        let me = self.clone();
        tokio::task::spawn_blocking(move || me.store.import(&snap)).await??;
        Ok(true)
    }

    pub(crate) async fn snapshot(&self) -> Result<()> {
        // Only take a snapshot when the local state matches the journal exactly up to the cursor.
        if self.store.outbox_len()? > 0 || self.store.cursor()? == 0 {
            return Ok(());
        }
        let meta = SnapMeta { upto: self.store.cursor()?, key: self.store.key_info()? };
        let mut data = serde_json::to_vec(&self.store.export()?)?;
        if meta.key.is_some() {
            let Some(k) = *self.key.lock() else { return Ok(()) };
            data = crypto::seal(&k, &data);
        }
        let parts = data.len().div_ceil(WIRE_CHUNK as usize) as i32;
        let up = Uploaded {
            file_id: random_i64(),
            parts,
            big: data.len() > 10 << 20,
            name: "nexdrive-snapshot.bin".into(),
            mime: "application/octet-stream".into(),
            look: Look::File,
        };
        for (i, b) in data.chunks(WIRE_CHUNK as usize).enumerate() {
            self.call(Kind::Data, || self.remote.save_part(up.file_id, i as i32, parts, up.big, b.to_vec())).await?;
        }
        let cap = format!("{S}{}", serde_json::to_string(&meta)?);
        let rid = random_i64();
        match self.call(Kind::Send, || self.remote.send_file(&up, &cap, None, rid)).await {
            Ok(_) | Err(RemoteErr::Duplicate) => {}
            Err(e) => return Err(e.into()),
        }
        self.store.set_meta("since_snap", "0")
    }

    async fn sweep(&self) -> Result<()> {
        loop {
            let ids = self.store.doomed()?;
            if ids.is_empty() {
                return Ok(());
            }
            self.call(Kind::Other, || self.remote.delete(&ids)).await?;
            self.store.doomed_done(&ids)?;
        }
    }

    pub(crate) async fn sync_once(self: &Arc<Self>) {
        if self.key.lock().is_none() && self.store.key_info().is_ok_and(|k| k.is_some()) {
            return self.emit(Event::NeedKey(false));
        }
        self.emit(Event::Sync { busy: true, error: None });
        let r = async {
            let guard = self.sync_lock.lock().await;
            self.push().await?;
            let again = self.pull().await?;
            drop(guard);
            if again {
                self.rebuild().await?;
            }
            // Only delete messages once the delete operation is in the journal.
            if self.store.outbox_len()? == 0 {
                self.sweep().await?;
            }
            let since = self.store.meta("since_snap")?.and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
            if since >= SNAP_EVERY {
                let _g = self.sync_lock.lock().await;
                self.snapshot().await?;
            }
            anyhow::Ok(())
        }
        .await;
        self.transfers_dirty.store(true, Ordering::Relaxed);
        if let Some(RemoteErr::Auth) = r.as_ref().err().and_then(|e| e.downcast_ref()) {
            self.emit(Event::LoggedOut);
        }
        self.emit(Event::Sync { busy: false, error: r.err().map(|e| e.to_string()) });
    }

    pub(crate) async fn rebuild(self: &Arc<Self>) -> Result<()> {
        let _g = self.sync_lock.lock().await;
        self.push().await?;
        self.store.reset_projection()?;
        self.pull().await?;
        self.changed();
        Ok(())
    }
}
