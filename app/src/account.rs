//! Configuration, sign-in and engine startup. Runs on tokio and reports to the UI through the [`Post`] queue.
use crate::doc::{self, Doc};
use crate::gfx::Pixels;
use crate::media;
use anyhow::Result;
use nex_core::local::LocalRemote;
use nex_core::{Engine, Event, Hooks, Id, Purpose, Remote};
use nex_telegram::{LoginIn, LoginOut, Protect, Tg, Vault, run_login};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::mpsc::UnboundedReceiver;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_WAKE: u32 = WM_APP + 1;

pub enum Msg {
    Core(Event),
    Thumb(Id, Option<Pixels>),
    Preview(Id, Result<Doc, String>),
    /// A smaller copy of the picture on screen, until the original is here.
    Medium(Id, Option<Pixels>),
    /// A page of the PDF on screen: number and width in pixels.
    Page(Id, usize, u32, Option<Pixels>),
    Connecting,
    Login(LoginOut),
    Ready(Arc<Engine>, Saved),
    /// The account that just signed in is already in the app.
    Same(i64),
    Failed(String),
    Update(crate::update::State),
}

/// Who a message comes from: an account ID, a negative sign-in ticket, or [`DEMO`].
pub type Who = i64;
pub const DEMO: Who = 0;

