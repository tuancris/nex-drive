use crate::crypto::{self, Master};
use crate::lang::t;
use crate::mail::Mail;
use crate::model::*;
use crate::remote::*;
use crate::share::{ShareInfo, ShareOpts};
use crate::store::Store;
use anyhow::{Result, bail};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::runtime::Handle;
use tokio::sync::{Notify, Semaphore};
use tokio::task::AbortHandle;

const POLL: Duration = Duration::from_secs(20);
const BACKUP_EVERY: Duration = Duration::from_secs(300);

#[derive(Debug, Clone)]
pub enum Cmd {
    List { seq: u64, view: View, sort: SortBy, desc: bool },
    Folders,
    Do(Vec<Op>),
    /// Permanently deletes everything in the trash.
    EmptyTrash,
    Upload { paths: Vec<PathBuf>, parent: Id },
    /// Uploads documents that are not plain files, such as `content://` addresses on Android.
    UploadDocs { docs: Vec<DocIn>, parent: Id },
    Download { ids: Vec<Id>, dir: PathBuf },
    /// Downloads to the cache, then reports [`Event::Ready`].
    Fetch { id: Id, purpose: Purpose },
    /// Shows a file in the viewer. Pictures appear first as a smaller copy, see [`Event::Medium`]; without `full`
    /// that is all, if there is one.
    View { id: Id, full: bool },
    /// The viewer moved on: stop the download, but keep what is already here.
    Unview(Id),
    /// Loads the smaller copy of a picture that will probably be shown next.
    Warm(Id),
    /// Compares a folder on this device with one in the vault, see [`Event::Check`].
    Check { folder: Id, path: PathBuf },
    /// Uploads what a check found missing.
    Complete(Box<crate::verify::Check>),
    Thumb(Id),
    Stream(Id),
    Pause(Option<i64>),
    Resume(Option<i64>),
    Cancel(i64),
    ClearDone,
    BackupAdd(PathBuf),
    /// The same, under a name of its own, so that the cameras of two phones do not share a folder.
    BackupAs { path: PathBuf, name: String },
    BackupDel(i64),
    BackupNow,
    Sync,
    /// Reports the whole state again, for a UI that has just switched to this account.
    Refresh,
    Rebuild,
    SetKey(String),
    /// Shares files and folders, see [`Event::Shared`].
    Share { ids: Vec<Id>, name: String, opts: ShareOpts },
    /// Ends a share for everyone, or forgets one that was opened.
    ShareStop(Id),
    ShareRetry(Id),
    /// Opens somebody's link, see [`Event::ShareOpened`] and [`Event::SharePass`].
    ShareOpen { link: String, pass: Option<String> },
    Logout,
}

#[derive(Debug, Clone)]
pub struct DocIn {
    pub path: String,
    pub name: String,
    /// Folders to create below the destination.
    pub dirs: Vec<String>,
    pub size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Open,
    Preview,
    /// For the clipboard.
    Copy,
}

#[derive(Debug, Clone)]
pub enum Event {
    List { seq: u64, items: Arc<Vec<Item>>, crumbs: Vec<(Id, String)> },
    /// Every live folder, for the move destination picker.
    Folders(Vec<Item>),
    Side { albums: Vec<Album>, stats: Stats, backups: Vec<Backup>, encrypted: bool, copies_left: u32 },
    Transfers(TransferList),
    /// The data changed; the UI should query again.
    Changed,
    Thumb { id: Id, path: Option<PathBuf> },
    /// Thumbnails that were missing may exist now.
    Thumbs,
    /// A smaller copy of a picture whose original is not here yet.
    Medium { id: Id, path: PathBuf },
    Check(crate::verify::Check),
    Ready { id: Id, purpose: Purpose, path: std::result::Result<PathBuf, String> },
    /// `wait`: seconds until Telegram allows the next request.
    Progress { id: Id, done: u64, total: u64, wait: i64 },
    StreamUrl(String),
    /// A queued download is complete.
    Saved(PathBuf),
    Sync { busy: bool, error: Option<String> },
    /// The channel is encrypted and this PC has no key. `true` if a wrong one was just entered.
    NeedKey(bool),
    KeyReady,
    Shares(Vec<ShareInfo>),
    /// A share was created: its link works already, while the files are still being posted.
    Shared(Share),
    /// This link needs a password. `true` if a wrong one was just entered.
    SharePass { link: String, wrong: bool },
    /// The share is in the list and can be entered with [`Engine::guest`].
    ShareOpened(Id),
    Toast { ok: bool, text: String },
    LoggedOut,
}

pub type ThumbFn = dyn Fn(&Path) -> Option<Vec<u8>> + Send + Sync;
/// OS-specific work supplied by the application.
pub struct Hooks {
    pub emit: Box<dyn Fn(Event) + Send + Sync>,
    /// Creates a JPEG thumbnail from a file; called on its own thread.
    pub thumb: Box<ThumbFn>,
    /// Creates a JPEG that fills a screen (long side 1600 px) from a picture.
    pub preview: Box<ThumbFn>,
    /// Wraps/unwraps a key with the operating system's facility (DPAPI on Windows).
    pub protect: fn(&[u8]) -> Option<Vec<u8>>,
    pub unprotect: fn(&[u8]) -> Option<Vec<u8>>,
    pub os: Os,
}
/// What differs between a PC and a phone.
pub struct Os {
    /// Opens a file that is about to be uploaded.
    pub open: fn(&Path) -> std::io::Result<std::fs::File>,
    /// Its size and modification time in seconds.
    pub stat: fn(&Path) -> std::io::Result<(u64, i64)>,
    /// Lists everything below a watched folder that is not a plain path, with modification times in seconds.
    /// `None`: it is a plain path, or it cannot be read now.
    pub tree: fn(&Path) -> Option<Vec<(DocIn, i64)>>,
    /// Copies made only to be uploaded; each one is deleted when its upload ends.
    pub inbox: Option<PathBuf>,
    /// Maximum size of the preview file cache.
    pub cache_limit: u64,
    /// May watched folders be scanned now?
    pub may_backup: fn() -> bool,
    /// May small copies be uploaded now? How often to look for new ones.
    pub may_pack: fn() -> bool,
    pub pack_every: Duration,
}
impl Default for Os {
    fn default() -> Self {
        Os {
            open: |p| std::fs::File::open(p),
            stat: |p| std::fs::metadata(p).map(|m| (m.len(), mtime(&m))),
            tree: |_| None,
            inbox: None,
            cache_limit: 2 << 30,
            may_backup: || true,
            may_pack: || true,
            pack_every: crate::previews::EVERY,
        }
    }
}

