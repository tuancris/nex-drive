//! Accounts, sign-in and settings, and the JSON the user interface speaks. Contains nothing Java-specific.
use anyhow::{Result, anyhow, bail};
use nex_core::lang::{is_english, set_english, t};
use nex_core::local::LocalRemote;
use nex_core::model::ext;
use nex_core::update::{KEY, parse, verify};
use nex_core::{Cat, Cmd, DocIn, Engine, Event, Hooks, Id, Item, Op, Os, Purpose, Remote, ShareInfo, ShareKind, ShareOpts, SortBy, TState, View, new_id, now};
use nex_telegram::{LoginIn, LoginOut, Protect, Tg, Vault, run_login};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Runtime;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// Account number of the demo library.
const DEMO: i64 = 0;
/// Shares somebody else made are numbered downwards from here, far below any account.
const GUESTS: i64 = -1 << 40;

/// What the operating system has to provide.
#[derive(Clone, Copy)]
pub struct Sys {
    pub emit: fn(&str),
    pub thumb: fn(&Path) -> Option<Vec<u8>>,
    pub preview: fn(&Path) -> Option<Vec<u8>>,
    pub protect: fn(&[u8]) -> Option<Vec<u8>>,
    pub unprotect: fn(&[u8]) -> Option<Vec<u8>>,
    pub open: fn(&Path) -> std::io::Result<std::fs::File>,
    pub stat: fn(&Path) -> std::io::Result<(u64, i64)>,
    pub tree: fn(&Path) -> Option<Vec<(DocIn, i64)>>,
    pub may_backup: fn() -> bool,
}

#[derive(Serialize, Deserialize, Clone)]
struct Saved {
    id: i64,
    name: String,
    phone: String,
    vault: (i64, i64),
    max_parts: u32,
}
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
struct Config {
    /// 0: follow the system, 1: light, 2: dark.
    theme: u8,
    /// `None`: follow the system.
    english: Option<bool>,
    list: bool,
    /// Watched folders may also use mobile data.
    mobile: bool,
    updates: Option<bool>,
    api_id: i32,
    api_hash: String,
    accounts: Vec<Saved>,
    current: i64,
    /// The demo library was open last time and there is no account yet.
    demo: bool,
    /// Account data to delete after signing out.
    wipe: Vec<i64>,
}

#[derive(Deserialize)]
#[serde(tag = "c", rename_all = "snake_case")]
enum In {
    /// Asks for the state again, for a user interface that has just started.
    State,
    Creds { id: i32, hash: String },
    LoginStart,
    LoginCancel,
    LoginQr,
    LoginPhone { v: String },
    LoginCode { v: String },
    LoginPassword { v: String },
    Demo,
    Switch { id: i64 },
    Logout,
    Set { theme: Option<u8>, english: Option<bool>, list: Option<bool>, mobile: Option<bool>, updates: Option<bool> },
    /// The app is back on screen or the network changed.
    Wake { reconnect: bool },

    List { seq: u64, view: String, arg: String, sort: u8, desc: bool },
    Folders,
    Mkdir { name: String, parent: Id },
    Move { ids: Vec<Id>, parent: Id },
    Rename { id: Id, name: String },
    Star { ids: Vec<Id>, on: bool },
    Trash { ids: Vec<Id>, on: bool },
    Purge { ids: Vec<Id> },
    EmptyTrash,
    AlbumNew { name: String, ids: Vec<Id> },
    AlbumRename { id: Id, name: String },
    AlbumDel { id: Id },
    AlbumItems { id: Id, ids: Vec<Id>, on: bool },
    /// Files: [address, name, size, folder, folder, …].
    Upload { parent: Id, docs: Vec<(String, String, u64, Vec<String>)> },
    Download { ids: Vec<Id>, dir: String },
    Fetch { id: Id, preview: bool },
    /// Pictures: a smaller copy, and the original too if `full`.
    View { id: Id, full: bool },
    Unview { id: Id },
    Warm { id: Id },
    Thumb { id: Id },
    Stream { id: Id },
    Pause { id: Option<i64> },
    Resume { id: Option<i64> },
    Cancel { id: i64 },
    ClearDone,
    BackupAdd { path: String, name: String },
    BackupDel { id: i64 },
    BackupNow,
    Sync,
    Rebuild,
    Key { pass: String },

