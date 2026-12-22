//! Configuration, sign-in and engine startup. Runs on tokio and reports to the UI through the [`Post`] queue.
use crate::gfx::Pixels;
use crate::media;
use anyhow::{Result, anyhow};
use nex_core::local::LocalRemote;
use nex_core::{Engine, Event, Hooks, Id, Purpose, Remote};
use nex_telegram::{Account, LoginIn, LoginOut, Protect, Tg, Vault, run_login};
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
    Preview(Id, Result<Pixels, String>),
    Connecting,
    Login(LoginOut),
    Ready(Engine, Account),
    Failed(String),
}

#[derive(Clone)]
pub struct Post(Arc<(Mutex<Vec<Msg>>, isize)>);
impl Post {
    pub fn new(h: HWND) -> Self {
        Post(Arc::new((Mutex::new(vec![]), h.0 as isize)))
    }
    pub fn send(&self, m: Msg) {
        let mut q = self.0.0.lock();
        q.push(m);
        if q.len() == 1 {
            unsafe {
                let _ = PostMessageW(Some(HWND(self.0.1 as _)), WM_WAKE, WPARAM(0), LPARAM(0));
            }
        }
    }
    pub fn any(&self) -> bool {
        !self.0.0.lock().is_empty()
    }
    pub fn take(&self) -> Vec<Msg> {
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
    pub api_id: i32,
    pub api_hash: String,
    pub account: Option<Saved>,
    /// Account data to delete after signing out.
    pub wipe: Vec<i64>,
}

pub fn root() -> PathBuf {
    let base = std::env::var_os("NEXDRIVE_DATA").map(PathBuf::from);
    base.unwrap_or_else(|| PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("NexDrive"))
}
fn pair(id: Option<String>, hash: Option<String>) -> Option<(i32, String)> {
    Some((id?.trim().parse().ok()?, hash.map(|h| h.trim().to_string()).filter(|h| !h.is_empty())?))
}
impl Config {
    pub fn load() -> Self {
        let _ = std::fs::create_dir_all(root());
        std::fs::read(root().join("config.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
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
            let d = root().join("accounts").join(id.to_string());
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
            Event::Ready { id, purpose: Purpose::Preview, path } => {
                let post = post.clone();
                std::thread::spawn(move || {
                    let px = path.and_then(|p| {
                        media::decode(&p, 4096)
                            .ok_or_else(|| nex_core::lang::t("Windows không đọc được định dạng này", "Windows cannot decode this format").to_string())
                    });
                    post.send(Msg::Preview(id, px));
                });
            }
            e => post.send(Msg::Core(e)),
        }),
        thumb: Box::new(media::thumbnail),
        protect: media::protect,
        unprotect: media::unprotect,
    }
}

pub fn start_demo(rt: &Handle, post: Post) {
    let h = rt.clone();
    rt.spawn(async move {
        let dir = root().join("demo");
        let r = LocalRemote::open(dir.join("channel"), 4000).map_err(anyhow::Error::from).and_then(|r| {
            let ms = std::env::var("NEXDRIVE_DEMO_DELAY").ok().and_then(|v| v.parse().ok()).unwrap_or(60);
            r.delay_ms.store(ms, std::sync::atomic::Ordering::Relaxed);
            Engine::start(&h, &dir.join("account"), Arc::new(r), hooks(post.clone()))
        });
        match r {
            Ok(e) => post.send(Msg::Ready(e, Account { id: 0, name: "Demo".into(), phone: String::new() })),
            Err(e) => post.send(Msg::Failed(e.to_string())),
        }
    });
}

pub fn start_telegram(rt: &Handle, post: Post, cfg: Config, mut input: UnboundedReceiver<LoginIn>) {
    let h = rt.clone();
    rt.spawn(async move {
        loop {
            match telegram(&h, &post, &cfg, &mut input).await {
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

async fn telegram(h: &Handle, post: &Post, cfg: &Config, input: &mut UnboundedReceiver<LoginIn>) -> Result<()> {
    let (id, hash) = cfg.creds().ok_or_else(|| anyhow!("api_id"))?;
    let file = root().join("telegram.session");
    let (tg, mut updates) = Tg::open(&file, id, &hash, Protect { seal: media::protect, open: media::unprotect })?;
    let start = |acc: &Account, v: Vault| {
        let dir = root().join("accounts").join(acc.id.to_string());
        Engine::start(h, &dir, Arc::new(v) as Arc<dyn Remote>, hooks(post.clone()))
    };
    // Existing account: show local data right away and sync with the network afterwards.
    if let Some(a) = cfg.account.as_ref().filter(|_| file.exists()) {
        let acc = Account { id: a.id, name: a.name.clone(), phone: a.phone.clone() };
        let e = start(&acc, Vault::known(tg, a.vault, a.max_parts))?;
        tokio::spawn(async move { while updates.recv().await.is_some() {} });
        post.send(Msg::Ready(e, acc));
        return Ok(());
    }
    let acc = match tg.me().await? {
        Some(a) => a,
        None => {
            let p = post.clone();
            run_login(&tg, &mut updates, input, move |o| p.send(Msg::Login(o))).await?
        }
    };
    post.send(Msg::Connecting);
    let v = Vault::open(tg, None).await?;
    let mut c = Config::load();
    c.account =
        Some(Saved { id: acc.id, name: acc.name.clone(), phone: acc.phone.clone(), vault: v.hint(), max_parts: v.max_parts() });
    c.wipe.retain(|w| *w != acc.id);
    c.save();
    let e = start(&acc, v)?;
    tokio::spawn(async move { while updates.recv().await.is_some() {} });
    post.send(Msg::Ready(e, acc));
    Ok(())
}