pub struct Inner {
    pub store: Store,
    pub(crate) remote: Arc<dyn Remote>,
    pub(crate) hooks: Hooks,
    pub(crate) dir: PathBuf,
    pub(crate) gate: Gate,
    pub(crate) key: Mutex<Option<Master>>,
    pub(crate) sync_now: Notify,
    pub(crate) work: Notify,
    pub(crate) running: Mutex<HashMap<i64, AbortHandle>>,
    pub(crate) live: Mutex<HashMap<i64, Live>>,
    pub(crate) transfers_dirty: AtomicBool,
    pub(crate) mail: Mail,
    /// Sync and rebuild must not overlap.
    pub(crate) sync_lock: tokio::sync::Mutex<()>,
    /// Downloads to the cache, with everyone who waits for them.
    fetching: Mutex<HashMap<Id, Fetching>>,
    turns: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    thumbs: Semaphore,
    pub(crate) stream: tokio::sync::OnceCell<(u16, String)>,
    pub(crate) sizes: Mutex<()>,
    /// Somebody else's share: read-only, without a journal.
    pub(crate) guest: bool,
    pub(crate) share_work: Notify,
    pub(crate) shares_dirty: AtomicBool,
    /// Bytes of unfinished files that are already in a share's channel.
    pub(crate) share_live: Mutex<HashMap<Id, u64>>,
}

struct Fetching {
    purposes: Vec<Purpose>,
    full: bool,
    stop: Arc<Notify>,
}

#[derive(Default)]
pub struct Live {
    pub done: u64,
    last: u64,
    speed: f64,
}

/// Telegram limits each kind of request separately, so a wait for one must not stop the others.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Uploading file contents.
    Data,
    /// Turning finished uploads into documents.
    Stage,
    /// New messages.
    Send,
    /// Reading the message list and deleting.
    Other,
    /// Queued downloads.
    Down,
    /// What the user is looking at right now. It never queues behind other transfers.
    View,
}
const KINDS: usize = 6;

/// Concurrent requests of one kind: fewer after a flood wait, slowly more while everything is fine.
struct Lane {
    sem: Semaphore,
    limit: AtomicU64,
    ok: AtomicU64,
}
impl Lane {
    const MAX: u64 = 12;
    const START: u64 = 8;
    fn new() -> Self {
        Lane { sem: Semaphore::new(Self::START as usize), limit: Self::START.into(), ok: 0.into() }
    }
}

/// Gate for every request: limits concurrent transfers, remembers flood waits, retries after network drops.
pub struct Gate {
    /// Uploads, downloads, viewer.
    lanes: [Lane; 3],
    until: [AtomicI64; KINDS],
    /// Milliseconds between posted files. Zero until Telegram has asked for a long wait.
    pace: AtomicU64,
    /// Files posted since the pace last changed, and the time (ms) from which the next one may go.
    sent: AtomicU64,
    next: AtomicU64,
}
impl Gate {
    fn new(until: [i64; KINDS]) -> Self {
        let lanes = [Lane::new(), Lane::new(), Lane::new()];
        Gate { lanes, until: until.map(Into::into), pace: 0.into(), sent: 0.into(), next: 0.into() }
    }
    fn lane(&self, k: Kind) -> Option<&Lane> {
        match k {
            Kind::Data => Some(&self.lanes[0]),
            Kind::Down => Some(&self.lanes[1]),
            Kind::View => Some(&self.lanes[2]),
            _ => None,
        }
    }
    /// Seconds left before requests of this kind are allowed again.
    pub(crate) fn wait(&self, k: Kind) -> i64 {
        (self.until[k as usize].load(Ordering::Relaxed) - now()).max(0)
    }
}

pub(crate) const NET_TRIES: u32 = 8;
pub(crate) fn net_delay(tries: u32) -> Duration {
    Duration::from_millis((250u64 << tries).min(20_000))
}

impl Inner {
    pub(crate) fn emit(&self, e: Event) {
        (self.hooks.emit)(e)
    }
    pub(crate) fn toast(&self, ok: bool, text: impl Into<String>) {
        self.emit(Event::Toast { ok, text: text.into() })
    }

    pub(crate) async fn ready(&self, k: Kind) {
        loop {
            match self.gate.wait(k) {
                0 => return,
                s => tokio::time::sleep(Duration::from_secs(s.min(5) as u64)).await,
            }
        }
    }