    Share { ids: Vec<Id>, name: String, album: bool, full: bool, pass: String, days: u32, ask: bool },
    ShareStop { id: Id },
    ShareRetry { id: Id },
    ShareOpen { link: String, pass: Option<String> },
    /// Back to the account's own library.
    ShareExit,
    /// Copies files of the entered share into the account's library; all of them if `ids` is empty.
    ShareSave { ids: Vec<Id> },
}

struct Slot {
    acc: Saved,
    engine: Arc<Engine>,
    vault: Option<Arc<Vault>>,
}
/// A share that has been entered. Its downloads go on after leaving it.
struct Guest {
    acc: i64,
    share: Id,
    name: String,
    engine: Arc<Engine>,
}
#[derive(Default)]
struct State {
    cfg: Config,
    slots: HashMap<i64, Slot>,
    guests: HashMap<i64, Guest>,
    /// The share on screen instead of the account's library.
    guest: Option<i64>,
    login: Option<UnboundedSender<LoginIn>>,
    /// Number of the sign-in in progress; messages from older ones are dropped.
    ticket: u64,
    /// The user asked to sign out, so the local data goes too.
    leaving: HashSet<i64>,
    system_english: bool,
}
impl State {
    fn home(&self) -> Option<Arc<Engine>> {
        self.slots.get(&self.cfg.current).map(|s| s.engine.clone())
    }
    /// The engine on screen.
    fn here(&self) -> Option<Arc<Engine>> {
        match self.guest {
            Some(g) => self.guests.get(&g).map(|g| g.engine.clone()),
            None => self.home(),
        }
    }
}
struct Inner {
    root: PathBuf,
    sys: Sys,
    rt: Runtime,
    s: Mutex<State>,
}
#[derive(Clone)]
pub struct App(Arc<Inner>);

fn creds(cfg: &Config) -> Option<(i32, String)> {
    let built = option_env!("NEXDRIVE_API_ID").and_then(|v| v.trim().parse().ok()).zip(option_env!("NEXDRIVE_API_HASH"));
    built
        .map(|(i, h)| (i, h.trim().to_string()))
        .or_else(|| (cfg.api_id != 0 && !cfg.api_hash.is_empty()).then(|| (cfg.api_id, cfg.api_hash.clone())))
}