type Queue = (Mutex<Vec<(Who, Msg)>>, isize);
#[derive(Clone)]
pub struct Post(Arc<Queue>, Who);
impl Post {
    pub fn new(h: HWND) -> Self {
        Post(Arc::new((Mutex::new(vec![]), h.0 as isize)), DEMO)
    }
    /// The same queue, with messages marked as coming from `who`.
    pub fn of(&self, who: Who) -> Self {
        Post(self.0.clone(), who)
    }
    pub fn send(&self, m: Msg) {
        let mut q = self.0.0.lock();
        q.push((self.1, m));
        if q.len() == 1 {
            unsafe {
                let _ = PostMessageW(Some(HWND(self.0.1 as _)), WM_WAKE, WPARAM(0), LPARAM(0));
            }
        }
    }
    pub fn any(&self) -> bool {
        !self.0.0.lock().is_empty()
    }
    pub fn take(&self) -> Vec<(Who, Msg)> {
        std::mem::take(&mut self.0.0.lock())
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Saved {
    pub id: i64,
    pub name: String,
    pub phone: String,
    pub vault: (i64, i64),
    pub max_parts: u32,
}
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Config {
    /// 0: follow the system, 1: light, 2: dark.
    pub theme: u8,
    /// `None`: the user has not chosen yet, see [`crate::win::default_english`].
    pub english: Option<bool>,
    pub list: bool,
    /// Position in [`nex_core::SortBy::ALL`] and direction. `None`: newest first.
    pub sort: Option<(usize, bool)>,
    pub api_id: i32,
    pub api_hash: String,
    pub accounts: Vec<Saved>,
    /// The account on screen; the others keep running in the background.
    pub current: i64,
    /// Up to 0.1.1 there was a single account. Moved to `accounts` on load.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<Saved>,
    /// Account data to delete after signing out.
    pub wipe: Vec<i64>,
    /// Closing the window keeps the app in the system tray. `None` means yes.
    pub tray: Option<bool>,
    /// The "still running in the tray" notice was shown.
    pub tray_told: bool,
    /// Look for new versions automatically. `None` means yes.
    pub updates: Option<bool>,
}

pub fn root() -> PathBuf {
    let base = std::env::var_os("NEXDRIVE_DATA").map(PathBuf::from);
    base.unwrap_or_else(|| PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("NexDrive"))
}
pub fn dir_of(id: i64) -> PathBuf {
    root().join("accounts").join(id.to_string())
}
pub fn session_of(id: i64) -> PathBuf {
    dir_of(id).join("telegram.session")
}
/// Session of a sign-in in progress. It moves to the account folder once the account is known.
fn login_session() -> PathBuf {
    root().join("login.session")
}

fn pair(id: Option<String>, hash: Option<String>) -> Option<(i32, String)> {
    Some((id?.trim().parse().ok()?, hash.map(|h| h.trim().to_string()).filter(|h| !h.is_empty())?))
}
impl Config {
    pub fn load() -> Self {
        let _ = std::fs::create_dir_all(root());
        let mut c: Self =
            std::fs::read(root().join("config.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        c.migrate();
        c
    }
    /// 0.1.1 kept one account, with its session next to the config file.
    fn migrate(&mut self) {
        let old = root().join("telegram.session");
        let Some(a) = self.account.clone() else {
            // Signed in, but the vault was not ready before the app closed.
            if old.exists() {
                let _ = std::fs::rename(old, login_session());
            }
            return;
        };
        let _ = std::fs::create_dir_all(dir_of(a.id));
        // If the file is in use, leave everything as it is and try again next time.
        if old.exists() && std::fs::rename(&old, session_of(a.id)).is_err() {
            return;
        }
        self.account = None;
        self.current = a.id;
        self.accounts.retain(|x| x.id != a.id);
        self.accounts.push(a);
        self.save();
    }
    pub fn save(&self) {
        let p = root().join("config.json");
        let tmp = p.with_extension("tmp");
        if std::fs::write(&tmp, serde_json::to_vec_pretty(self).unwrap_or_default()).is_ok() {
            let _ = std::fs::rename(tmp, p);
        }
    }
    /// Key embedded at build time. With it, users only need to scan the QR code.
    pub fn builtin() -> Option<(i32, String)> {
        pair(option_env!("NEXDRIVE_API_ID").map(Into::into), option_env!("NEXDRIVE_API_HASH").map(Into::into))
    }
    /// API key: embedded at build time, from environment variables, or entered by the user.
    pub fn creds(&self) -> Option<(i32, String)> {
        Self::builtin()
            .or_else(|| pair(std::env::var("NEXDRIVE_API_ID").ok(), std::env::var("NEXDRIVE_API_HASH").ok()))
            .or_else(|| (self.api_id != 0 && !self.api_hash.is_empty()).then(|| (self.api_id, self.api_hash.clone())))
    }
    pub fn wipe(&mut self) {
        let n = self.wipe.len();
        self.wipe.retain(|id| {
            let d = dir_of(*id);
            d.exists() && std::fs::remove_dir_all(d).is_err()
        });
        if self.wipe.len() != n {
            self.save();
        }
    }
}

fn hooks(post: Post) -> Hooks {
    Hooks {
        emit: Box::new(move |e| match e {
            // Images are decoded on a background thread; the UI only receives pixels.
            Event::Thumb { id, path } => {
                let px = path.and_then(|p| media::decode(&p, 320));
                post.send(Msg::Thumb(id, px));
            }
            Event::Medium { id, path } => post.send(Msg::Medium(id, media::decode(&path, 2048))),
            Event::Ready { id, purpose: Purpose::Preview, path } => {
                let post = post.clone();
                let read = move || {
                    let (p2, i2) = (post.clone(), id.clone());
                    // A damaged file must not take the app down with it.
                    let d = path.and_then(|p| {
                        let page = move |n, w, px| p2.send(Msg::Page(i2.clone(), n, w, px));
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| doc::load(&p, page)))
                            .unwrap_or_else(|_| Err(nex_core::lang::t("Không đọc được file này", "This file cannot be read").into()))
                    });
                    post.send(Msg::Preview(id, d));
                };
                // Deeply nested documents need more stack than the default.
                let _ = std::thread::Builder::new().stack_size(16 << 20).spawn(read);
            }
            e => post.send(Msg::Core(e)),
        }),
        thumb: Box::new(media::thumbnail),
        preview: Box::new(media::preview),
        protect: media::protect,
        unprotect: media::unprotect,
        os: Default::default(),
    }
}

pub fn start_demo(rt: &Handle, post: Post) {
    let h = rt.clone();
    rt.spawn(async move {
        let dir = root().join("demo");
        // Two demos that use the same folder can open each other's links.
        let hub = std::env::var_os("NEXDRIVE_DEMO_SHARES").map_or_else(|| dir.join("shares"), PathBuf::from);
        let r = LocalRemote::with_hub(dir.join("channel"), hub, 4000).map_err(anyhow::Error::from).and_then(|r| {
            let ms = std::env::var("NEXDRIVE_DEMO_DELAY").ok().and_then(|v| v.parse().ok()).unwrap_or(60);
            r.delay_ms.store(ms, std::sync::atomic::Ordering::Relaxed);
            Engine::start(&h, &dir.join("account"), Arc::new(r), hooks(post.clone()))
        });
        match r {
            Ok(e) => {
                let a = Saved { id: DEMO, name: "Demo".into(), phone: String::new(), vault: (0, 0), max_parts: 4000 };
                post.send(Msg::Ready(Arc::new(e), a))
            }
            Err(e) => post.send(Msg::Failed(e.to_string())),
        }
    });
}

const PROTECT: Protect = Protect { seal: media::protect, open: media::unprotect };

fn engine(h: &Handle, post: &Post, id: i64, v: Vault) -> Result<Arc<Engine>> {
    Ok(Arc::new(Engine::start(h, &dir_of(id), Arc::new(v) as Arc<dyn Remote>, hooks(post.of(id)))?))
}

/// A share that somebody else made, next to the account that opened it.
pub fn guest(main: &Engine, post: &Post, who: Who, share: &str) -> Result<Arc<Engine>> {
    let mut h = hooks(post.of(who));
    h.os.cache_limit = 512 << 20;
    Ok(Arc::new(main.guest(share, h)?))
}

/// An account that is already signed in: local data shows right away and the network catches up afterwards.
pub fn start_known(rt: &Handle, post: Post, creds: (i32, String), a: Saved) {
    let h = rt.clone();
    let post = post.of(a.id);
    rt.spawn(async move {
        loop {
            let r = Tg::open(&session_of(a.id), creds.0, &creds.1, PROTECT).and_then(|(tg, mut updates)| {
                tokio::spawn(async move { while updates.recv().await.is_some() {} });
                engine(&h, &post, a.id, Vault::known(tg, a.vault, a.max_parts))
            });
            match r {
                Ok(e) => return post.send(Msg::Ready(e, a)),
                Err(e) => post.send(Msg::Failed(e.to_string())),
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
}

/// Signs in a new account. Closing `input` cancels.
pub fn start_login(rt: &Handle, post: Post, creds: (i32, String), known: Vec<i64>, mut input: UnboundedReceiver<LoginIn>) {
    let h = rt.clone();
    rt.spawn(async move {
        loop {
            match login(&h, &post, &creds, &known, &mut input).await {
                Ok(()) => return,
                Err(e) if input.is_closed() => return drop(e),
                Err(e) => {
                    post.send(Msg::Failed(e.to_string()));
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            }
        }
    });
}

async fn login(h: &Handle, post: &Post, creds: &(i32, String), known: &[i64], input: &mut UnboundedReceiver<LoginIn>) -> Result<()> {
    let (tg, mut updates) = Tg::open(&login_session(), creds.0, &creds.1, PROTECT)?;
    let acc = match tg.me().await? {
        Some(a) => a,
        None => {
            let p = post.clone();
            run_login(&tg, &mut updates, input, true, move |o| p.send(Msg::Login(o))).await?
        }
    };
    if known.contains(&acc.id) {
        // Keep the session that is already running and give this one back.
        tg.logout().await;
        post.send(Msg::Same(acc.id));
        return Ok(());
    }
    post.send(Msg::Connecting);
    let v = Vault::open(tg.clone(), None).await?;
    let a = Saved { id: acc.id, name: acc.name, phone: acc.phone, vault: v.hint(), max_parts: v.max_parts() };
    std::fs::create_dir_all(dir_of(a.id))?;
    tg.relocate(&session_of(a.id))?;
    let e = engine(h, post, a.id, v)?;
    tokio::spawn(async move { while updates.recv().await.is_some() {} });
    post.send(Msg::Ready(e, a));
    Ok(())
}