    /// One attempt. A flood wait is recorded and returned.
    pub(crate) async fn once<T>(&self, k: Kind, f: impl Future<Output = RResult<T>>) -> RResult<T> {
        let g = &self.gate;
        // Only transfers count toward the limit, so a few large files cannot hold up messages.
        let lane = g.lane(k);
        let permit = match lane {
            Some(l) => Some(l.sem.acquire().await.expect("the semaphore is never closed")),
            None => None,
        };
        let r = f.await;
        if let Err(RemoteErr::Flood(s)) = &r {
            // Halve the number of concurrent transfers, keeping at least two.
            if let (Some(p), Some(l)) = (permit, lane) {
                let lim = l.limit.load(Ordering::Relaxed);
                if lim > 2 {
                    p.forget();
                    let cut = l.sem.forget_permits((lim / 2).saturating_sub(1) as usize) as u64;
                    l.limit.fetch_sub(cut + 1, Ordering::Relaxed);
                }
            }
            let until = now() + *s as i64 + 1;
            // Telegram counts all downloads together.
            let same: &[Kind] = if matches!(k, Kind::Down | Kind::View) { &[Kind::Down, Kind::View] } else { &[k] };
            for k in same {
                g.until[*k as usize].fetch_max(until, Ordering::Relaxed);
            }
            if k == Kind::Send && *s >= 60 {
                let p = g.pace.load(Ordering::Relaxed);
                g.pace.store((p * 2).clamp(1500, 6000), Ordering::Relaxed);
                g.sent.store(0, Ordering::Relaxed);
            }
            // Restarting the app must not ask again before the time is up.
            let all: Vec<i64> = g.until.iter().map(|u| u.load(Ordering::Relaxed)).collect();
            let _ = self.store.set_meta("flood", &serde_json::to_string(&all).unwrap_or_default());
            self.transfers_dirty.store(true, Ordering::Relaxed);
        } else if r.is_ok()
            && let Some(l) = lane
        {
            // Back to normal soon, then carefully beyond it.
            let lim = l.limit.load(Ordering::Relaxed);
            let step = if lim < Lane::START { 25 } else { 200 };
            if l.ok.fetch_add(1, Ordering::Relaxed) % step == step - 1 && lim < Lane::MAX {
                l.limit.fetch_add(1, Ordering::Relaxed);
                l.sem.add_permits(1);
            }
        }
        r
    }

    /// Posting slows down after a long wait, because posting at full speed only leads to the next one.
    pub(crate) async fn pace(&self) {
        let left = self.gate.next.load(Ordering::Relaxed).saturating_sub(now_ms());
        tokio::time::sleep(Duration::from_millis(left.min(60_000))).await;
    }
    pub(crate) fn sent(&self, files: u64) {
        let g = &self.gate;
        let p = g.pace.load(Ordering::Relaxed);
        g.next.store(now_ms() + p * files, Ordering::Relaxed);
        if p > 0 && g.sent.fetch_add(files, Ordering::Relaxed) + files >= 200 {
            g.sent.store(0, Ordering::Relaxed);
            g.pace.store(if p <= 1000 { 0 } else { p * 2 / 3 }, Ordering::Relaxed);
        }
    }

    /// Only one task at a time for the same `what`.
    pub(crate) async fn turn(&self, what: String) -> tokio::sync::OwnedMutexGuard<()> {
        let m = {
            let mut t = self.turns.lock();
            if t.len() > 200 {
                t.retain(|_, m| Arc::strong_count(m) > 1);
            }
            t.entry(what).or_default().clone()
        };
        m.lock_owned().await
    }

    pub(crate) async fn call<T, F, Fut>(&self, k: Kind, mut f: F) -> RResult<T>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = RResult<T>>,
    {
        let mut tries = 0u32;
        loop {
            self.ready(k).await;
            match self.once(k, f()).await {
                Err(RemoteErr::Flood(_)) => {}
                Err(RemoteErr::Net(_)) if tries < NET_TRIES => {
                    tries += 1;
                    tokio::time::sleep(net_delay(tries)).await;
                }
                r => return r,
            }
        }
    }

    pub(crate) fn cipher(&self, id: &str, enc: bool) -> Result<Option<crypto::FileCipher>> {
        if !enc {
            return Ok(None);
        }
        Ok(Some(crypto::FileCipher::from_key(&self.file_key(id)?)))
    }
    pub(crate) fn file_key(&self, id: &str) -> Result<Master> {
        if let Some(k) = self.store.file_key(id)?.as_deref().and_then(crate::share::key_of) {
            return Ok(k);
        }
        match &*self.key.lock() {
            Some(k) if !self.guest => Ok(crypto::file_key(k, id)),
            _ => bail!("{}", crate::sync::need_key()),
        }
    }

    pub(crate) fn save_key(&self, k: Master) -> Result<()> {
        if let Some(b) = (self.hooks.protect)(&k) {
            std::fs::write(self.dir.join("vault.key"), b)?;
        }
        *self.key.lock() = Some(k);
        Ok(())
    }
    pub(crate) fn load_key(&self) {
        let k = std::fs::read(self.dir.join("vault.key")).ok().and_then(|b| (self.hooks.unprotect)(&b));
        if let Some(k) = k.and_then(|k| Master::try_from(k).ok()) {
            *self.key.lock() = Some(k);
        }
    }

    pub(crate) fn side(&self) -> Result<()> {
        self.emit(Event::Side {
            albums: self.store.albums()?,
            stats: self.store.stats()?,
            backups: self.store.backups()?,
            encrypted: self.store.key_info()?.is_some(),
            copies_left: self.store.preview_left()?,
        });
        Ok(())
    }
    pub(crate) fn changed(&self) {
        self.shares_dirty.store(true, Ordering::Relaxed);
        let _ = self.side();
        self.emit(Event::Changed);
    }
    pub(crate) fn commit(&self, ops: Vec<Op>) -> Result<()> {
        if self.guest {
            bail!("{}", t("Mục được chia sẻ chỉ xem và tải được", "Shared items can only be viewed and downloaded"));
        }
        self.store.commit(ops)?;
        self.changed();
        self.sync_now.notify_one();
        Ok(())
    }