impl App {
    pub fn start(root: PathBuf, sys: Sys, english: bool) -> App {
        let _ = std::fs::create_dir_all(&root);
        let cfg: Config = std::fs::read(root.join("config.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        set_english(cfg.english.unwrap_or(english));
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .thread_stack_size(1 << 20)
            .enable_all()
            .build()
            .expect("could not create the runtime");
        let a = App(Arc::new(Inner { root, sys, rt, s: Mutex::new(State { cfg, system_english: english, ..Default::default() }) }));
        a.wipe();
        a.connect();
        a
    }

    fn emit(&self, v: Value) {
        (self.0.sys.emit)(&v.to_string())
    }
    fn dir_of(&self, id: i64) -> PathBuf {
        if id == DEMO { self.0.root.join("demo").join("account") } else { self.0.root.join("accounts").join(id.to_string()) }
    }
    fn session_of(&self, id: i64) -> PathBuf {
        self.dir_of(id).join("telegram.session")
    }
    fn save(&self, cfg: &Config) {
        let p = self.0.root.join("config.json");
        let tmp = p.with_extension("tmp");
        if std::fs::write(&tmp, serde_json::to_vec_pretty(cfg).unwrap_or_default()).is_ok() {
            let _ = std::fs::rename(tmp, p);
        }
    }
    fn wipe(&self) {
        let mut s = self.0.s.lock();
        let n = s.cfg.wipe.len();
        s.cfg.wipe.retain(|id| {
            let d = self.dir_of(*id);
            d.exists() && std::fs::remove_dir_all(d).is_err()
        });
        if s.cfg.wipe.len() != n {
            self.save(&s.cfg);
        }
    }

    fn state(&self) {
        let v = {
            let s = self.0.s.lock();
            let c = &s.cfg;
            let phase = if s.login.is_some() {
                "login"
            } else if s.slots.contains_key(&c.current) {
                "main"
            } else if c.demo || !c.accounts.is_empty() {
                "boot"
            } else if creds(c).is_none() {
                "setup"
            } else {
                "login"
            };
            let mut acc: Vec<Value> = c.accounts.iter().map(|a| json!({ "id": a.id, "name": a.name, "phone": a.phone })).collect();
            if let Some(d) = s.slots.get(&DEMO) {
                acc.push(json!({ "id": DEMO, "name": d.acc.name, "phone": "" }));
            }
            json!({
                "e": "state", "phase": phase, "accounts": acc, "account": c.current, "current": s.guest.unwrap_or(c.current),
                "guest": s.guest.and_then(|g| s.guests.get(&g)).map(|g| &g.name), "guests": s.guests.keys().collect::<Vec<_>>(), "english": is_english(), "theme": c.theme,
                "list": c.list, "mobile": c.mobile, "updates": c.updates.unwrap_or(true), "version": env!("CARGO_PKG_VERSION"),
            })
        };
        self.emit(v);
    }

    /// Starts every known account, or a sign-in if there is none.
    fn connect(&self) {
        let (cr, accounts) = {
            let mut s = self.0.s.lock();
            if !s.cfg.accounts.iter().any(|a| a.id == s.cfg.current) {
                s.cfg.current = s.cfg.accounts.first().map_or(DEMO, |a| a.id);
            }
            (creds(&s.cfg), s.cfg.accounts.clone())
        };
        if accounts.is_empty() && self.0.s.lock().cfg.demo {
            self.start_demo();
        } else if let Some(cr) = cr {
            if accounts.is_empty() {
                self.start_login();
            }
            for a in accounts {
                self.start_known(cr.clone(), a);
            }
        }
        self.state();
    }

    fn hooks(&self, id: i64) -> Hooks {
        let (app, sys) = (Arc::downgrade(&self.0), self.0.sys);
        Hooks {
            emit: Box::new(move |e| {
                if let Some(a) = app.upgrade() {
                    App(a).on_core(id, e)
                }
            }),
            thumb: Box::new(sys.thumb),
            preview: Box::new(sys.preview),
            protect: sys.protect,
            unprotect: sys.unprotect,
            os: Os { open: sys.open, stat: sys.stat, tree: sys.tree, inbox: Some(self.0.root.join("inbox")), cache_limit: 512 << 20, may_backup: sys.may_backup, may_pack: sys.may_backup, ..Os::default() },
        }
    }
    fn protect(&self) -> Protect {
        Protect { seal: self.0.sys.protect, open: self.0.sys.unprotect }
    }

    fn engine(&self, id: i64, r: Arc<dyn Remote>) -> Result<Arc<Engine>> {
        Ok(Arc::new(Engine::start(self.0.rt.handle(), &self.dir_of(id), r, self.hooks(id))?))
    }
    fn ready(&self, acc: Saved, engine: Arc<Engine>, vault: Option<Arc<Vault>>, show: bool) {
        {
            let mut s = self.0.s.lock();
            if show {
                s.login = None;
                s.guest = None;
                s.cfg.current = acc.id;
                s.cfg.demo = acc.id == DEMO && s.cfg.accounts.is_empty();
                if acc.id == DEMO {
                    self.save(&s.cfg);
                } else {
                    s.cfg.wipe.retain(|i| *i != acc.id);
                    s.cfg.accounts.retain(|a| a.id != acc.id);
                    s.cfg.accounts.push(acc.clone());
                    self.save(&s.cfg);
                }
            }
            s.slots.insert(acc.id, Slot { acc, engine: engine.clone(), vault });
        }
        self.state();
        engine.send(Cmd::Refresh);
    }

    /// Local data shows right away and the network catches up afterwards.
    fn start_known(&self, cr: (i32, String), a: Saved) {
        let me = self.clone();
        self.0.rt.spawn(async move {
            loop {
                let r = Tg::open(&me.session_of(a.id), cr.0, &cr.1, me.protect()).and_then(|(tg, mut updates)| {
                    tokio::spawn(async move { while updates.recv().await.is_some() {} });
                    let v = Arc::new(Vault::known(tg, a.vault, a.max_parts));
                    Ok((me.engine(a.id, v.clone())?, v))
                });
                match r {
                    Ok((e, v)) => return me.ready(a, e, Some(v), false),
                    Err(e) => me.toast(false, &e.to_string()),
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });
    }

    fn start_demo(&self) {
        let me = self.clone();
        self.0.rt.spawn(async move {
            let r = LocalRemote::open(me.0.root.join("demo").join("channel"), 4000).map_err(anyhow::Error::from).and_then(|r| {
                r.delay_ms.store(60, std::sync::atomic::Ordering::Relaxed);
                me.engine(DEMO, Arc::new(r))
            });
            match r {
                Ok(e) => me.ready(Saved { id: DEMO, name: "Demo".into(), phone: String::new(), vault: (0, 0), max_parts: 4000 }, e, None, true),
                Err(e) => {
                    me.toast(false, &e.to_string());
                    // Never leave the user on the waiting screen.
                    let start = {
                        let mut s = me.0.s.lock();
                        s.cfg.demo = false;
                        s.slots.is_empty() && s.login.is_none()
                    };
                    if start {
                        me.start_login();
                    }
                    me.state();
                }
            }
        });
    }

    fn toast(&self, ok: bool, text: &str) {
        self.emit(json!({ "e": "toast", "ok": ok, "text": text }));
    }

    fn start_login(&self) {
        let (tx, mut input) = unbounded_channel();
        let (cr, ticket) = {
            let mut s = self.0.s.lock();
            let Some(cr) = creds(&s.cfg) else { return };
            s.login = Some(tx);
            s.ticket += 1;
            (cr, s.ticket)
        };
        let me = self.clone();
        self.0.rt.spawn(async move {
            loop {
                match me.login(&cr, ticket, &mut input).await {
                    Ok(()) => return,
                    Err(_) if input.is_closed() => return,
                    // The step that was open is lost, so the user interface starts over.
                    Err(e) => me.login_out(ticket, json!({ "step": "failed", "text": e.to_string() })),
                }
                tokio::time::sleep(Duration::from_secs(4)).await;
            }
        });
    }
    fn login_out(&self, ticket: u64, mut v: Value) {
        if self.0.s.lock().ticket == ticket {
            v["e"] = "login".into();
            self.emit(v);
        }
    }

    async fn login(&self, cr: &(i32, String), ticket: u64, input: &mut UnboundedReceiver<LoginIn>) -> Result<()> {
        // Each attempt has its own file, so one that was cancelled cannot disturb the next.
        let file = self.0.root.join("login.session");
        let (tg, mut updates) = Tg::open(&file, cr.0, &cr.1, self.protect())?;
        let acc = match tg.me().await? {
            Some(a) => a,
            None => {
                self.login_out(ticket, json!({ "step": "online" }));
                let out = |o| {
                    self.login_out(ticket, match o {
                        LoginOut::Qr(link) => json!({ "step": "qr", "rows": qr(&link) }),
                        LoginOut::NeedCode { app } => json!({ "step": "code", "app": app }),
                        LoginOut::NeedPassword(hint) => json!({ "step": "password", "hint": hint }),
                        LoginOut::Error(e) => json!({ "step": "error", "text": e }),
                    })
                };
                run_login(&tg, &mut updates, input, false, out).await?
            }
        };
        if self.0.s.lock().cfg.accounts.iter().any(|a| a.id == acc.id) {
            // Keep the session that is already running and give this one back.
            tg.logout().await;
            {
                let mut s = self.0.s.lock();
                s.login = None;
                s.guest = None;
                s.cfg.current = acc.id;
            }
            self.state();
            self.toast(true, t("Tài khoản này đã có trong app", "This account is already in the app"));
            self.refresh();
            return Ok(());
        }
        self.login_out(ticket, json!({ "step": "vault" }));
        let v = Vault::open(tg.clone(), None).await?;
        let a = Saved { id: acc.id, name: acc.name, phone: acc.phone, vault: v.hint(), max_parts: v.max_parts() };
        std::fs::create_dir_all(self.dir_of(a.id))?;
        tg.relocate(&self.session_of(a.id))?;
        let v = Arc::new(v);
        let e = self.engine(a.id, v.clone())?;
        tokio::spawn(async move { while updates.recv().await.is_some() {} });
        self.ready(a, e, Some(v), true);
        Ok(())
    }

    fn refresh(&self) {
        self.engine_now(Cmd::Refresh);
    }
    fn engine_now(&self, c: Cmd) {
        let e = self.0.s.lock().here();
        if let Some(e) = e {
            e.send(c);
        }
    }

    /// Shows a share that the account on screen has just opened.
    fn enter(&self, acc: i64, share: Id) -> Result<()> {
        let (known, main) = {
            let s = self.0.s.lock();
            if s.cfg.current != acc {
                return Ok(());
            }
            (s.guests.iter().find(|(_, g)| g.acc == acc && g.share == share).map(|(w, _)| *w), s.home())
        };
        let Some(main) = main else { return Ok(()) };
        let name = main.inner.store.share(&share)?.map_or(String::new(), |s| s.name);
        let fresh = match known {
            Some(_) => None,
            None => {
                let who = self.0.s.lock().guests.keys().min().copied().unwrap_or(GUESTS) - 1;
                let mut h = self.hooks(who);
                // Files waiting to be uploaded belong to the accounts.
                (h.os.inbox, h.os.cache_limit) = (None, 256 << 20);
                Some((who, Arc::new(main.guest(&share, h)?)))
            }
        };
        {
            let mut s = self.0.s.lock();
            if s.cfg.current != acc {
                return Ok(());
            }
            let who = match fresh {
                Some((who, engine)) => {
                    s.guests.insert(who, Guest { acc, share, name, engine });
                    who
                }
                None => {
                    let who = known.unwrap_or_default();
                    let Some(g) = s.guests.get_mut(&who) else { return Ok(()) };
                    g.name = name;
                    who
                }
            };
            s.guest = Some(who);
        }
        self.state();
        self.refresh();
        self.engine_now(Cmd::Sync);
        Ok(())
    }

    /// Ends the engines of shares; the one on screen gives way to the account's library.
    fn leave(&self, which: impl Fn(&Guest) -> bool) {
        let gone: Vec<Guest> = {
            let mut s = self.0.s.lock();
            let ids: Vec<i64> = s.guests.iter().filter(|(_, g)| which(g)).map(|(w, _)| *w).collect();
            s.guest = s.guest.filter(|g| !ids.contains(g));
            ids.iter().filter_map(|w| s.guests.remove(w)).collect()
        };
        drop(gone);
    }

    /// For the account itself, even while a share is on screen.
    fn home(&self, c: Cmd) {
        let e = self.0.s.lock().home();
        if let Some(e) = e {
            e.send(c);
        }
    }

    fn gone(&self, id: i64) {
        let slot = {
            let mut s = self.0.s.lock();
            let slot = s.slots.remove(&id);
            if slot.is_none() {
                return;
            }
            let asked = s.leaving.remove(&id);
            s.cfg.demo &= id != DEMO;
            s.cfg.accounts.retain(|a| a.id != id);
            if asked {
                s.cfg.wipe.push(id);
            } else {
                let _ = std::fs::remove_file(self.session_of(id));
            }
            if s.cfg.current == id {
                s.cfg.current = s.cfg.accounts.iter().find(|a| s.slots.contains_key(&a.id)).map_or(DEMO, |a| a.id);
            }
            self.save(&s.cfg);
            if !asked {
                let n = slot.as_ref().map_or("", |s| s.acc.name.as_str());
                self.toast(false, &format!("{n}: {}", t("phiên đăng nhập đã hết hạn", "session expired")));
            }
            slot
        };
        self.leave(|g| g.acc == id);
        drop(slot);
        self.wipe();
        if self.0.s.lock().slots.is_empty() {
            self.start_login();
        }
        self.state();
        self.refresh();
    }

    fn on_core(&self, who: i64, e: Event) {
        let v = match e {
            Event::LoggedOut => {
                // The engine must not be dropped from inside its own callback.
                let me = self.clone();
                self.0.rt.spawn(async move { me.gone(who) });
                return;
            }
            Event::List { seq, items, crumbs } => {
                json!({ "e": "list", "seq": seq, "items": items.iter().map(item).collect::<Vec<_>>(), "crumbs": crumbs })
            }
            Event::Folders(f) => json!({ "e": "folders", "items": f.iter().map(item).collect::<Vec<_>>() }),
            Event::Side { albums, stats, backups, encrypted, .. } => json!({
                "e": "side", "albums": albums.iter().map(|a| json!([a.id, a.name, a.count])).collect::<Vec<_>>(),
                "files": stats.files, "bytes": stats.bytes, "cats": stats.by_cat, "encrypted": encrypted,
                "backups": backups.iter().map(|b| json!([b.id, b.path, b.last])).collect::<Vec<_>>(),
            }),
            Event::Transfers(l) => json!({
                "e": "transfers", "active": l.active, "queued": l.queued, "paused": l.paused, "failed": l.failed, "done": l.done, "flood": l.flood_secs,
                "rows": l.rows.iter().map(|r| {
                    let st = match r.state { TState::Queued => 0, TState::Running => 1, TState::Paused => 2, TState::Done => 3, TState::Failed => 4 };
                    json!([r.id, r.up, r.name, r.size, r.done, r.speed, st, r.error, r.at])
                }).collect::<Vec<_>>(),
            }),
            Event::Changed => json!({ "e": "changed" }),
            Event::Thumb { id, path } => json!({ "e": "thumb", "id": id, "path": path }),
            Event::Ready { id, purpose, path } => {
                let (path, error) = match path { Ok(p) => (Some(p), None), Err(e) => (None, Some(e)) };
                json!({ "e": "ready", "id": id, "preview": purpose == Purpose::Preview, "path": path, "error": error })
            }
            Event::Progress { id, done, total, wait } => json!({ "e": "progress", "id": id, "done": done, "total": total, "wait": wait }),
            Event::Medium { id, path } => json!({ "e": "medium", "id": id, "path": path }),
            Event::Thumbs => json!({ "e": "thumbs" }),
            // Only the Windows app compares folders.
            Event::Check(_) => return,
            Event::StreamUrl(u) => json!({ "e": "stream", "url": u }),
            Event::Saved(p) => json!({ "e": "saved", "path": p }),
            Event::Sync { busy, error } => json!({ "e": "sync", "busy": busy, "error": error }),
            Event::NeedKey(wrong) => json!({ "e": "need_key", "wrong": wrong }),
            Event::KeyReady => json!({ "e": "key_ready" }),
            Event::Toast { ok, text } => json!({ "e": "toast", "ok": ok, "text": text }),
            Event::Shares(v) => json!({ "e": "shares", "items": v.iter().map(share).collect::<Vec<_>>() }),
            Event::Shared(s) => json!({ "e": "shared", "id": s.id }),
            Event::SharePass { link, wrong } => json!({ "e": "share_pass", "link": link, "wrong": wrong }),
            Event::ShareOpened(id) => {
                // Opening its database takes a moment and must not hold up this engine.
                let me = self.clone();
                self.0.rt.spawn_blocking(move || {
                    if let Err(e) = me.enter(who, id) {
                        me.toast(false, &e.to_string());
                    }
                    me.emit(json!({ "e": "share_opened" }));
                });
                return;
            }
        };
        let mut v = v;
        v["who"] = who.into();
        self.emit(v);
    }

    pub fn send(&self, s: &str) {
        match serde_json::from_str(s) {
            Ok(c) => self.run(c),
            Err(e) => self.toast(false, &format!("command: {e}")),
        }
    }

    fn login_in(&self, i: LoginIn) {
        if let Some(tx) = &self.0.s.lock().login {
            let _ = tx.send(i);
        }
    }

    fn run(&self, c: In) {
        let op = |o: Op| Cmd::Do(vec![o]);
        let ts = now();
        let cmd = match c {
            In::State => {
                self.state();
                return self.refresh();
            }
            In::Creds { id, hash } => {
                {
                    let mut s = self.0.s.lock();
                    (s.cfg.api_id, s.cfg.api_hash) = (id, hash.trim().into());
                    self.save(&s.cfg);
                }
                return self.connect();
            }
            In::LoginStart => {
                self.start_login();
                return self.state();
            }
            In::LoginCancel => {
                {
                    let mut s = self.0.s.lock();
                    if s.slots.is_empty() {
                        return;
                    }
                    s.login = None;
                    s.ticket += 1;
                }
                self.state();
                return self.refresh();
            }
            In::LoginQr => return self.login_in(LoginIn::Qr),
            In::LoginPhone { v } => return self.login_in(LoginIn::Phone(v)),
            In::LoginCode { v } => return self.login_in(LoginIn::Code(v)),
            In::LoginPassword { v } => return self.login_in(LoginIn::Password(v)),
            In::Demo => return self.start_demo(),
            In::Switch { id } => {
                {
                    let mut s = self.0.s.lock();
                    if !s.slots.contains_key(&id) {
                        return;
                    }
                    s.cfg.current = id;
                    s.guest = None;
                    self.save(&s.cfg);
                }
                self.state();
                return self.refresh();
            }
            In::Logout => {
                let id = {
                    let mut s = self.0.s.lock();
                    let id = s.cfg.current;
                    if id != DEMO {
                        s.leaving.insert(id);
                    }
                    id
                };
                if id == DEMO {
                    return self.gone(DEMO);
                }
                Cmd::Logout
            }
            In::Set { theme, english, list, mobile, updates } => {
                {
                    let mut s = self.0.s.lock();
                    let c = &mut s.cfg;
                    c.theme = theme.unwrap_or(c.theme);
                    c.list = list.unwrap_or(c.list);
                    c.mobile = mobile.unwrap_or(c.mobile);
                    c.english = english.or(c.english);
                    c.updates = updates.or(c.updates);
                    set_english(c.english.unwrap_or(s.system_english));
                    self.save(&s.cfg);
                }
                return self.state();
            }
            In::Wake { reconnect } => {
                let v: Vec<_> = self.0.s.lock().slots.values().map(|s| (s.engine.clone(), s.vault.clone())).collect();
                for (e, v) in v {
                    if let Some(v) = v.filter(|_| reconnect) {
                        let _rt = self.0.rt.enter();
                        v.reconnect();
                    }
                    e.send(Cmd::Sync);
                }
                if self.0.s.lock().guest.is_some() {
                    self.engine_now(Cmd::Sync);
                }
                return;
            }
            In::List { seq, view, arg, sort, desc } => {
                let view = match view.as_str() {
                    "photos" => View::Photos,
                    "recent" => View::Recent,
                    "starred" => View::Starred,
                    "album" => View::Album(arg),
                    "trash" => View::Trash,
                    "search" => View::Search(arg),
                    _ => View::Folder(arg),
                };
                Cmd::List { seq, view, sort: SortBy::ALL.get(sort as usize).copied().unwrap_or(SortBy::Date), desc }
            }
            In::Folders => Cmd::Folders,
            In::Mkdir { name, parent } => op(Op::Mkdir { id: new_id(), name, parent, ts }),
            In::Move { ids, parent } => op(Op::Move { ids, parent }),
            In::Rename { id, name } => op(Op::Rename { id, name }),
            In::Star { ids, on } => op(Op::Star { ids, on }),
            In::Trash { ids, on } => op(Op::Trash { ids, ts: if on { ts } else { 0 } }),
            In::Purge { ids } => op(Op::Purge { ids }),
            In::EmptyTrash => Cmd::EmptyTrash,
            In::AlbumNew { name, ids } => {
                let id = new_id();
                let mut v = vec![Op::Album { id: id.clone(), name, ts }];
                if !ids.is_empty() {
                    v.push(Op::AlbumItems { id, ids, on: true });
                }
                Cmd::Do(v)
            }
            In::AlbumRename { id, name } => op(Op::Album { id, name, ts }),
            In::AlbumDel { id } => op(Op::AlbumDel { id }),
            In::AlbumItems { id, ids, on } => op(Op::AlbumItems { id, ids, on }),
            In::Upload { parent, docs } => {
                Cmd::UploadDocs { parent, docs: docs.into_iter().map(|(path, name, size, dirs)| DocIn { path, name, size, dirs }).collect() }
            }
            In::Download { ids, dir } => {
                let _ = std::fs::create_dir_all(&dir);
                Cmd::Download { ids, dir: dir.into() }
            }
            In::Fetch { id, preview } => Cmd::Fetch { id, purpose: if preview { Purpose::Preview } else { Purpose::Open } },
            In::View { id, full } => Cmd::View { id, full },
            In::Unview { id } => Cmd::Unview(id),
            In::Warm { id } => Cmd::Warm(id),
            In::Thumb { id } => Cmd::Thumb(id),
            In::Stream { id } => Cmd::Stream(id),
            In::Pause { id } => Cmd::Pause(id),
            In::Resume { id } => Cmd::Resume(id),
            In::Cancel { id } => Cmd::Cancel(id),
            In::ClearDone => Cmd::ClearDone,
            In::BackupAdd { path, name } => Cmd::BackupAs { path: path.into(), name },
            In::BackupDel { id } => Cmd::BackupDel(id),
            In::BackupNow => {
                // Every account has folders of its own.
                let v: Vec<_> = self.0.s.lock().slots.values().map(|s| s.engine.clone()).collect();
                v.iter().for_each(|e| e.send(Cmd::BackupNow));
                return;
            }
            In::Sync => Cmd::Sync,
            In::Rebuild => Cmd::Rebuild,
            In::Key { pass } => Cmd::SetKey(pass),
            In::Share { ids, name, album, full, pass, days, ask } => Cmd::Share { ids, name, opts: ShareOpts { album, full, pass, days, ask } },
            In::ShareStop { id } => {
                // Its engine has files open in the folder that is about to go.
                self.leave(|g| g.share == id);
                self.state();
                return self.home(Cmd::ShareStop(id));
            }
            In::ShareRetry { id } => return self.home(Cmd::ShareRetry(id)),
            In::ShareOpen { link, pass } => return self.home(Cmd::ShareOpen { link, pass }),
            In::ShareExit => {
                self.0.s.lock().guest = None;
                self.state();
                return self.refresh();
            }
            In::ShareSave { ids } => {
                let (home, here, name) = {
                    let s = self.0.s.lock();
                    let Some(g) = s.guest.and_then(|g| s.guests.get(&g)) else { return };
                    let Some(h) = s.home() else { return };
                    (h, g.engine.clone(), g.name.clone())
                };
                let ids = if ids.is_empty() { here.inner.store.children("").unwrap_or_default().into_iter().map(|i| i.id).collect() } else { ids };
                if !ids.is_empty() {
                    home.save_from(&here, ids, name);
                }
                return;
            }
        };
        self.engine_now(cmd);
    }
}

/// One item as a short array: a folder can hold tens of thousands.
fn item(i: &Item) -> Value {
    let kind = match i.cat {
        Cat::Image => 1,
        Cat::Video => 2,
        Cat::Audio => 3,
        _ if ext(&i.name) == "pdf" => 4,
        _ if nex_docs::supported(i) => 5,
        _ => 0,
    };
    json!([i.id, i.parent, i.cat as u8, i.name, i.size, i.mtime, i.created, i.starred, i.trashed, i.enc, kind])
}

fn share(i: &ShareInfo) -> Value {
    let s = &i.share;
    let kind = match s.kind { ShareKind::Album => 0, ShareKind::Link => 1, ShareKind::Guest => 2 };
    json!([s.id, kind, s.name, s.link, s.locked, s.until, s.files, s.bytes, s.skipped, s.ready, i.done, i.total, i.done_bytes, i.bytes, i.error])
}

/// The code as rows of `0` and `1`.
fn qr(s: &str) -> Vec<String> {
    let Ok(q) = qrcodegen::QrCode::encode_text(s, qrcodegen::QrCodeEcc::Medium) else { return vec![] };
    (0..q.size()).map(|y| (0..q.size()).map(|x| if q.get_module(x, y) { '1' } else { '0' }).collect()).collect()
}

pub fn newer(raw: &[u8]) -> Result<String> {
    let m = verify(raw, KEY)?;
    if !m.url.starts_with("https://github.com/tuancris/nex-drive/") || m.size > 200 << 20 {
        bail!("url")
    }
    Ok(if parse(&m.version) > parse(env!("CARGO_PKG_VERSION")) { serde_json::to_string(&m)? } else { String::new() })
}

pub fn render(file: &Path, out: &Path, note: &str) -> Result<Vec<String>> {
    let d = nex_docs::load(file, nex_docs::encoded)?;
    let _ = std::fs::remove_dir_all(out);
    std::fs::create_dir_all(out)?;
    let mut names = vec![];
    for (i, (name, html)) in nex_docs::html::render(&d, note).into_iter().enumerate() {
        std::fs::write(out.join(format!("{i}.html")), html)?;
        names.push(name);
    }
    if names.is_empty() { Err(anyhow!("empty")) } else { Ok(names) }
}