    pub(crate) fn thumb_path(&self, id: &str) -> PathBuf {
        self.dir.join("thumbs").join(format!("{id}.jpg"))
    }
    pub(crate) fn put_thumb(&self, id: &str, jpg: &[u8]) {
        if safe_id(id) {
            let _ = std::fs::write(self.thumb_path(id), jpg);
        }
    }

    pub(crate) async fn thumb(self: &Arc<Self>, id: &str) -> Result<Option<PathBuf>> {
        let p = self.thumb_path(id);
        if !safe_id(id) {
            return Ok(None);
        }
        if p.exists() {
            return Ok(Some(p));
        }
        let _s = self.thumbs.acquire().await?;
        if p.exists() || self.pack_thumb(id).await.unwrap_or(false) {
            return Ok(Some(p));
        }
        let Some(f) = self.store.file(id)?.filter(|f| f.complete) else { return Ok(None) };
        let mut jpg = None;
        if let Some(src) = self.local(&f.item, true) {
            let me = self.clone();
            jpg = tokio::task::spawn_blocking(move || (me.hooks.thumb)(&src)).await?;
        }
        if jpg.is_none() && !f.item.enc {
            jpg = self.call(Kind::Down, || self.remote.thumb(f.vols[0].msg)).await.unwrap_or(None);
        }
        // No thumbnail on the channel: make one from the original if it is small enough.
        if jpg.is_none() && f.item.cat == Cat::Image && f.item.size < crate::previews::THUMB_FROM {
            let path = self.cached(&f.item, Kind::Down, |_| {}).await?;
            let me = self.clone();
            jpg = tokio::task::spawn_blocking(move || (me.hooks.thumb)(&path)).await?;
        }
        let Some(jpg) = jpg else { return Ok(None) };
        tokio::fs::write(&p, jpg).await?;
        Ok(Some(p))
    }

    /// The original file in the cache, downloaded if missing.
    pub(crate) async fn cached(self: &Arc<Self>, it: &Item, k: Kind, progress: impl Fn(u64)) -> Result<PathBuf> {
        if !safe_id(&it.id) {
            bail!("id")
        }
        let dir = self.dir.join("cache").join(&it.id);
        // The extension decides which application opens the file, so keep the original name.
        let path = dir.join(safe_name(&it.name));
        let _turn = self.turn(format!("file {}", it.id)).await;
        if tokio::fs::metadata(&path).await.is_ok_and(|m| m.len() == it.size) {
            return Ok(path);
        }
        tokio::fs::create_dir_all(&dir).await?;
        self.fetch_to(&it.id, k, &path, progress).await?;
        // The original is here anyway, so this device can provide small copies if nobody has yet.
        if matches!(it.cat, Cat::Image | Cat::Video | Cat::Doc) {
            self.store.want_preview(&it.id)?;
        }
        let me = self.clone();
        let keep = it.id.clone();
        tokio::task::spawn_blocking(move || me.trim_cache(&keep));
        Ok(path)
    }

    /// The file for the viewer or another program. `None`: a smaller copy was enough.
    async fn fetch(self: &Arc<Self>, id: &str) -> Result<Option<PathBuf>> {
        let it = self.store.item(id)?.ok_or(RemoteErr::NotFound)?;
        let ask = |f: fn(&Fetching) -> bool| self.fetching.lock().get(id).is_some_and(f);
        // Other programs get a copy, so that they cannot change the user's own file.
        if ask(|f| !f.purposes.contains(&Purpose::Open)) {
            let (me, i) = (self.clone(), it.clone());
            if let Some(p) = tokio::task::spawn_blocking(move || me.local(&i, false)).await? {
                return Ok(Some(p));
            }
        }
        if it.cat == Cat::Image
            && ask(|f| f.purposes.contains(&Purpose::Preview))
            && let Ok(Some(path)) = self.medium(id).await
        {
            self.emit(Event::Medium { id: id.into(), path });
            // Decided under the lock, so a request for the original cannot get lost in between.
            let mut f = self.fetching.lock();
            if f.get(id).is_some_and(|f| !f.full && f.purposes == [Purpose::Preview]) {
                f.remove(id);
                return Ok(None);
            }
        }
        let done = AtomicU64::new(0);
        let tell = |wait| self.emit(Event::Progress { id: id.into(), done: done.load(Ordering::Relaxed), total: it.size, wait });
        let get = self.cached(&it, Kind::View, |n| {
            done.store(n, Ordering::Relaxed);
            tell(0);
        });
        tokio::pin!(get);
        loop {
            tokio::select! {
                r = &mut get => return r.map(Some),
                _ = tokio::time::sleep(Duration::from_secs(1)) => {
                    let wait = self.gate.wait(Kind::View);
                    if wait > 0 {
                        tell(wait);
                    }
                }
            }
        }
    }

    async fn fetch_for(self: &Arc<Self>, id: Id, purpose: Purpose, full: bool) {
        let stop = Arc::new(Notify::new());
        {
            let mut f = self.fetching.lock();
            if let Some(f) = f.get_mut(&id) {
                if !f.purposes.contains(&purpose) {
                    f.purposes.push(purpose);
                }
                f.full |= full;
                return;
            }
            f.insert(id.clone(), Fetching { purposes: vec![purpose], full, stop: stop.clone() });
        }
        let r = tokio::select! {
            biased;
            _ = stop.notified() => return,
            r = self.fetch(&id) => r,
        };
        let path = match r {
            Ok(None) => return,
            Ok(Some(p)) => Ok(p),
            Err(e) => Err(e.to_string()),
        };
        let mine = {
            let mut f = self.fetching.lock();
            // The entry may already belong to a newer request.
            if f.get(&id).is_some_and(|f| Arc::ptr_eq(&f.stop, &stop)) { f.remove(&id) } else { None }
        };
        for purpose in mine.map(|f| f.purposes).unwrap_or_default() {
            self.emit(Event::Ready { id: id.clone(), purpose, path: path.clone() });
        }
    }

    fn unview(&self, id: &str) {
        let mut f = self.fetching.lock();
        if let Some(x) = f.get_mut(id) {
            x.purposes.retain(|p| *p != Purpose::Preview);
            if x.purposes.is_empty()
                && let Some(x) = f.remove(id)
            {
                x.stop.notify_one();
            }
        }
    }

    /// Deletes the oldest cached files until the cache is under its limit.
    fn trim_cache(&self, keep: &str) {
        let _one = self.sizes.lock();
        let Ok(rd) = std::fs::read_dir(self.dir.join("cache")) else { return };
        let mut v: Vec<(std::time::SystemTime, u64, PathBuf)> = rd
            .flatten()
            .filter(|d| d.file_name().to_string_lossy() != keep)
            .filter_map(|d| {
                let size = std::fs::read_dir(d.path()).ok()?.flatten().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum();
                Some((d.metadata().ok()?.modified().ok()?, size, d.path()))
            })
            .collect();
        v.sort();
        let mut total: u64 = v.iter().map(|x| x.1).sum();
        for (_, size, p) in v {
            if total <= self.hooks.os.cache_limit {
                break;
            }
            if std::fs::remove_dir_all(p).is_ok() {
                total -= size;
            }
        }
    }

    fn set_key(&self, pass: &str) -> Result<()> {
        if let Some(info) = self.store.key_info()? {
            match crypto::unlock(pass, &info)? {
                Some(k) => {
                    self.save_key(k)?;
                    self.emit(Event::KeyReady);
                    self.toast(true, t("Đã mở khoá kho", "Vault unlocked"));
                }
                None => self.emit(Event::NeedKey(true)),
            }
        } else {
            let (k, info) = crypto::create(pass)?;
            self.save_key(k)?;
            self.store.commit(vec![Op::Key(info)])?;
            self.emit(Event::KeyReady);
            self.toast(true, t("Đã bật mã hoá cho dữ liệu mới", "Encryption is on for new data"));
        }
        self.changed();
        self.sync_now.notify_one();
        Ok(())
    }

    // ---- queueing ----

    fn enqueue_upload(&self, paths: Vec<PathBuf>, parent: Id) -> Result<()> {
        let mut ops = vec![];
        let mut n = 0;
        let mut files = vec![];
        for p in paths {
            self.walk(&p, &parent, &mut ops, &mut files, &mut HashMap::new());
        }
        if !ops.is_empty() {
            self.commit(ops)?;
        }
        for (p, par, size) in files {
            let name = disk_name(p.file_name().unwrap_or_default());
            n += self.store.add_transfer(true, "", &p.to_string_lossy(), &par, &name, size, false)? as u32;
        }
        if n == 0 {
            self.toast(false, t("Không có file mới để tải lên", "Nothing new to upload"));
        }
        self.kick();
        Ok(())
    }

    pub(crate) fn enqueue_docs(&self, docs: Vec<DocIn>, parent: Id) -> Result<()> {
        let (mut ops, mut files, mut made) = (vec![], vec![], HashMap::new());
        for d in docs {
            let par = d.dirs.iter().fold(parent.clone(), |p, n| self.ensure_dir(&p, n, &mut ops, &mut made));
            files.push((d, par));
        }
        if !ops.is_empty() {
            self.commit(ops)?;
        }
        for (d, par) in files {
            self.store.add_transfer(true, "", &d.path, &par, &d.name, d.size, false)?;
        }
        self.kick();
        Ok(())
    }

    /// Deletes a copy that was only made to be uploaded.
    pub(crate) fn drop_copy(&self, path: &str) {
        let p = Path::new(path);
        if let Some(d) = &self.hooks.os.inbox
            && p.starts_with(d)
            && !p.components().any(|c| c == std::path::Component::ParentDir)
        {
            let _ = std::fs::remove_file(p);
            if let Some(d) = p.parent() {
                let _ = std::fs::remove_dir(d); // only when empty
            }
        }
    }

    fn walk(&self, p: &Path, parent: &str, ops: &mut Vec<Op>, files: &mut Vec<(PathBuf, Id, u64)>, made: &mut HashMap<(Id, String), Id>) {
        let Ok(m) = std::fs::symlink_metadata(p) else { return };
        if m.is_symlink() {
            return; // junctions/symlinks can create loops
        }
        // Thumbnail caches, and photos that are still being written or already in the trash.
        if cfg!(target_os = "android") && p.file_name().is_some_and(|n| n.as_encoded_bytes().starts_with(b".")) {
            return;
        }
        if p.file_name().is_some_and(litter) {
            return;
        }
        if m.is_file() {
            files.push((p.to_path_buf(), parent.into(), m.len()));
        } else if m.is_dir() {
            let name = p.file_name().map_or_else(|| "Drive".into(), disk_name);
            let id = self.ensure_dir(parent, &name, ops, made);
            for d in std::fs::read_dir(p).into_iter().flatten().flatten() {
                self.walk(&d.path(), &id, ops, files, made);
            }
        }
    }
    pub(crate) fn ensure_dir(&self, parent: &str, name: &str, ops: &mut Vec<Op>, made: &mut HashMap<(Id, String), Id>) -> Id {
        let k = (parent.to_string(), name.to_string());
        if let Some(id) = made.get(&k) {
            return id.clone();
        }
        let id = self.store.find_child(parent, name, true).ok().flatten().unwrap_or_else(|| {
            let id = new_id();
            ops.push(Op::Mkdir { id: id.clone(), name: name.into(), parent: parent.into(), ts: now() });
            id
        });
        made.insert(k, id.clone());
        id
    }

    fn enqueue_download(&self, ids: Vec<Id>, dir: PathBuf) -> Result<()> {
        let mut stack: Vec<(Item, PathBuf)> = vec![];
        for id in ids {
            if let Some(i) = self.store.item(&id)? {
                stack.push((i, dir.clone()));
            }
        }
        let mut taken = HashSet::new();
        while let Some((it, dir)) = stack.pop() {
            let mut p = free_path(&dir.join(safe_name(&it.name)), &taken);
            if it.is_folder() {
                if dir.join(safe_name(&it.name)).is_dir() {
                    p = dir.join(safe_name(&it.name));
                }
                std::fs::create_dir_all(&p)?;
                for c in self.store.children(&it.id)? {
                    stack.push((c, p.clone()));
                }
            } else {
                taken.insert(p.to_string_lossy().to_lowercase());
                self.store.add_transfer(false, &it.id, &p.to_string_lossy(), "", &it.name, it.size, false)?;
            }
        }
        self.kick();
        Ok(())
    }

    pub(crate) fn kick(&self) {
        self.transfers_dirty.store(true, Ordering::Relaxed);
        self.work.notify_one();
    }

    fn backup_add(&self, p: &Path, name: &str) -> Result<()> {
        let mut ops = vec![];
        let top = self.ensure_dir("", t("Sao lưu", "Backups"), &mut ops, &mut HashMap::new());
        let id = self.ensure_dir(&top, name, &mut ops, &mut HashMap::new());
        if !ops.is_empty() {
            self.commit(ops)?;
        }
        self.store.add_backup(&p.to_string_lossy(), &id)?;
        self.scan_backups()
    }

    fn scan_backups(&self) -> Result<()> {
        if !(self.hooks.os.may_backup)() {
            return self.side();
        }
        for b in self.store.backups()? {
            let root = PathBuf::from(&b.path);
            if !self.store.folder_ok(&b.folder)? {
                continue;
            }
            if let Some(docs) = (self.hooks.os.tree)(&root) {
                self.scan_docs(&b, docs)?;
                continue;
            }
            if !root.is_dir() {
                continue;
            }
            let (mut ops, mut files, mut made) = (vec![], vec![], HashMap::new());
            for d in std::fs::read_dir(&root).into_iter().flatten().flatten() {
                self.walk(&d.path(), &b.folder, &mut ops, &mut files, &mut made);
            }
            if !ops.is_empty() {
                self.commit(ops)?;
            }
            let mut n = 0;
            for (p, par, size) in files {
                let path = p.to_string_lossy();
                let mt = std::fs::metadata(&p).map(|m| mtime(&m)).unwrap_or(0);
                // A file written less than 10 seconds ago may still be in use by its writer.
                if now() - mt >= 10 && self.store.backup_changed(b.id, &path, size, mt)? {
                    let name = disk_name(p.file_name().unwrap_or_default());
                    n += self.store.add_transfer(true, "", &path, &par, &name, size, true)? as u32;
                }
            }
            self.store.backup_scanned(b.id)?;
            if n > 0 {
                self.kick();
            }
        }
        self.side()
    }

    /// One watched folder whose files are documents instead of paths.
    fn scan_docs(&self, b: &Backup, docs: Vec<(DocIn, i64)>) -> Result<()> {
        let mut new = vec![];
        for (mut d, mt) in docs {
            if now() - mt < 10 || !self.store.backup_changed(b.id, &d.path, d.size, mt)? {
                continue;
            }
            // Uploads record what the file itself reports, which may differ from what the folder lists.
            let Ok((size, mt)) = (self.hooks.os.stat)(Path::new(&d.path)) else { continue };
            if size > 0 && self.store.backup_changed(b.id, &d.path, size, mt)? {
                d.size = size;
                new.push(d);
            }
        }
        let (mut ops, mut made) = (vec![], HashMap::new());
        let new: Vec<_> = new
            .into_iter()
            .map(|d| (d.dirs.iter().fold(b.folder.clone(), |p, n| self.ensure_dir(&p, n, &mut ops, &mut made)), d))
            .collect();
        if !ops.is_empty() {
            self.commit(ops)?;
        }
        let mut n = 0;
        for (par, d) in new {
            n += self.store.add_transfer(true, "", &d.path, &par, &d.name, d.size, true)? as u32;
        }
        self.store.backup_scanned(b.id)?;
        if n > 0 {
            self.kick();
        }
        Ok(())
    }

    fn stop_task(&self, id: Option<i64>) {
        let r = self.running.lock();
        for (k, h) in r.iter() {
            if id.is_none_or(|i| i == *k) {
                h.abort();
            }
        }
    }

    fn exec(self: &Arc<Self>, cmd: Cmd) -> Result<()> {
        use TState::*;
        let writes = matches!(cmd, Cmd::EmptyTrash | Cmd::Upload { .. } | Cmd::UploadDocs { .. } | Cmd::BackupAdd(_) | Cmd::BackupAs { .. } | Cmd::BackupNow | Cmd::Complete(_));
        if self.guest && writes {
            return self.commit(vec![]);
        }
        match cmd {
            Cmd::List { seq, view, sort, desc } => {
                let items = Arc::new(self.store.list(&view, sort, desc)?);
                let crumbs = if let View::Folder(id) = &view { self.store.crumbs(id)? } else { vec![] };
                self.emit(Event::List { seq, items, crumbs });
            }
            Cmd::Folders => self.emit(Event::Folders(self.store.folders()?)),
            Cmd::Do(ops) => self.commit(ops)?,
            Cmd::EmptyTrash => {
                let ids: Vec<Id> = self.store.list(&View::Trash, SortBy::Name, false)?.into_iter().map(|i| i.id).collect();
                if !ids.is_empty() {
                    self.commit(vec![Op::Purge { ids }])?;
                }
            }
            Cmd::Upload { paths, parent } => self.enqueue_upload(paths, parent)?,
            Cmd::UploadDocs { docs, parent } => self.enqueue_docs(docs, parent)?,
            Cmd::Download { ids, dir } => self.enqueue_download(ids, dir)?,
            Cmd::Pause(id) => {
                self.store.set_tstate(id, &[Queued, Running], Paused, "")?;
                self.stop_task(id);
                self.kick();
            }
            Cmd::Resume(id) => {
                self.store.set_tstate(id, &[Paused, Failed], Queued, "")?;
                self.kick();
            }
            Cmd::Cancel(id) => {
                self.stop_task(Some(id));
                match self.store.drop_transfer(id)? {
                    Some((false, path)) => drop(std::fs::remove_file(crate::transfer::part_path(Path::new(&path)))),
                    Some((true, path)) => self.drop_copy(&path),
                    None => {}
                }
                self.sync_now.notify_one();
                self.kick();
            }
            Cmd::ClearDone => {
                self.store.clear_done()?;
                self.kick();
            }
            Cmd::BackupAdd(p) => {
                let name = p.file_name().map_or_else(|| "Drive".into(), disk_name);
                self.backup_add(&p, &name)?;
            }
            Cmd::BackupAs { path, name } => self.backup_add(&path, &name)?,
            Cmd::BackupDel(id) => {
                self.store.del_backup(id)?;
                self.side()?;
            }
            Cmd::BackupNow => self.scan_backups()?,
            Cmd::Sync => self.sync_now.notify_one(),
            Cmd::Refresh => {
                self.changed();
                self.transfers_dirty.store(true, Ordering::Relaxed);
            }
            Cmd::Complete(c) => self.complete(&c)?,
            Cmd::Unview(id) => self.unview(&id),
            Cmd::ShareRetry(id) => {
                self.store.share_failed(&id, "")?;
                self.shares_dirty.store(true, Ordering::Relaxed);
                self.share_work.notify_one();
            }
            Cmd::Share { .. } | Cmd::ShareStop(_) | Cmd::ShareOpen { .. } | Cmd::SetKey(_) | Cmd::Fetch { .. } | Cmd::View { .. } | Cmd::Warm(_) | Cmd::Check { .. } | Cmd::Thumb(_) | Cmd::Stream(_) | Cmd::Rebuild | Cmd::Logout => unreachable!(),
        }
        Ok(())
    }

    async fn exec_async(self: Arc<Self>, cmd: Cmd) -> Result<()> {
        match cmd {
            Cmd::Thumb(id) => {
                let path = self.thumb(&id).await.unwrap_or(None);
                self.emit(Event::Thumb { id, path });
            }
            Cmd::Fetch { id, purpose } => self.fetch_for(id, purpose, true).await,
            Cmd::View { id, full } => self.fetch_for(id, Purpose::Preview, full).await,
            Cmd::Warm(id) => {
                let it = self.store.item(&id)?.filter(|i| i.cat == Cat::Image);
                let me = self.clone();
                // Nothing to load if the original is here. A failure only means that the picture appears later.
                if let Some(it) = it
                    && tokio::task::spawn_blocking(move || me.local(&it, false)).await?.is_none()
                {
                    let _ = self.medium(&id).await;
                }
            }
            Cmd::Check { folder, path } => self.check(folder, path).await,
            Cmd::Stream(id) => {
                let url = crate::stream::url(&self, &id).await?;
                self.emit(Event::StreamUrl(url));
            }
            Cmd::Rebuild if self.guest => self.sync_now.notify_one(),
            Cmd::Share { .. } | Cmd::ShareStop(_) | Cmd::ShareOpen { .. } | Cmd::SetKey(_) if self.guest => self.commit(vec![])?,
            Cmd::Share { ids, name, opts } => self.share_new(ids, name, opts).await?,
            Cmd::ShareStop(id) => self.share_stop(&id).await?,
            Cmd::ShareOpen { link, pass } => self.share_open(link, pass).await?,
            Cmd::Rebuild => {
                self.rebuild().await?;
                self.toast(true, t("Đã dựng lại từ Telegram", "Rebuilt from Telegram"));
            }
            Cmd::SetKey(pass) => {
                if self.store.key_info()?.is_none() {
                    // Make sure no other device has enabled a key and no older operations are waiting to be sent.
                    self.sync_once().await;
                    if self.store.outbox_len()? > 0 || self.store.cursor()? == 0 && self.store.stats()?.files > 0 {
                        bail!("{}", t("Cần có mạng để bật mã hoá", "You need to be online to enable encryption"));
                    }
                }
                let me = self.clone();
                tokio::task::spawn_blocking(move || me.set_key(&pass)).await??;
            }
            Cmd::Logout => {
                self.stop_task(None);
                self.remote.logout().await;
                self.emit(Event::LoggedOut);
            }
            c => {
                let me = self.clone();
                tokio::task::spawn_blocking(move || me.exec(c)).await??;
            }
        }
        Ok(())
    }

    async fn ticker(&self) {
        let mut last = Instant::now();
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            self.tick(last.elapsed().as_secs_f64());
            last = Instant::now();
        }
    }
    fn tick(&self, secs: f64) {
        let mut any = false;
        for l in self.live.lock().values_mut() {
            let v = l.done.saturating_sub(l.last) as f64 / secs;
            l.last = l.done;
            l.speed = if l.speed == 0.0 { v } else { l.speed * 0.7 + v * 0.3 };
            any = true;
        }
        if self.shares_dirty.swap(false, Ordering::Relaxed) || !self.share_live.lock().is_empty() {
            self.tell_shares();
        }
        if (self.transfers_dirty.swap(false, Ordering::Relaxed) || any)
            && let Ok(mut l) = self.store.transfers()
        {
            let live = self.live.lock();
            for r in &mut l.rows {
                if let Some(x) = live.get(&r.id) {
                    r.done = x.done.min(r.size);
                    r.speed = x.speed as u64;
                }
            }
            l.flood_secs = [Kind::Data, Kind::Stage, Kind::Send, Kind::Down].map(|k| self.gate.wait(k)).into_iter().max().unwrap_or(0);
            drop(live);
            self.emit(Event::Transfers(l));
        }
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// IDs come from the channel and are used as file names, so only safe characters are accepted.
pub(crate) fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub(crate) fn mtime(m: &std::fs::Metadata) -> i64 {
    m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
}

pub(crate) fn free_path(p: &Path, taken: &HashSet<String>) -> PathBuf {
    let busy = |p: &Path| p.exists() || taken.contains(&p.to_string_lossy().to_lowercase());
    if !busy(p) {
        return p.to_path_buf();
    }
    let stem = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let e = p.extension().map_or(String::new(), |e| format!(".{}", e.to_string_lossy()));
    (2..).map(|i| p.with_file_name(format!("{stem} ({i}){e}"))).find(|p| !busy(p)).unwrap()
}

/// Handle the UI uses to send commands. Dropping it stops all background tasks.
pub struct Engine {
    pub inner: Arc<Inner>,
    pub(crate) rt: Handle,
    tasks: Vec<AbortHandle>,
}

impl Engine {
    pub fn start(rt: &Handle, dir: &Path, remote: Arc<dyn Remote>, hooks: Hooks) -> Result<Engine> {
        Self::launch(rt, dir, remote, hooks, None)
    }

    /// Enters a share that this account has opened: a read-only library with its own downloads and cache.
    /// `self` is the account's engine; the new one stops when it is dropped.
    pub fn guest(&self, id: &str, hooks: Hooks) -> Result<Engine> {
        let s = self.inner.store.share(id)?.filter(|s| s.kind == ShareKind::Guest && safe_id(id));
        let (s, key) = s.and_then(|s| crate::share::key_of(&s.key).map(|k| (s, k))).ok_or(RemoteErr::NotFound)?;
        let dir = self.inner.share_dir(id);
        Self::launch(&self.rt, &dir, self.inner.remote.channel(s.chan), hooks, Some(key))
    }

    fn launch(rt: &Handle, dir: &Path, remote: Arc<dyn Remote>, hooks: Hooks, guest: Option<Master>) -> Result<Engine> {
        for d in ["thumbs", "previews", "cache"] {
            std::fs::create_dir_all(dir.join(d))?;
        }
        let store = Store::open(&dir.join("nexdrive.db"))?;
        let mut flood = [0; KINDS];
        // Up to 0.4.2 only the wait for posting was kept.
        flood[Kind::Send as usize] = store.meta("flood_until")?.and_then(|v| v.parse().ok()).unwrap_or(0);
        if let Some(v) = store.meta("flood")?.and_then(|v| serde_json::from_str::<Vec<i64>>(&v).ok()) {
            flood.iter_mut().zip(v).for_each(|(a, b)| *a = b);
        }
        let inner = Arc::new(Inner {
            store,
            remote,
            hooks,
            dir: dir.into(),
            gate: Gate::new(flood),
            key: Mutex::new(None),
            sync_now: Notify::new(),
            work: Notify::new(),
            running: Default::default(),
            live: Default::default(),
            transfers_dirty: true.into(),
            mail: Default::default(),
            sync_lock: Default::default(),
            fetching: Default::default(),
            turns: Default::default(),
            thumbs: Semaphore::new(4),
            stream: Default::default(),
            sizes: Default::default(),
            guest: guest.is_some(),
            share_work: Notify::new(),
            shares_dirty: true.into(),
            share_live: Default::default(),
        });
        match guest {
            Some(k) => *inner.key.lock() = Some(k),
            None => inner.load_key(),
        }
        inner.changed();
        let mut tasks = vec![];
        if guest.is_some() {
            let i = inner.clone();
            tasks.push(rt.spawn(async move { i.guest_sync().await }).abort_handle());
            let i = inner.clone();
            tasks.push(rt.spawn(async move { i.schedule().await }).abort_handle());
            let i = inner.clone();
            tasks.push(rt.spawn(async move { i.ticker().await }).abort_handle());
            return Ok(Engine { inner, rt: rt.clone(), tasks });
        }
        let i = inner.clone();
        tasks.push(rt.spawn(async move { i.sharer().await }).abort_handle());
        let i = inner.clone();
        tasks.push(rt.spawn(async move {
            loop {
                i.sync_once().await;
                let _ = tokio::time::timeout(POLL, i.sync_now.notified()).await;
            }
        }).abort_handle());
        let i = inner.clone();
        tasks.push(rt.spawn(async move { i.schedule().await }).abort_handle());
        let i = inner.clone();
        tasks.push(rt.spawn(async move { i.mailer().await }).abort_handle());
        let i = inner.clone();
        tasks.push(rt.spawn(async move { i.packer().await }).abort_handle());
        let i = inner.clone();
        tasks.push(rt.spawn(async move { i.ticker().await }).abort_handle());
        let i = inner.clone();
        tasks.push(rt.spawn(async move {
            loop {
                tokio::time::sleep(BACKUP_EVERY).await;
                let j = i.clone();
                let _ = tokio::task::spawn_blocking(move || j.scan_backups()).await;
            }
        }).abort_handle());
        Ok(Engine { inner, rt: rt.clone(), tasks })
    }

    pub fn send(&self, cmd: Cmd) {
        let i = self.inner.clone();
        self.rt.spawn(async move {
            if let Err(e) = i.clone().exec_async(cmd).await {
                i.toast(false, e.to_string());
            }
        });
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
        self.inner.stop_task(None);
    }
}
