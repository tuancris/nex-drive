//! State and main screen. The UI is redrawn from scratch every frame; hit areas are recorded while drawing.
use crate::a11y::Stop;
use crate::account::{self, Config, DEMO, Msg, Post, Saved, Who};
use crate::edit::Edit;
use crate::gfx::*;
use crate::doc::Doc;
use crate::docview::DocView;
use crate::icons;
use crate::own;
use crate::theme::{self, Theme, tint};
use crate::update;
use crate::win;
use accesskit::Role;
use nex_core::lang::t;
use nex_core::*;
use nex_telegram::{LoginIn, LoginOut};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::runtime::Handle;
use tokio::sync::mpsc::UnboundedSender;

pub const TB: f32 = 46.0;
pub const SW: f32 = 240.0;
const BAR: f32 = 54.0;
const LINE: f32 = 44.0;

#[derive(Clone, PartialEq, Debug)]
pub enum Act {
    Nothing,
    // On macOS these buttons belong to the system.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Min,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Max,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Close,
    Nav(View),
    Back,
    Item(usize),
    Check(usize),
    Blank,
    Scroll,
    Focus(Field),
    ClearSearch,
    SortMenu,
    Sort(SortBy),
    Grid,
    NewMenu,
    UploadFiles,
    UploadFolder,
    NewFolder,
    Open,
    Download(bool),
    /// `true`: the picture itself instead of the file.
    Copy(bool),
    Star(bool),
    Trash,
    Restore,
    PurgeAsk,
    Purge,
    EmptyAsk,
    Empty,
    Rename,
    MoveAsk,
    AlbumAsk,
    AlbumOut,
    Info,
    Unselect,
    NewAlbum,
    AlbumMenu(Id),
    AlbumRename(Id),
    AlbumDel(Id),
    Panel,
    Pause(Option<i64>),
    Resume(Option<i64>),
    Cancel(i64),
    ClearDone,
    Settings,
    Theme(u8),
    Lang(bool),
    BackupAdd,
    BackupDel(i64),
    BackupNow,
    Rebuild,
    KeyAsk,
    LogoutAsk,
    Logout,
    Sync,
    CloseModal,
    Ok,
    PickFolder(Id),
    PickAlbum(Id),
    CloseMenu,
    ViewerClose,
    ViewerStep(i32),
    ViewerOpen,
    ViewerPlay,
    ViewerArea,
    ViewerZoom(bool),
    ViewerSheet(usize),
    ViewerBar,
    CheckAsk,
    CheckFix,
    LoginPhone,
    LoginQr,
    LoginGo,
    Setup,
    EditApi,
    Demo,
    Web(&'static str),
    Undo(Vec<Op>),
    Reveal(PathBuf),
    AccountMenu,
    Switch(i64),
    AddAccount,
    LoginCancel,
    Tray(bool),
    Autostart(bool),
    AutoUpdate(bool),
    UpdateCheck,
    UpdateInstall,
    UpdatePage,
    Shares,
    ShareAsk,
    ShareAlbumAsk(Id),
    ShareKind(bool),
    ShareFull(bool),
    ShareDays(u32),
    ShareApprove(bool),
    ShareCopy(Id),
    ShareStopAsk(Id),
    ShareStop(Id),
    ShareRetry(Id),
    ShareOpenAsk,
    ShareEnter(Id),
    ShareExit,
    ShareSave,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field {
    None,
    Search,
    A,
    B,
}

/// Largest selection that is downloaded for the clipboard; the cache keeps twice as much.
const COPY_LIMIT: u64 = 1 << 30;

/// Files on their way to the clipboard, one after the other.
struct Copying {
    now: Id,
    left: std::collections::VecDeque<(Id, String, u64)>,
    paths: Vec<PathBuf>,
    picture: bool,
}

pub enum Screen {
    Boot(String),
    Setup,
    Login(Step),
    Main,
}
#[derive(Clone, PartialEq)]
pub enum Step {
    Qr(Option<String>),
    Phone,
    Code,
    Password(String),
}

pub enum Modal {
    NewFolder,
    Rename(Id),
    NewAlbum(Vec<Id>),
    RenameAlbum(Id),
    Confirm { title: String, body: String, yes: String, act: Act },
    Move { ids: Vec<Id>, rows: Vec<(Id, String, usize)>, pick: Id },
    Album(Vec<Id>),
    Key { create: bool, err: String },
    Settings,
    Info(Item, String),
    /// Comparing a folder on this PC with the library, and the result.
    Check(Box<nex_core::Check>),
    /// Settings of a new share.
    Share { ids: Vec<Id>, opts: ShareOpts },
    /// Its link.
    Shared(Id),
    OpenLink,
    SharePass { link: String, wrong: bool },
}

pub struct MenuItem {
    pub icon: char,
    pub label: String,
    pub act: Act,
    pub danger: bool,
}
pub struct Menu {
    pub x: f32,
    pub y: f32,
    pub items: Vec<Option<MenuItem>>,
}
pub fn mi(icon: char, label: &str, act: Act) -> Option<MenuItem> {
    Some(MenuItem { icon, label: label.into(), act, danger: false })
}
pub fn md(icon: char, label: &str, act: Act) -> Option<MenuItem> {
    Some(MenuItem { icon, label: label.into(), act, danger: true })
}

pub struct Viewer {
    pub item: Item,
    pub bmp: Option<Bmp>,
    pub doc: Option<DocView>,
    pub err: Option<String>,
    /// The original is on screen, not a smaller copy.
    pub full: bool,
    pub prog: (u64, u64),
    /// Seconds until Telegram lets the download go on.
    pub wait: i64,
    pub zoom: f32,
    pub pan: (f32, f32),
}

struct Toast {
    ok: bool,
    text: String,
    until: Instant,
    act: Option<(String, Act)>,
}

/// Opens in the viewer rather than in another program.
fn shown(it: &Item) -> bool {
    matches!(it.cat, Cat::Video | Cat::Audio) || crate::doc::supported(it)
}

pub enum Thumb {
    Wait,
    No,
    Yes(Bmp),
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Line,
    Chip,
    Card,
    Photo,
}
enum RowK {
    Head(String),
    Cells { a: usize, b: usize, cols: usize, k: Kind },
}
struct Row {
    y: f32,
    h: f32,
    k: RowK,
}

#[derive(Clone, PartialEq)]
enum Drag {
    None,
    /// Pressed, not yet known whether it is a click or a drag.
    Press { act: Act, was_sel: bool },
    Items,
    Band { x: f32, y: f32 },
    Bar { grab: f32 },
    Pan { px: f32, py: f32 },
    /// Scrollbar of the open document.
    DocBar { grab: f32 },
    Text(Field),
}

struct Hit {
    q: R,
    act: Act,
}

/// One account. All of them keep syncing, transferring and backing up; [`Ui`] mirrors the one on screen.
pub struct Slot {
    pub acc: Saved,
    pub engine: Option<Arc<Engine>>,
    pub transfers: TransferList,
    sync: (bool, Option<String>),
    key_missing: bool,
    /// `None` until the first transfer list. `Some(true)`: files were left paused last time and the user has not been told.
    leftover: Option<bool>,
    pub shares: Vec<ShareInfo>,
}
impl Slot {
    fn new(acc: Saved) -> Self {
        Slot { acc, engine: None, transfers: TransferList::default(), sync: (false, None), key_missing: false, leftover: None, shares: vec![] }
    }
}

/// A share the user has entered. It keeps running in the background, so that its downloads finish.
pub struct Guest {
    pub who: Who,
    pub share: Id,
    pub acc: i64,
    pub name: String,
    pub engine: Arc<Engine>,
    pub transfers: TransferList,
}
/// Senders of guests are far below the tickets of sign-ins.
const GUESTS: Who = -1 << 40;

pub struct Ui {
    pub hwnd: win::Win,
    pub g: Gfx,
    pub th: Theme,
    pub cfg: Config,
    pub rt: Handle,
    pub post: Post,
    pub screen: Screen,
    pub login: Option<UnboundedSender<LoginIn>>,
    pub login_err: String,
    pub busy: bool,
    pub slots: Vec<Slot>,
    /// Ticket of the sign-in in progress; messages from cancelled ones are told apart by it.
    ticket: Who,
    /// The library on screen: the account's own, or a share it has entered.
    pub engine: Option<Arc<Engine>>,
    pub acc: Option<Saved>,
    pub guests: Vec<Guest>,
    pub guest: Option<Who>,
    /// The list of shares is on screen instead of files.
    pub sharing: bool,
    pub share_scroll: f32,
    pub demo: bool,
    /// Accounts the user asked to sign out of, as opposed to sessions revoked from elsewhere.
    leaving: HashSet<i64>,
    pub update: update::State,
    next_check: Instant,
    pub start_files: Vec<PathBuf>,

    pub view: View,
    back: Vec<(View, f32)>,
    pub items: Arc<Vec<Item>>,
    crumbs: Vec<(Id, String)>,
    seq: u64,
    sort: SortBy,
    desc: bool,
    pub sel: HashSet<Id>,
    cur: Option<usize>,
    anchor: usize,
    rows: Vec<Row>,
    rows_key: (usize, u32, bool, u64),
    scroll: f32,
    scroll_to: f32,
    height: f32,
    side_scroll: f32,
    pub albums: Vec<Album>,
    pub stats: Stats,
    pub backups: Vec<Backup>,
    pub encrypted: bool,
    key_missing: bool,
    pub transfers: TransferList,
    panel: bool,
    panel_scroll: f32,
    sync: (bool, Option<String>),

    pub modal: Option<Modal>,
    pub modal_scroll: f32,
    pub menu: Option<Menu>,
    pub viewer: Option<Viewer>,
    /// Files whose small copies still have to be made and uploaded.
    copies: u32,
    opening: Option<(Id, String, u64, u64)>,
    copying: Option<Copying>,
    toasts: Vec<Toast>,
    pub search: Edit,
    pub fa: Edit,
    pub fb: Edit,
    pub focus: Field,
    blink: Instant,

    thumbs: HashMap<Id, (Thumb, u64)>,
    frame: u64,
    epoch: u32,

    pub w: f32,
    pub h: f32,
    pub m: (f32, f32),
    down: (f32, f32),
    drag: Drag,
    pub shell_drop: bool,
    hits: Vec<Hit>,
    level: u8,
    clip: Option<R>,
    tip: Option<(R, String)>,
    tip_at: (R, Instant),
    pub anim: bool,
    /// Controls in the top layer, in Tab order, also read by screen readers.
    pub stops: Vec<Stop>,
    /// Text in the top layer, for screen readers.
    pub says: Vec<(R, String)>,
    /// Control reached with Tab. `None` while the file list or a text field has the keyboard.
    pub kf: Option<Act>,
    pub settings_h: f32,
}

impl Ui {
    pub fn new(hwnd: win::Win, dpi: f32, rt: Handle, demo: bool, start_files: Vec<PathBuf>) -> Made<Self> {
        let mut cfg = Config::load();
        cfg.wipe();
        nex_core::lang::set_english(cfg.english.unwrap_or_else(win::default_english));
        let (sort, desc) = cfg.sort.and_then(|(i, d)| Some((*SortBy::ALL.get(i)?, d))).unwrap_or((SortBy::Date, true));
        let mut search = Edit::new("");
        search.icon = Some('\u{E721}');
        let mut ui = Ui {
            g: Gfx::new(hwnd, dpi)?,
            hwnd,
            th: theme::DARK,
            rt,
            post: Post::new(hwnd),
            screen: Screen::Boot(String::new()),
            login: None,
            login_err: String::new(),
            busy: false,
            slots: vec![],
            ticket: -1,
            engine: None,
            acc: None,
            guests: vec![],
            guest: None,
            sharing: false,
            share_scroll: 0.0,
            demo,
            leaving: HashSet::new(),
            update: update::State::Idle,
            next_check: Instant::now() + Duration::from_secs(15),
            start_files,
            view: View::Folder(String::new()),
            back: vec![],
            items: Default::default(),
            crumbs: vec![],
            seq: 0,
            sort,
            desc,
            sel: HashSet::new(),
            cur: None,
            anchor: 0,
            rows: vec![],
            rows_key: (0, 0, false, 0),
            scroll: 0.0,
            scroll_to: 0.0,
            height: 0.0,
            side_scroll: 0.0,
            albums: vec![],
            stats: Stats::default(),
            backups: vec![],
            encrypted: false,
            key_missing: false,
            transfers: TransferList::default(),
            panel: false,
            panel_scroll: 0.0,
            sync: (false, None),
            modal: None,
            modal_scroll: 0.0,
            menu: None,
            viewer: None,
            copies: 0,
            opening: None,
            copying: None,
            toasts: vec![],
            search,
            fa: Edit::default(),
            fb: Edit::default(),
            focus: Field::None,
            blink: Instant::now(),
            thumbs: HashMap::new(),
            frame: 0,
            epoch: 0,
            w: 0.0,
            h: 0.0,
            m: (-1.0, -1.0),
            down: (0.0, 0.0),
            drag: Drag::None,
            shell_drop: false,
            hits: vec![],
            level: 0,
            clip: None,
            tip: None,
            tip_at: (R::default(), Instant::now()),
            anim: false,
            stops: vec![],
            says: vec![],
            kf: None,
            settings_h: 900.0,
            cfg,
        };
        ui.retheme();
        ui.start();
        Ok(ui)
    }

    pub fn retheme(&mut self) {
        let dark = match self.cfg.theme {
            0 => win::system_dark(),
            v => v == 2,
        };
        self.th = if dark { theme::DARK } else { theme::LIGHT };
        win::dark_frame(self.hwnd, dark);
    }

    /// Opens every known account, or the sign-in screen if there is none.
    fn start(&mut self) {
        if self.demo {
            self.screen = Screen::Boot(String::new());
            account::start_demo(&self.rt, self.post.of(DEMO));
            return;
        }
        // Without its session file an account has to sign in again; its local data is kept for that.
        self.cfg.accounts.retain(|a| account::session_of(a.id).exists());
        let Some(creds) = self.cfg.creds().filter(|_| !self.cfg.accounts.is_empty()) else { return self.connect() };
        self.screen = Screen::Boot(t("Đang kết nối Telegram…", "Connecting to Telegram…").into());
        for a in self.cfg.accounts.clone() {
            self.slots.push(Slot::new(a.clone()));
            account::start_known(&self.rt, self.post.clone(), creds.clone(), a);
        }
    }

    /// Shows the sign-in screen for a new account.
    pub fn connect(&mut self) {
        self.login = None;
        self.login_err.clear();
        self.busy = false;
        self.focus = Field::None;
        if self.demo {
            self.start();
        } else if let Some(creds) = self.cfg.creds() {
            self.ticket -= 1;
            self.screen = Screen::Boot(t("Đang kết nối Telegram…", "Connecting to Telegram…").into());
            let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
            self.login = Some(tx);
            let known = self.slots.iter().map(|s| s.acc.id).collect();
            account::start_login(&self.rt, self.post.of(self.ticket), creds, known, rx);
        } else {
            self.fa = Edit::new("api_id");
            self.fb = Edit::new("api_hash");
            self.screen = Screen::Setup;
        }
    }

    /// Puts an account on screen. The previous one keeps working in the background.
    pub fn activate(&mut self, id: i64) {
        let Some(s) = self.slots.iter().find(|s| s.acc.id == id && s.engine.is_some()) else { return };
        self.engine = s.engine.clone();
        self.acc = Some(s.acc.clone());
        self.guest = None;
        self.transfers = s.transfers.clone();
        self.sync = s.sync.clone();
        self.key_missing = s.key_missing;
        self.clean();
        self.send(Cmd::Refresh);
        if self.cfg.current != id {
            self.cfg.current = id;
            self.cfg.save();
        }
        if self.key_missing {
            self.ask_key(false);
        }
        self.show_leftover();
        let f = std::mem::take(&mut self.start_files);
        self.upload(f, String::new());
    }
    /// Puts a share on screen, starting it if necessary.
    fn enter(&mut self, share: Id) {
        let Some(acc) = self.acc.as_ref().map(|a| a.id) else { return };
        let Some(s) = self.slots.iter().find(|s| s.acc.id == acc) else { return };
        let name = s.engine.as_ref().and_then(|e| e.inner.store.share(&share).ok().flatten()).map_or(String::new(), |s| s.name);
        if !self.guests.iter().any(|g| g.share == share && g.acc == acc) {
            let who = self.guests.iter().map(|g| g.who).min().unwrap_or(GUESTS) - 1;
            let Some(main) = &s.engine else { return };
            match account::guest(main, &self.post, who, &share) {
                Ok(engine) => self.guests.push(Guest { who, share: share.clone(), acc, name: String::new(), engine, transfers: Default::default() }),
                Err(e) => return self.toast(false, &e.to_string(), None),
            }
        }
        let Some(g) = self.guests.iter_mut().find(|g| g.share == share && g.acc == acc) else { return };
        g.name = name;
        self.engine = Some(g.engine.clone());
        self.guest = Some(g.who);
        self.transfers = g.transfers.clone();
        self.sync = (false, None);
        self.key_missing = false;
        self.clean();
        self.send(Cmd::Refresh);
        self.send(Cmd::Sync);
    }
    /// Shares of the account on screen.
    pub fn shares(&self) -> &[ShareInfo] {
        let id = self.acc.as_ref().map(|a| a.id);
        self.slots.iter().find(|s| Some(s.acc.id) == id).map_or(&[], |s| &s.shares)
    }
    /// The account's own engine, also while a share is on screen.
    pub fn home(&self) -> Option<Arc<Engine>> {
        let id = self.acc.as_ref().map(|a| a.id);
        self.slots.iter().find(|s| Some(s.acc.id) == id)?.engine.clone()
    }

    /// Starts over with an empty screen for another library.
    fn clean(&mut self) {
        self.login = None;
        self.busy = false;
        self.panel = false;
        self.focus = Field::None;
        self.kf = None;
        self.modal = None;
        self.menu = None;
        self.viewer = None;
        self.opening = None;
        self.copying = None;
        self.thumbs.clear();
        self.back.clear();
        self.albums.clear();
        self.backups.clear();
        self.stats = Stats::default();
        self.search.set("");
        self.screen = Screen::Main;
        self.set_view(View::Folder(String::new()), 0.0);
    }
    /// Opens the transfer panel once when the app starts with files that were paused before it was closed.
    fn show_leftover(&mut self) {
        let Some(id) = self.acc.as_ref().map(|a| a.id) else { return };
        if let Some(s) = self.slots.iter_mut().find(|s| s.acc.id == id)
            && s.leftover == Some(true)
        {
            s.leftover = Some(false);
            self.panel = true;
        }
    }
    fn is_active(&self, who: Who) -> bool {
        self.guest.or(self.acc.as_ref().map(|a| a.id)) == Some(who)
    }
    fn is_account(&self, id: i64) -> bool {
        self.acc.as_ref().is_some_and(|a| a.id == id)
    }
    /// Another account can be shown, so signing in may be cancelled.
    pub fn can_return(&self) -> bool {
        self.slots.iter().any(|s| s.engine.is_some())
    }

    /// Files handed over by a second launch of the app or by "Send to".
    pub fn receive(&mut self, f: Vec<PathBuf>) {
        match self.home() {
            Some(e) if f.is_empty() => drop(e),
            Some(e) => e.send(Cmd::Upload { paths: f, parent: String::new() }),
            None => self.start_files.extend(f),
        }
    }
    pub fn send_all(&self, c: Cmd) {
        for e in self.slots.iter().filter_map(|s| s.engine.as_ref()) {
            e.send(c.clone())
        }
    }
    /// (files waiting or moving, files paused) over all accounts.
    pub fn load(&self) -> (usize, usize) {
        let all = || self.slots.iter().map(|s| &s.transfers).chain(self.guests.iter().map(|g| &g.transfers));
        let sum = |f: fn(&TransferList) -> usize| all().map(f).sum();
        (sum(|l| (l.active + l.queued) as usize), sum(|l| l.paused as usize))
    }

    /// Called several times a second while the app runs, even when the window is hidden.
    pub fn tick(&mut self) {
        let on = self.cfg.updates.unwrap_or(true) && (!self.demo || std::env::var_os("NEXDRIVE_UPDATE_URL").is_some());
        if on && Instant::now() >= self.next_check && !matches!(self.update, update::State::Ready(_) | update::State::Loading(..)) {
            self.check_updates();
        }
    }
    fn check_updates(&mut self) {
        self.next_check = Instant::now() + Duration::from_secs(6 * 3600);
        self.update = update::State::Checking;
        update::check(self.post.clone());
    }

    pub fn send(&self, c: Cmd) {
        if let Some(e) = &self.engine {
            e.send(c)
        }
    }
    pub fn ops(&self, o: Vec<Op>) {
        self.send(Cmd::Do(o))
    }
    pub fn toast(&mut self, ok: bool, text: &str, act: Option<(String, Act)>) {
        self.toasts.retain(|x| x.text != text);
        self.toasts.push(Toast { ok, text: text.into(), until: Instant::now() + Duration::from_secs(3), act });
        if self.toasts.len() > 3 {
            self.toasts.remove(0);
        }
    }

    // ---- events from the core ----

    pub fn pump(&mut self) {
        for (who, m) in self.post.take() {
            let here = self.is_active(who);
            match m {
                Msg::Update(u) => {
                    if let update::State::Ready(f) = &u
                        && !win::visible(self.hwnd)
                    {
                        let v = format!("NexDrive {} {}", f.version, t("đã sẵn sàng", "is ready"));
                        win::notify(self.hwnd, &v, t("Mở NexDrive rồi bấm Cập nhật.", "Open NexDrive and click Update."));
                    }
                    self.update = u;
                }
                Msg::Connecting if who == self.ticket => {
                    self.screen = Screen::Boot(t("Đang chuẩn bị kho của bạn…", "Preparing your vault…").into())
                }
                Msg::Failed(e) if who == self.ticket || self.engine.is_none() => {
                    self.busy = false;
                    self.screen = Screen::Boot(e)
                }
                Msg::Login(o) if who == self.ticket => self.on_login(o),
                Msg::Connecting | Msg::Failed(_) | Msg::Login(_) => {}
                Msg::Same(id) => {
                    self.activate(id);
                    self.toast(true, t("Tài khoản này đã có trong app", "This account is already in the app"), None);
                }
                Msg::Ready(e, a) => {
                    let id = a.id;
                    if !self.slots.iter().any(|s| s.acc.id == id) {
                        self.slots.push(Slot::new(a.clone()));
                        if id != DEMO {
                            self.cfg.accounts.retain(|x| x.id != id);
                            self.cfg.accounts.push(a);
                            self.cfg.wipe.retain(|w| *w != id);
                            self.cfg.save();
                        }
                    }
                    if let Some(s) = self.slots.iter_mut().find(|s| s.acc.id == id) {
                        s.engine = Some(e);
                    }
                    let signed_in = who == self.ticket;
                    let known = self.slots.iter().any(|s| s.acc.id == self.cfg.current);
                    if signed_in || (self.engine.is_none() && (id == self.cfg.current || !known)) {
                        self.activate(id);
                    }
                }
                Msg::Thumb(..) | Msg::Preview(..) | Msg::Medium(..) | Msg::Page(..) if !here => {}
                Msg::Thumb(id, p) => {
                    let t = p.and_then(|p| self.g.bitmap(&p)).map_or(Thumb::No, Thumb::Yes);
                    self.thumbs.insert(id, (t, self.frame));
                }
                Msg::Medium(id, p) => {
                    if let Some(v) = self.viewer.as_mut().filter(|v| v.item.id == id && !v.full)
                        && let Some(b) = p.and_then(|p| self.g.bitmap(&p))
                    {
                        v.bmp = Some(b);
                    }
                }
                Msg::Preview(id, p) => {
                    if let Some(v) = self.viewer.as_mut().filter(|v| v.item.id == id) {
                        match p {
                            Ok(Doc::Image(p)) => {
                                if let Some(b) = self.g.bitmap(&p) {
                                    v.bmp = Some(b);
                                }
                                v.full = true;
                            }
                            Ok(d) => v.doc = Some(DocView::new(d)),
                            Err(e) => v.err = Some(e),
                        }
                    }
                }
                Msg::Page(id, n, w, px) => {
                    if let Some(d) = self.viewer.as_mut().filter(|v| v.item.id == id).and_then(|v| v.doc.as_mut()) {
                        d.page(&self.g, n, w, px);
                    }
                }
                Msg::Core(e) => {
                    if self.track(who, &e) && here {
                        self.on_core(e)
                    }
                }
            }
        }
        win::redraw(self.hwnd);
    }

    pub fn pump_if_any(&mut self) {
        if self.post.any() {
            self.pump();
        }
    }

    fn on_login(&mut self, o: LoginOut) {
        self.busy = false;
        match o {
            LoginOut::Qr(u) => {
                if !matches!(self.screen, Screen::Login(ref s) if !matches!(s, Step::Qr(_))) {
                    self.login_err.clear();
                    self.screen = Screen::Login(Step::Qr(Some(u)));
                }
            }
            LoginOut::NeedCode { .. } => {
                self.login_err.clear();
                self.fa = Edit::new(t("Mã đăng nhập", "Login code"));
                self.focus = Field::A;
                self.screen = Screen::Login(Step::Code);
            }
            LoginOut::NeedPassword(hint) => {
                self.login_err.clear();
                self.fa = Edit::new(t("Mật khẩu", "Password")).secret();
                self.focus = Field::A;
                self.screen = Screen::Login(Step::Password(hint));
            }
            LoginOut::Error(e) => {
                if matches!(self.screen, Screen::Boot(_)) {
                    self.screen = Screen::Login(Step::Qr(None));
                }
                self.login_err = e
            }
        }
    }

    /// Keeps the state of every account up to date, on screen or not. `false` if the event is fully handled.
    fn track(&mut self, who: Who, e: &Event) -> bool {
        let here = self.is_active(who);
        let many = self.slots.len() > 1;
        let hidden = !win::visible(self.hwnd);
        if let Some(g) = self.guests.iter_mut().find(|g| g.who == who) {
            if let Event::Transfers(l) = e {
                let was = g.transfers.active + g.transfers.queued;
                g.transfers = l.clone();
                if was > 0 && l.active + l.queued == 0 && l.paused == 0 && !here {
                    let text = format!("{}: {}", g.name, if l.failed > 0 { t("có file lỗi", "some files failed") } else { t("đã tải xong", "download finished") });
                    self.toast(l.failed == 0, &text, None);
                }
                win::tray_tip(self.hwnd, self.load());
            }
            return !matches!(e, Event::LoggedOut);
        }
        let Some(s) = self.slots.iter_mut().find(|s| s.acc.id == who) else { return false };
        let name = s.acc.name.clone();
        match e {
            Event::Transfers(l) => {
                let was = s.transfers.active + s.transfers.queued;
                s.transfers = l.clone();
                s.leftover.get_or_insert(was == 0 && l.active + l.queued == 0 && l.paused > 0);
                if was > 0 && l.active + l.queued == 0 && l.paused == 0 {
                    let title = if many { format!("NexDrive · {name}") } else { "NexDrive".into() };
                    let text = if l.failed > 0 {
                        format!("{} {}", l.failed, t("file lỗi, mở app để thử lại", "failed, open the app to retry"))
                    } else {
                        t("Đã truyền xong mọi file", "All transfers finished").into()
                    };
                    if hidden {
                        win::notify(self.hwnd, &title, &text);
                    } else if !here {
                        self.toast(l.failed == 0, &format!("{name}: {text}"), None);
                    }
                }
                win::tray_tip(self.hwnd, self.load());
            }
            Event::Sync { busy, error } => s.sync = (*busy, error.clone().or(if *busy { s.sync.1.take() } else { None })),
            Event::NeedKey(_) => {
                s.key_missing = true;
                s.sync = (false, Some(t("Kho đang khoá", "Vault locked").into()));
            }
            Event::KeyReady => s.key_missing = false,
            Event::Shares(v) => s.shares = v.clone(),
            Event::Toast { ok: false, text } if !here => self.toast(false, &format!("{name}: {text}"), None),
            Event::LoggedOut => {
                self.logged_out(who);
                return false;
            }
            _ => {}
        }
        true
    }

    fn logged_out(&mut self, id: i64) {
        let here = self.is_account(id);
        let asked = self.leaving.remove(&id);
        let name = self.slots.iter().find(|s| s.acc.id == id).map_or(String::new(), |s| s.acc.name.clone());
        // Dropping the last handle stops the engine and closes its database.
        self.slots.retain(|s| s.acc.id != id);
        self.guests.retain(|g| g.acc != id);
        if here {
            self.guest = None;
            self.engine = None;
            self.acc = None;
        }
        if id == DEMO {
            self.demo = false;
        } else {
            self.cfg.accounts.retain(|a| a.id != id);
            if asked {
                self.cfg.wipe.push(id);
            } else {
                let _ = std::fs::remove_file(account::session_of(id));
            }
            self.cfg.save();
            self.cfg.wipe();
        }
        if !here {
            return self.toast(false, &format!("{name}: {}", t("đã đăng xuất", "signed out")), None);
        }
        self.items = Default::default();
        self.sel.clear();
        self.thumbs.clear();
        self.back.clear();
        self.view = View::Folder(String::new());
        self.viewer = None;
        self.modal = None;
        match self.slots.iter().find(|s| s.engine.is_some()).map(|s| s.acc.id) {
            Some(next) => self.activate(next),
            None => self.connect(),
        }
        if !asked && id != DEMO {
            self.toast(false, &format!("{name}: {}", t("phiên đăng nhập đã hết hạn", "session expired")), None);
        }
    }

    fn on_core(&mut self, e: Event) {
        match e {
            Event::List { seq, items, crumbs } => {
                if seq == self.seq {
                    let cur = self.cur.and_then(|i| self.items.get(i)).map(|i| i.id.clone());
                    self.items = items;
                    self.crumbs = crumbs;
                    let live: HashSet<&Id> = self.items.iter().map(|i| &i.id).collect();
                    self.sel.retain(|s| live.contains(s));
                    self.cur = cur.and_then(|c| self.items.iter().position(|i| i.id == c));
                    self.rows_key.0 = 0;
                }
            }
            Event::Changed => self.reload(),
            Event::Side { albums, stats, backups, encrypted, copies_left } => {
                self.copies = copies_left;
                self.albums = albums;
                self.stats = stats;
                self.backups = backups;
                self.encrypted = encrypted;
            }
            Event::Transfers(l) => {
                let was = self.transfers.active + self.transfers.queued;
                if was == 0 && l.active + l.queued > 0 {
                    self.panel = true;
                }
                if was > 0 && l.active + l.queued == 0 && l.failed + l.paused == 0 {
                    self.panel = false;
                    self.toast(true, t("Đã truyền xong mọi file", "All transfers finished"), None);
                }
                self.transfers = l;
                self.show_leftover();
            }
            Event::Folders(f) => {
                if let Some(Modal::Move { ids, rows, .. }) = &mut self.modal {
                    // A folder cannot be moved into itself or one of its descendants.
                    let ids: HashSet<&Id> = ids.iter().collect();
                    let mut kids: HashMap<&str, Vec<&Item>> = HashMap::new();
                    let known: HashSet<&str> = f.iter().map(|i| i.id.as_str()).collect();
                    for i in &f {
                        let p = if known.contains(i.parent.as_str()) { i.parent.as_str() } else { "" };
                        kids.entry(p).or_default().push(i);
                    }
                    let mut out = vec![(String::new(), t("Tất cả file", "All files").to_string(), 0)];
                    let mut st: Vec<(&Item, usize)> = kids.get("").into_iter().flatten().rev().map(|i| (*i, 1)).collect();
                    while let Some((i, d)) = st.pop() {
                        if ids.contains(&i.id) || d > 64 {
                            continue;
                        }
                        out.push((i.id.clone(), i.name.clone(), d));
                        st.extend(kids.get(i.id.as_str()).into_iter().flatten().rev().map(|k| (*k, d + 1)));
                    }
                    *rows = out;
                }
            }
            Event::Ready { id, purpose: Purpose::Copy, path } => self.copy_next(id, path),
            Event::Ready { id, path, .. } => {
                self.opening = None;
                match path {
                    Ok(p) => win::open_file(self.hwnd, &p),
                    Err(e) => {
                        let _ = id;
                        self.toast(false, &e, None)
                    }
                }
            }
            Event::Progress { id, done, total, wait } => {
                if let Some(v) = self.viewer.as_mut().filter(|v| v.item.id == id) {
                    v.prog = (done, total);
                    v.wait = wait;
                }
                if let Some(o) = self.opening.as_mut().filter(|o| o.0 == id) {
                    (o.2, o.3) = (done, total);
                }
            }
            Event::StreamUrl(u) => win::shell_open(self.hwnd, &u),
            Event::Sync { busy, error } => self.sync = (busy, error.or(if busy { self.sync.1.take() } else { None })),
            Event::NeedKey(wrong) => {
                let first = !self.key_missing;
                self.key_missing = true;
                self.sync = (false, Some(t("Kho đang khoá", "Vault locked").into()));
                if first || wrong {
                    self.ask_key(false);
                    if let Some(Modal::Key { err, .. }) = self.modal.as_mut().filter(|_| wrong) {
                        *err = t("Mật khẩu không đúng", "Wrong password").into();
                    }
                }
            }
            Event::KeyReady => {
                self.key_missing = false;
                self.busy = false;
                if matches!(self.modal, Some(Modal::Key { .. })) {
                    self.modal = None;
                }
            }
            Event::Shared(s) => {
                self.busy = false;
                self.modal = Some(Modal::Shared(s.id));
                self.focus = Field::None;
            }
            Event::SharePass { link, wrong } => {
                self.busy = false;
                self.fa = Edit::new(t("Mật khẩu của link", "Password of the link")).secret();
                self.focus = Field::A;
                self.modal = Some(Modal::SharePass { link, wrong });
            }
            Event::ShareOpened(id) => self.enter(id),
            Event::Toast { ok, text } => {
                self.busy = false;
                if ok && matches!(self.modal, Some(Modal::OpenLink | Modal::SharePass { .. })) {
                    self.modal = None;
                }
                self.toast(ok, &text, None)
            }
            Event::Thumbs => self.thumbs.retain(|_, t| !matches!(t.0, Thumb::No)),
            Event::Check(c) => {
                if let Some(Modal::Check(m)) = &mut self.modal
                    && (&m.folder, &m.path) == (&c.folder, &c.path)
                {
                    **m = c;
                }
            }
            Event::Thumb { .. } | Event::Medium { .. } | Event::Saved(_) | Event::Shares(_) | Event::LoggedOut => {}
        }
    }

    fn ask_key(&mut self, create: bool) {
        self.fa = Edit::new(t("Mật khẩu kho", "Vault password")).secret();
        self.fb = Edit::new(t("Nhập lại mật khẩu", "Repeat password")).secret();
        self.focus = Field::A;
        self.modal = Some(Modal::Key { create, err: String::new() });
    }

    pub fn reload(&mut self) {
        self.seq += 1;
        if self.sharing {
            return; // no files behind the list, so no key can reach them
        }
        self.send(Cmd::List { seq: self.seq, view: self.view.clone(), sort: self.sort, desc: self.desc });
    }

    fn go(&mut self, v: View) {
        if v == self.view && !self.sharing {
            return;
        }
        if !matches!(self.view, View::Search(_)) {
            self.back.push((self.view.clone(), self.scroll));
        }
        if !matches!(v, View::Search(_)) {
            self.search.set("");
        }
        self.set_view(v, 0.0);
    }
    pub fn set_view(&mut self, v: View, y: f32) {
        self.view = v;
        self.sharing = false;
        self.sel.clear();
        self.cur = None;
        self.anchor = 0;
        self.items = Default::default();
        self.crumbs.clear();
        (self.scroll, self.scroll_to) = (y, y);
        self.reload();
    }
    fn searched(&mut self) {
        let q = self.search.get();
        if q.trim().is_empty() {
            if matches!(self.view, View::Search(_)) {
                let (v, y) = self.back.pop().unwrap_or((View::Folder(String::new()), 0.0));
                self.set_view(v, y);
            }
        } else {
            self.go(View::Search(q));
        }
    }
    /// The folder being viewed, or the root when another view is active.
    pub fn here(&self) -> Id {
        if let View::Folder(f) = &self.view { f.clone() } else { String::new() }
    }

    pub fn targets(&self) -> Vec<Id> {
        if let Some(v) = &self.viewer {
            return vec![v.item.id.clone()];
        }
        self.items.iter().filter(|i| self.sel.contains(&i.id)).map(|i| i.id.clone()).collect()
    }

    // ---- actions ----

    pub fn act(&mut self, a: Act) {
        if !matches!(a, Act::Focus(_) | Act::Nothing) && self.menu.is_some() {
            self.menu = None;
        }
        let ids = self.targets();
        if self.guest.is_some() {
            match a {
                // A share can be looked at, but not changed.
                Act::Star(_) | Act::Trash | Act::Rename | Act::MoveAsk | Act::AlbumAsk | Act::NewFolder | Act::NewAlbum | Act::UploadFiles | Act::UploadFolder | Act::CheckAsk | Act::ShareAsk => return,
                Act::Settings | Act::AccountMenu | Act::KeyAsk | Act::LogoutAsk => self.act(Act::ShareExit),
                _ => {}
            }
        }
        match a {
            Act::Shares | Act::ShareAsk | Act::ShareAlbumAsk(_) | Act::ShareKind(_) | Act::ShareFull(_) | Act::ShareDays(_) | Act::ShareApprove(_) | Act::ShareCopy(_)
            | Act::ShareStopAsk(_) | Act::ShareStop(_) | Act::ShareRetry(_) | Act::ShareOpenAsk | Act::ShareEnter(_) | Act::ShareExit | Act::ShareSave => self.share_act(a, ids),
            Act::Nothing | Act::Scroll | Act::Item(_) | Act::Blank | Act::ViewerArea | Act::ViewerBar | Act::CloseMenu => {}
            Act::Min => win::show(self.hwnd, win::Show::Min),
            Act::Max => win::show(self.hwnd, win::Show::Toggle),
            Act::Close => win::close(self.hwnd),
            Act::Nav(v) => self.go(v),
            Act::Back => {
                if let Some((v, y)) = self.back.pop() {
                    self.search.set("");
                    self.set_view(v, y);
                }
            }
            Act::Check(i) => {
                if let Some(it) = self.items.get(i)
                    && !self.sel.remove(&it.id)
                {
                    self.sel.insert(it.id.clone());
                }
                self.cur = Some(i);
                self.anchor = i;
            }
            Act::Focus(f) => {
                self.focus = f;
                self.blink = Instant::now();
            }
            Act::ClearSearch => {
                self.search.set("");
                self.searched();
            }
            Act::SortMenu => {
                let mk = |s: SortBy, l: &str| mi(if self.sort == s { '\u{E73E}' } else { ' ' }, l, Act::Sort(s));
                let items = vec![
                    mk(SortBy::Name, t("Tên", "Name")),
                    mk(SortBy::Date, t("Ngày tải lên", "Date uploaded")),
                    mk(SortBy::Modified, t("Ngày sửa file", "Date modified")),
                    mk(SortBy::Size, t("Dung lượng", "Size")),
                    mk(SortBy::Kind, t("Loại", "Type")),
                ];
                self.menu = Some(Menu { x: self.w - 260.0, y: TB + BAR - 6.0, items });
            }
            Act::Sort(s) => {
                self.desc = if self.sort == s { !self.desc } else { s.starts_desc() };
                self.sort = s;
                self.cfg.sort = SortBy::ALL.iter().position(|x| *x == s).map(|i| (i, self.desc));
                self.cfg.save();
                self.reload();
            }
            Act::Grid => {
                self.cfg.list = !self.cfg.list;
                self.cfg.save();
            }
            // Nothing can be added to somebody else's share.
            Act::NewMenu if self.guest.is_some() => {
                self.menu = Some(Menu { x: 14.0, y: TB + 56.0, items: vec![mi(UPLOAD, t("Lưu vào kho của tôi", "Save to my library"), Act::ShareSave)] });
            }
            Act::NewMenu => {
                self.menu = Some(Menu {
                    x: 14.0,
                    y: TB + 56.0,
                    items: vec![
                        mi(UPLOAD, t("Tải file lên", "Upload files"), Act::UploadFiles),
                        mi('\u{E8B7}', t("Tải thư mục lên", "Upload folder"), Act::UploadFolder),
                        None,
                        mi('\u{E8F4}', t("Thư mục mới", "New folder"), Act::NewFolder),
                        mi('\u{E93C}', t("Bộ sưu tập mới", "New collection"), Act::NewAlbum),
                    ],
                })
            }
            Act::UploadFiles => {
                let p = win::pick(self.hwnd, false);
                self.upload(p, self.here());
            }
            Act::UploadFolder => {
                let p = win::pick(self.hwnd, true);
                self.upload(p, self.here());
            }
            Act::NewFolder => self.prompt(Modal::NewFolder, t("Tên thư mục", "Folder name"), ""),
            Act::NewAlbum => {
                let ids = if let Some(Modal::Album(v)) = self.modal.take() { v } else { vec![] };
                self.prompt(Modal::NewAlbum(ids), t("Tên bộ sưu tập", "Collection name"), "")
            }
            Act::AlbumRename(id) => {
                let n = self.albums.iter().find(|a| a.id == id).map_or(String::new(), |a| a.name.clone());
                self.prompt(Modal::RenameAlbum(id), t("Tên bộ sưu tập", "Collection name"), &n)
            }
            Act::AlbumDel(id) => {
                if self.view == View::Album(id.clone()) {
                    self.go(View::Folder(String::new()));
                }
                self.ops(vec![Op::AlbumDel { id }]);
                self.modal = None;
            }
            Act::AlbumMenu(id) => {
                let name = self.albums.iter().find(|a| a.id == id).map_or(String::new(), |a| a.name.clone());
                self.menu = Some(Menu {
                    x: self.m.0,
                    y: self.m.1,
                    items: vec![
                        mi(icons::SHARE, t("Chia sẻ…", "Share…"), Act::ShareAlbumAsk(id.clone())),
                        mi('\u{E8AC}', t("Đổi tên", "Rename"), Act::AlbumRename(id.clone())),
                        md('\u{E74D}', &format!("{} “{name}”", t("Xoá bộ sưu tập", "Delete collection")), Act::AlbumDel(id)),
                    ],
                })
            }
            Act::Open => {
                if let Some(i) = ids.first().and_then(|id| self.items.iter().position(|x| &x.id == id)) {
                    self.open(i)
                }
            }
            Act::Download(ask) => {
                let dir = if ask { win::pick(self.hwnd, true).pop() } else { win::downloads() };
                if let Some(dir) = dir.filter(|_| !ids.is_empty()) {
                    let l = t("Mở thư mục", "Open folder").to_string();
                    self.toast(true, t("Đã thêm vào hàng tải xuống", "Added to downloads"), Some((l, Act::Reveal(dir.clone()))));
                    self.send(Cmd::Download { ids, dir });
                }
            }
            Act::Reveal(p) => win::shell_open(self.hwnd, &p.to_string_lossy()),
            Act::Star(on) => {
                if let Some(v) = &mut self.viewer {
                    v.item.starred = on;
                }
                if !ids.is_empty() {
                    self.ops(vec![Op::Star { ids, on }])
                }
            }
            Act::Trash => {
                if !ids.is_empty() && self.view != View::Trash {
                    self.close_viewer();
                    let n = ids.len();
                    self.ops(vec![Op::Trash { ids: ids.clone(), ts: now() }]);
                    let s = format!("{} {n} {}", t("Đã chuyển", "Moved"), t("mục vào thùng rác", "item(s) to trash"));
                    self.toast(true, &s, Some((t("Hoàn tác", "Undo").into(), Act::Undo(vec![Op::Trash { ids, ts: 0 }]))));
                }
            }
            Act::Undo(o) => {
                self.toasts.clear();
                self.ops(o)
            }
            Act::Restore => self.ops(vec![Op::Trash { ids, ts: 0 }]),
            Act::PurgeAsk => {
                if !ids.is_empty() {
                    let n = ids.len();
                    self.confirm(
                        t("Xoá vĩnh viễn?", "Delete forever?"),
                        &format!("{n} {}", t("mục sẽ bị xoá khỏi Telegram và không lấy lại được.", "item(s) will be removed from Telegram for good.")),
                        t("Xoá vĩnh viễn", "Delete forever"),
                        Act::Purge,
                    )
                }
            }
            Act::Purge => {
                self.modal = None;
                self.ops(vec![Op::Purge { ids }])
            }
            Act::EmptyAsk => self.confirm(
                t("Dọn sạch thùng rác?", "Empty trash?"),
                t("Mọi thứ trong thùng rác sẽ bị xoá khỏi Telegram và không lấy lại được.", "Everything in the trash will be removed from Telegram for good."),
                t("Dọn sạch", "Empty trash"),
                Act::Empty,
            ),
            Act::Empty => {
                self.modal = None;
                self.send(Cmd::EmptyTrash)
            }
            Act::Rename => {
                if let [id] = &ids[..]
                    && let Some(it) = self.items.iter().find(|i| &i.id == id).cloned()
                {
                    self.prompt(Modal::Rename(it.id), t("Tên mới", "New name"), &it.name);
                    if it.cat != Cat::Folder {
                        self.fa.select_stem();
                    }
                }
            }
            Act::MoveAsk => {
                if !ids.is_empty() {
                    self.modal_scroll = 0.0;
                    self.modal = Some(Modal::Move { ids, rows: vec![], pick: String::new() });
                    self.send(Cmd::Folders);
                }
            }
            Act::PickFolder(id) => {
                if let Some(Modal::Move { pick, .. }) = &mut self.modal {
                    *pick = id;
                }
            }
            Act::AlbumAsk => {
                if !ids.is_empty() {
                    self.modal_scroll = 0.0;
                    self.modal = Some(Modal::Album(ids));
                }
            }
            Act::PickAlbum(id) => {
                if let Some(Modal::Album(ids)) = self.modal.take() {
                    self.ops(vec![Op::AlbumItems { id, ids, on: true }]);
                    self.toast(true, t("Đã thêm vào bộ sưu tập", "Added to collection"), None);
                }
            }
            Act::AlbumOut => {
                if let View::Album(id) = self.view.clone() {
                    self.ops(vec![Op::AlbumItems { id, ids, on: false }])
                }
            }
            Act::Info => {
                if let Some(it) = ids.first().and_then(|id| self.items.iter().find(|i| &i.id == id)).cloned() {
                    let e = self.engine.as_ref().map(|e| e.inner.store.crumbs(&it.parent).unwrap_or_default()).unwrap_or_default();
                    let mut p = vec![t("Tất cả file", "All files").to_string()];
                    p.extend(e.into_iter().map(|c| c.1));
                    self.modal = Some(Modal::Info(it, p.join(" › ")));
                }
            }
            Act::Copy(picture) => self.copy(ids, picture),
            Act::Unselect => self.sel.clear(),
            Act::Panel => self.panel = !self.panel,
            Act::Pause(i) => self.send(Cmd::Pause(i)),
            Act::Resume(i) => self.send(Cmd::Resume(i)),
            Act::Cancel(i) => self.send(Cmd::Cancel(i)),
            Act::ClearDone => self.send(Cmd::ClearDone),
            Act::Settings => {
                self.modal_scroll = 0.0;
                self.modal = Some(Modal::Settings)
            }
            Act::Theme(v) => {
                self.cfg.theme = v;
                self.cfg.save();
                self.retheme();
            }
            Act::Lang(en) => {
                self.cfg.english = Some(en);
                self.cfg.save();
                nex_core::lang::set_english(en);
                win::relabel(self.hwnd);
                self.rows_key.0 = 0;
            }
            Act::BackupAdd => {
                if let Some(p) = win::pick(self.hwnd, true).pop() {
                    self.send(Cmd::BackupAdd(p));
                }
            }
            Act::BackupDel(i) => self.send(Cmd::BackupDel(i)),
            Act::BackupNow => {
                self.send(Cmd::BackupNow);
                self.toast(true, t("Đang quét thư mục sao lưu", "Scanning backup folders"), None);
            }
            Act::Rebuild => {
                self.modal = None;
                self.send(Cmd::Rebuild);
                self.toast(true, t("Đang đọc lại từ Telegram…", "Reading back from Telegram…"), None);
            }
            Act::KeyAsk => self.ask_key(!self.encrypted),
            Act::LogoutAsk => self.confirm(
                t("Đăng xuất?", "Sign out?"),
                t(
                    "File vẫn nằm trên Telegram. Dữ liệu trên máy này, hàng đợi truyền và danh sách thư mục sao lưu sẽ bị xoá.",
                    own(
                        "Your files stay on Telegram. Local data, queued transfers and the backup folder list on this PC will be removed.",
                        "Your files stay on Telegram. Local data, queued transfers and the backup folder list on this Mac will be removed.",
                    ),
                ),
                t("Đăng xuất", "Sign out"),
                Act::Logout,
            ),
            Act::Logout => {
                self.modal = None;
                self.leaving.extend(self.acc.as_ref().map(|a| a.id));
                self.screen = Screen::Boot(t("Đang đăng xuất…", "Signing out…").into());
                self.send(Cmd::Logout);
            }
            Act::Sync => {
                if self.key_missing { self.ask_key(false) } else { self.send(Cmd::Sync) }
            }
            Act::CloseModal => {
                self.modal = None;
                self.focus = Field::None;
            }
            Act::Ok => self.submit(),
            Act::ViewerClose => self.close_viewer(),
            Act::ViewerStep(d) => self.step_viewer(d),
            Act::CheckAsk => {
                let Some(it) = ids.first().and_then(|id| self.items.iter().find(|i| &i.id == id && i.is_folder())).cloned() else { return };
                if let Some(path) = win::pick(self.hwnd, true).pop() {
                    self.modal_scroll = 0.0;
                    self.modal = Some(Modal::Check(Box::new(nex_core::Check { folder: it.id.clone(), path: path.clone(), ..Default::default() })));
                    self.send(Cmd::Check { folder: it.id, path });
                }
            }
            Act::CheckFix => {
                if let Some(Modal::Check(c)) = self.modal.take() {
                    self.send(Cmd::Complete(c));
                }
            }
            Act::ViewerZoom(more) => {
                if let Some(d) = self.viewer.as_mut().and_then(|v| v.doc.as_mut()) {
                    d.zoom_by(if more { 1.2 } else { 1.0 / 1.2 });
                }
            }
            Act::ViewerSheet(i) => {
                if let Some(d) = self.viewer.as_mut().and_then(|v| v.doc.as_mut()) {
                    d.set_sheet(i);
                }
            }
            Act::ViewerOpen => {
                if let Some(v) = &self.viewer {
                    self.opening = Some((v.item.id.clone(), v.item.name.clone(), 0, v.item.size));
                    self.send(Cmd::Fetch { id: v.item.id.clone(), purpose: Purpose::Open });
                }
            }
            Act::ViewerPlay => {
                if let Some(v) = &self.viewer {
                    self.send(Cmd::Stream(v.item.id.clone()));
                }
            }
            Act::LoginPhone => {
                self.login_err.clear();
                self.fa = Edit::new("+84 912 345 678");
                self.focus = Field::A;
                self.screen = Screen::Login(Step::Phone);
            }
            Act::LoginQr => {
                self.login_err.clear();
                self.screen = Screen::Login(Step::Qr(None));
                self.tell(LoginIn::Qr);
            }
            Act::LoginGo => {
                let v = self.fa.get();
                if v.trim().is_empty() || self.busy {
                    return;
                }
                let Screen::Login(s) = &self.screen else { return };
                let m = match s {
                    Step::Phone => LoginIn::Phone(v),
                    Step::Code => LoginIn::Code(v),
                    Step::Password(_) => LoginIn::Password(v),
                    Step::Qr(_) => return,
                };
                self.login_err.clear();
                self.busy = true;
                self.tell(m);
            }
            Act::Setup => {
                let (id, h) = (self.fa.get().trim().parse().unwrap_or(0), self.fb.get().trim().to_string());
                if id == 0 || h.len() != 32 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
                    self.login_err = t("api_id là số, api_hash gồm 32 ký tự", "api_id is a number, api_hash has 32 characters").into();
                } else {
                    self.cfg.api_id = id;
                    self.cfg.api_hash = h;
                    self.cfg.save();
                    self.connect();
                }
            }
            Act::EditApi => {
                self.cfg.api_id = 0;
                self.cfg.save();
                self.connect();
            }
            Act::Demo => {
                self.demo = true;
                self.connect();
            }
            Act::Web(u) => win::shell_open(self.hwnd, u),
            Act::AccountMenu => {
                let cur = self.acc.as_ref().map(|a| a.id);
                let mut items: Vec<_> = self
                    .slots
                    .iter()
                    .map(|s| mi(if Some(s.acc.id) == cur { '\u{E73E}' } else { '\u{E77B}' }, &s.acc.name, Act::Switch(s.acc.id)))
                    .collect();
                if !self.demo {
                    items.push(None);
                    items.push(mi('\u{E710}', t("Thêm tài khoản", "Add account"), Act::AddAccount));
                }
                items.push(mi('\u{E713}', t("Cài đặt", "Settings"), Act::Settings));
                items.push(md('\u{F3B1}', t("Đăng xuất", "Sign out"), Act::LogoutAsk));
                self.menu = Some(Menu { x: 10.0, y: self.h - 70.0 - items.len() as f32 * 34.0, items });
            }
            Act::Switch(id) => {
                if !self.is_active(id) {
                    self.activate(id)
                }
            }
            Act::AddAccount => {
                self.modal = None;
                self.connect();
            }
            Act::LoginCancel => {
                // Closing the channel stops the sign-in task.
                self.login = None;
                self.ticket -= 1;
                let id = self.acc.as_ref().map(|a| a.id).or(self.slots.iter().find(|s| s.engine.is_some()).map(|s| s.acc.id));
                if let Some(id) = id {
                    self.activate(id)
                }
            }
            Act::Tray(on) => {
                self.cfg.tray = Some(on);
                self.cfg.save();
                win::tray(self.hwnd, on);
            }
            Act::Autostart(on) => win::set_autostart(on),
            Act::AutoUpdate(on) => {
                self.cfg.updates = Some(on);
                self.cfg.save();
            }
            Act::UpdateCheck => self.check_updates(),
            Act::UpdateInstall => {
                if let update::State::Ready(f) = self.update.clone() {
                    match update::install(&f) {
                        Ok(()) => self.toast(true, t("Đang cập nhật, app sẽ tự mở lại", "Updating, the app will reopen by itself"), None),
                        Err(e) => self.update = update::State::Failed(e.to_string()),
                    }
                }
            }
            Act::UpdatePage => win::shell_open(self.hwnd, update::PAGE),
        }
    }

    fn tell(&self, m: LoginIn) {
        if let Some(l) = &self.login {
            let _ = l.send(m);
        }
    }
    pub fn upload(&mut self, paths: Vec<PathBuf>, parent: Id) {
        if self.guest.is_some() {
            return;
        }
        if !paths.is_empty() && self.engine.is_some() {
            self.send(Cmd::Upload { paths, parent });
        }
    }
    fn prompt(&mut self, m: Modal, hint: &str, text: &str) {
        self.fa = Edit::new(hint).with(text);
        self.fa.select_all();
        self.focus = Field::A;
        self.modal = Some(m);
    }
    pub fn confirm(&mut self, title: &str, body: &str, yes: &str, act: Act) {
        self.modal = Some(Modal::Confirm { title: title.into(), body: body.into(), yes: yes.into(), act });
    }

    fn submit(&mut self) {
        let text = self.fa.get().trim().to_string();
        let named = matches!(
            self.modal,
            Some(Modal::NewFolder | Modal::Rename(_) | Modal::NewAlbum(_) | Modal::RenameAlbum(_))
        );
        if named && text.is_empty() {
            return;
        }
        if let Some(Modal::Key { create, err }) = &mut self.modal {
            if *create && text.chars().count() < 8 {
                *err = t("Mật khẩu cần ít nhất 8 ký tự", "Use at least 8 characters").into();
            } else if *create && self.fa.text != self.fb.text {
                *err = t("Hai lần nhập không giống nhau", "Passwords do not match").into();
            } else if !text.is_empty() && !self.busy {
                err.clear();
                self.busy = true;
                self.send(Cmd::SetKey(self.fa.get()));
            }
            return;
        }
        if matches!(self.modal, Some(Modal::Share { .. } | Modal::OpenLink | Modal::SharePass { .. })) {
            return self.share_submit();
        }
        self.focus = Field::None;
        match self.modal.take() {
            Some(Modal::NewFolder) => {
                self.ops(vec![Op::Mkdir { id: new_id(), name: text, parent: self.here(), ts: now() }])
            }
            Some(Modal::Rename(id)) => self.ops(vec![Op::Rename { id, name: text }]),
            Some(Modal::NewAlbum(ids)) => {
                let id = new_id();
                let mut o = vec![Op::Album { id: id.clone(), name: text, ts: now() }];
                if !ids.is_empty() {
                    o.push(Op::AlbumItems { id, ids, on: true });
                }
                self.ops(o)
            }
            Some(Modal::RenameAlbum(id)) => self.ops(vec![Op::Album { id, name: text, ts: now() }]),
            Some(Modal::Confirm { act, .. }) => self.act(act),
            Some(Modal::Move { ids, pick, .. }) => self.ops(vec![Op::Move { ids, parent: pick }]),
            _ => {}
        }
    }

    pub fn open(&mut self, i: usize) {
        let Some(it) = self.items.get(i).cloned() else { return };
        if self.view == View::Trash {
            return;
        }
        match it.cat {
            Cat::Folder => self.go(View::Folder(it.id)),
            _ if shown(&it) => self.view_item(it),
            _ => {
                self.opening = Some((it.id.clone(), it.name.clone(), 0, it.size));
                self.send(Cmd::Fetch { id: it.id, purpose: Purpose::Open });
            }
        }
    }
    pub fn close_viewer(&mut self) {
        // Nobody waits for the rest of this file anymore. What is here already is kept.
        if let Some(v) = self.viewer.take()
            && !v.full
        {
            self.send(Cmd::Unview(v.item.id));
        }
    }
    fn view_item(&mut self, it: Item) {
        self.close_viewer();
        if it.cat == Cat::Image {
            self.send(Cmd::View { id: it.id.clone(), full: true });
            // The neighbors come next, so have their smaller copies ready.
            if let Some(i) = self.items.iter().position(|x| x.id == it.id) {
                for n in [Some(i + 1), i.checked_sub(1)].into_iter().flatten().filter_map(|n| self.items.get(n)).filter(|n| n.cat == Cat::Image) {
                    self.send(Cmd::Warm(n.id.clone()));
                }
            }
        } else if crate::doc::supported(&it) {
            self.send(Cmd::Fetch { id: it.id.clone(), purpose: Purpose::Preview });
        }
        self.focus = Field::None;
        self.viewer = Some(Viewer { bmp: None, doc: None, err: None, full: false, wait: 0, prog: (0, it.size), zoom: 1.0, pan: (0.0, 0.0), item: it });
    }
    fn step_viewer(&mut self, d: i32) {
        let Some(v) = &self.viewer else { return };
        let Some(mut i) = self.items.iter().position(|x| x.id == v.item.id).map(|i| i as i32) else { return };
        loop {
            i += d;
            let Some(it) = usize::try_from(i).ok().and_then(|i| self.items.get(i)) else { return };
            if shown(it) {
                let it = it.clone();
                self.sel = HashSet::from([it.id.clone()]);
                return self.view_item(it);
            }
        }
    }

    /// Puts files on the clipboard, so that they can be pasted into a chat, a mail or a folder.
    fn copy(&mut self, ids: Vec<Id>, picture: bool) {
        let Some(e) = self.engine.clone() else { return };
        let items: Vec<Item> = ids.iter().filter_map(|id| e.inner.store.item(id).ok().flatten()).collect();
        if items.is_empty() {
            return;
        }
        self.copying = None;
        self.opening = None;
        // Chats only accept real files, which have to be here first. Folders and very large selections are
        // pasted into Explorer, which can fetch them while it copies.
        if items.iter().any(Item::is_folder) || items.iter().map(|i| i.size).sum::<u64>() > COPY_LIMIT {
            let post = self.post.of(self.guest.or(self.acc.as_ref().map(|a| a.id)).unwrap_or(DEMO));
            return match crate::drag::copy(e, ids, post) {
                Ok(s) => self.toast(true, s, None),
                Err(e) => self.toast(false, &e, None),
            };
        }
        let mut left: std::collections::VecDeque<_> = items.into_iter().map(|i| (i.id, i.name, i.size)).collect();
        let now = left.pop_front().unwrap();
        self.copying = Some(Copying { now: now.0.clone(), left, paths: vec![], picture });
        self.copy_fetch(now);
    }
    fn copy_fetch(&mut self, (id, name, size): (Id, String, u64)) {
        self.opening = Some((id.clone(), name, 0, size));
        self.send(Cmd::Fetch { id, purpose: Purpose::Copy });
    }
    /// One more file is in the cache.
    fn copy_next(&mut self, id: Id, path: Result<PathBuf, String>) {
        // A newer copy may have replaced the one this file belongs to.
        let Some(mut c) = self.copying.take_if(|c| c.now == id) else { return };
        self.opening = None;
        match path {
            Ok(p) => c.paths.push(p),
            Err(e) => return self.toast(false, &e, None),
        }
        if let Some(next) = c.left.pop_front() {
            c.now = next.0.clone();
            self.copying = Some(c);
            return self.copy_fetch(next);
        }
        let ok = if c.picture { crate::media::decode(&c.paths[0], 16384).is_some_and(|p| win::copy_picture(&p)) } else { win::copy_files(&c.paths) };
        if ok {
            self.toast(true, t(own("Đã sao chép, bấm Ctrl+V để dán", "Đã sao chép, bấm ⌘V để dán"), own("Copied. Press Ctrl+V to paste", "Copied. Press ⌘V to paste")), None)
        } else {
            self.toast(false, t("Không sao chép được", "Could not copy"), None)
        }
    }

    fn item_menu(&mut self) {
        let sel: Vec<&Item> = self.items.iter().filter(|i| self.sel.contains(&i.id)).collect();
        let Some(first) = sel.first() else { return };
        let one = sel.len() == 1;
        let starred = sel.iter().all(|i| i.starred);
        let mut v = vec![];
        if self.view == View::Trash {
            v.push(mi('\u{E7A7}', t("Khôi phục", "Restore"), Act::Restore));
            v.push(md('\u{E74D}', t("Xoá vĩnh viễn", "Delete forever"), Act::PurgeAsk));
        } else {
            if one {
                v.push(mi('\u{E8E5}', t("Mở", "Open"), Act::Open));
            }
            v.push(mi('\u{E8C8}', t("Sao chép", "Copy"), Act::Copy(false)));
            if one && first.cat == Cat::Image {
                v.push(mi(icons::PICTURE, t("Sao chép dạng ảnh", "Copy as picture"), Act::Copy(true)));
            }
            v.push(None);
            v.push(mi('\u{E896}', t("Tải xuống", "Download"), Act::Download(false)));
            v.push(mi('\u{E838}', t("Tải xuống vào…", "Download to…"), Act::Download(true)));
            if self.guest.is_some() {
                v.push(mi(UPLOAD, t("Lưu vào kho của tôi", "Save to my library"), Act::ShareSave));
                if one {
                    v.push(None);
                    v.push(mi('\u{E946}', t("Chi tiết", "Details"), Act::Info));
                }
                self.menu = Some(Menu { x: self.m.0, y: self.m.1, items: v });
                return;
            }
            v.push(mi(icons::SHARE, t("Chia sẻ…", "Share…"), Act::ShareAsk));
            if one && first.is_folder() {
                v.push(mi('\u{E930}', t("So với thư mục trên máy…", own("Compare with a folder on this PC…", "Compare with a folder on this Mac…")), Act::CheckAsk));
            }
            v.push(None);
            if one {
                v.push(mi('\u{E8AC}', t("Đổi tên", "Rename"), Act::Rename));
            }
            v.push(mi('\u{E8DE}', t("Chuyển đến…", "Move to…"), Act::MoveAsk));
            v.push(mi('\u{E93C}', t("Thêm vào bộ sưu tập…", "Add to collection…"), Act::AlbumAsk));
            if matches!(self.view, View::Album(_)) {
                v.push(mi('\u{E738}', t("Bỏ khỏi bộ sưu tập", "Remove from collection"), Act::AlbumOut));
            }
            v.push(if starred {
                mi('\u{E735}', t("Bỏ gắn sao", "Unstar"), Act::Star(false))
            } else {
                mi('\u{E734}', t("Gắn sao", "Star"), Act::Star(true))
            });
            if one && !first.id.is_empty() {
                v.push(mi('\u{E946}', t("Chi tiết", "Details"), Act::Info));
            }
            v.push(None);
            v.push(md('\u{E74D}', t("Chuyển vào thùng rác", "Move to trash"), Act::Trash));
        }
        self.menu = Some(Menu { x: self.m.0, y: self.m.1, items: v });
    }

    // ---- mouse and keyboard ----

    fn hit(&self) -> Option<&Act> {
        self.hits.iter().rev().find(|h| h.q.has(self.m.0, self.m.1)).map(|h| &h.act)
    }
    /// Empty area of the title bar, so Windows can drag the window.
    pub fn is_caption(&self, x: f32, y: f32) -> bool {
        y < TB && self.viewer.is_none() && self.modal.is_none() && self.menu.is_none() && !self.hits.iter().any(|h| h.q.has(x, y))
    }
    #[cfg(windows)]
    pub fn max_rect(&self) -> R {
        r(self.w - 92.0, 0.0, 46.0, 32.0)
    }

    fn drop_ops(&self, a: &Act, ids: Vec<Id>) -> Option<Vec<Op>> {
        if self.guest.is_some() {
            return None;
        }
        Some(match a {
            Act::Nav(View::Folder(f)) if *f != self.here() || !matches!(self.view, View::Folder(_)) => {
                vec![Op::Move { ids, parent: f.clone() }]
            }
            Act::Item(i) if self.items.get(*i).is_some_and(|x| x.is_folder() && !ids.contains(&x.id)) => {
                vec![Op::Move { ids, parent: self.items[*i].id.clone() }]
            }
            Act::Nav(View::Trash) => vec![Op::Trash { ids, ts: now() }],
            Act::Nav(View::Starred) => vec![Op::Star { ids, on: true }],
            Act::Nav(View::Album(id)) => vec![Op::AlbumItems { id: id.clone(), ids, on: true }],
            _ => return None,
        })
    }
    /// The folder that receives files dragged from Explorer.
    pub fn drop_folder(&self) -> Id {
        match self.hit() {
            Some(Act::Item(i)) if self.items.get(*i).is_some_and(|x| x.is_folder()) => self.items[*i].id.clone(),
            Some(Act::Nav(View::Folder(f))) => f.clone(),
            _ => self.here(),
        }
    }

    pub fn mouse_down(&mut self, ctrl: bool, shift: bool, double: bool) {
        self.kf = None;
        self.down = self.m;
        self.blink = Instant::now();
        let Some(a) = self.hit().cloned() else {
            self.focus = Field::None;
            return;
        };
        self.drag = Drag::Press { act: a.clone(), was_sel: false };
        match a {
            Act::Focus(f) => {
                self.focus = f;
                self.drag = Drag::Text(f);
                let x = self.m.0;
                if let Some((e, g)) = self.field() {
                    if double { e.select_all() } else { e.mouse(g, x, shift) }
                }
            }
            Act::Item(i) => {
                self.focus = Field::None;
                if double {
                    self.drag = Drag::None;
                    return self.open(i);
                }
                let Some(id) = self.items.get(i).map(|x| x.id.clone()) else { return };
                let was = self.sel.contains(&id);
                if shift {
                    self.sel.clear();
                    for k in self.anchor.min(i)..=self.anchor.max(i) {
                        if let Some(x) = self.items.get(k) {
                            self.sel.insert(x.id.clone());
                        }
                    }
                } else if ctrl {
                    if !self.sel.remove(&id) {
                        self.sel.insert(id);
                    }
                    self.anchor = i;
                } else {
                    if !was {
                        self.sel = HashSet::from([id]);
                    }
                    self.anchor = i;
                    self.drag = Drag::Press { act: Act::Item(i), was_sel: was };
                }
                self.cur = Some(i);
            }
            Act::Blank => {
                self.focus = Field::None;
                if !ctrl {
                    self.sel.clear();
                }
                self.drag = Drag::Band { x: self.m.0, y: self.m.1 - self.content().y + self.scroll };
            }
            Act::Scroll => {
                let (_, th, ty) = self.bar();
                let grab = if self.m.1 >= ty && self.m.1 < ty + th { self.m.1 - ty } else { th / 2.0 };
                self.drag = Drag::Bar { grab };
                self.mouse_move();
            }
            Act::ViewerBar => {
                if let Some(d) = self.viewer.as_mut().and_then(|v| v.doc.as_mut())
                    && let Some((_, y, h)) = d.bar()
                {
                    let grab = if (y..y + h).contains(&self.m.1) { self.m.1 - y } else { h / 2.0 };
                    self.drag = Drag::DocBar { grab };
                    self.mouse_move();
                }
            }
            Act::ViewerArea => {
                if let Some(d) = self.viewer.as_ref().and_then(|v| v.doc.as_ref()) {
                    self.drag = Drag::Pan { px: d.x, py: d.y };
                } else if let Some(v) = &mut self.viewer {
                    if double {
                        v.zoom = if v.zoom > 1.0 { 1.0 } else { 2.5 };
                        v.pan = (0.0, 0.0);
                    }
                    self.drag = Drag::Pan { px: v.pan.0, py: v.pan.1 };
                }
            }
            _ => {}
        }
    }

    pub fn mouse_move(&mut self) {
        let far = (self.m.0 - self.down.0).hypot(self.m.1 - self.down.1) > 5.0;
        match self.drag.clone() {
            Drag::Press { act: Act::Item(_), .. } if far && self.view != View::Trash => self.drag = Drag::Items,
            Drag::Band { x, y } if far => {
                let c = self.content();
                let y2 = self.m.1 - c.y + self.scroll;
                let band = r(x.min(self.m.0), y.min(y2), (x - self.m.0).abs(), (y - y2).abs());
                let mut s = HashSet::new();
                for row in self.rows.iter().filter(|w| w.y < band.bottom() && w.y + w.h > band.y) {
                    if let RowK::Cells { a, b, cols, k } = row.k {
                        for i in a..b {
                            let q = self.cell(row, i - a, cols, k);
                            if q.hits(&band) {
                                s.insert(self.items[i].id.clone());
                            }
                        }
                    }
                }
                self.sel = s;
                if self.m.1 < c.y + 20.0 {
                    self.scroll_to -= 24.0;
                } else if self.m.1 > c.bottom() - 20.0 {
                    self.scroll_to += 24.0;
                }
            }
            Drag::Items if !(0.0..self.w).contains(&self.m.0) || !(0.0..self.h).contains(&self.m.1) => win::drag_out(self.hwnd),
            Drag::Bar { grab } => {
                let c = self.content();
                let (_, th, _) = self.bar();
                let p = (self.m.1 - grab - c.y) / (c.h - th).max(1.0);
                self.scroll_to = p * (self.height - c.h).max(0.0);
                self.clamp();
                self.scroll = self.scroll_to;
            }
            Drag::Pan { px, py } => {
                let (dx, dy) = (self.m.0 - self.down.0, self.m.1 - self.down.1);
                if let Some(d) = self.viewer.as_mut().and_then(|v| v.doc.as_mut()) {
                    (d.x, d.y) = (px - dx, py - dy);
                } else if let Some(v) = self.viewer.as_mut().filter(|v| v.zoom > 1.0) {
                    v.pan = (px + dx, py + dy);
                }
            }
            Drag::DocBar { grab } => {
                let y = self.m.1 - grab;
                if let Some(d) = self.viewer.as_mut().and_then(|v| v.doc.as_mut()) {
                    d.drag_bar(y);
                }
            }
            Drag::Text(_) => {
                let x = self.m.0;
                if let Some((e, g)) = self.field() {
                    e.mouse(g, x, true);
                }
            }
            _ => {}
        }
    }

    /// What to hand to other programs when a drag leaves the window.
    pub fn drag_files(&self) -> Option<(Arc<Engine>, Vec<Id>)> {
        let ids = self.targets();
        (self.drag == Drag::Items && !ids.is_empty()).then(|| Some((self.engine.clone()?, ids)))?
    }
    /// The pointer came back over the window during such a drag: does this spot accept the files?
    pub fn can_drop(&self) -> bool {
        self.hit().is_some_and(|a| self.drop_ops(a, self.targets()).is_some())
    }
    pub fn end_drag(&mut self) {
        self.drag = Drag::None;
    }

    pub fn mouse_up(&mut self) {
        let hit = self.hit().cloned();
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Press { act: Act::Item(i), was_sel: true } => {
                if let Some(x) = self.items.get(i) {
                    self.sel = HashSet::from([x.id.clone()]);
                }
            }
            Drag::Press { act, .. } if hit.as_ref() == Some(&act) => self.act(act),
            Drag::Items => {
                let ids = self.targets();
                if let Some(o) = hit.and_then(|h| self.drop_ops(&h, ids)) {
                    let txt = match &o[0] {
                        Op::Move { .. } => t("Đã chuyển", "Moved"),
                        Op::Trash { .. } => t("Đã chuyển vào thùng rác", "Moved to trash"),
                        Op::Star { .. } => t("Đã gắn sao", "Starred"),
                        _ => t("Đã thêm vào bộ sưu tập", "Added to collection"),
                    };
                    self.toast(true, txt, None);
                    self.ops(o);
                }
            }
            _ => {}
        }
    }
    pub fn right_up(&mut self) {
        self.menu = None;
        match self.hit().cloned() {
            Some(Act::Item(i)) => {
                let Some(id) = self.items.get(i).map(|x| x.id.clone()) else { return };
                if !self.sel.contains(&id) {
                    self.sel = HashSet::from([id]);
                }
                self.cur = Some(i);
                self.item_menu();
            }
            Some(Act::Nav(View::Album(id))) => self.act(Act::AlbumMenu(id)),
            Some(Act::Blank) if matches!(self.view, View::Folder(_)) => {
                self.act(Act::NewMenu);
                if let Some(m) = &mut self.menu {
                    (m.x, m.y) = self.m;
                }
            }
            _ => {}
        }
    }

    pub fn wheel(&mut self, d: f32, ctrl: bool) {
        let dy = d;
        if let Some(d) = self.viewer.as_mut().and_then(|v| v.doc.as_mut()) {
            if ctrl {
                d.zoom_by(1.15f32.powf(dy));
            } else if win::shift() {
                d.x -= dy * 110.0;
            } else {
                d.y -= dy * 110.0;
            }
        } else if let Some(v) = &mut self.viewer {
            let k = if d > 0.0 { 1.2 } else { 1.0 / 1.2 };
            v.zoom = (v.zoom * k).clamp(1.0, 12.0);
            if v.zoom <= 1.01 {
                v.pan = (0.0, 0.0);
            }
        } else if self.modal.is_some() {
            self.modal_scroll = (self.modal_scroll - d * 90.0).max(0.0);
        } else if self.panel && self.panel_rect().has(self.m.0, self.m.1) {
            self.panel_scroll = (self.panel_scroll - d * 80.0).max(0.0);
        } else if self.sharing && self.m.0 >= SW {
            self.share_scroll = (self.share_scroll - d * 90.0).max(0.0);
        } else if self.m.0 < SW {
            self.side_scroll = (self.side_scroll - d * 60.0).max(0.0);
        } else {
            self.scroll_to -= d * 110.0;
            self.clamp();
        }
    }
    /// Finger movement on a trackpad, in DIPs: the content follows it exactly, without easing.
    #[cfg(target_os = "macos")]
    pub fn glide(&mut self, dx: f32, dy: f32) {
        if let Some(d) = self.viewer.as_mut().and_then(|v| v.doc.as_mut()) {
            (d.x, d.y) = (d.x - dx, d.y - dy);
        } else if let Some(v) = self.viewer.as_mut() {
            if v.zoom > 1.0 {
                v.pan = (v.pan.0 + dx, v.pan.1 + dy);
            }
        } else if self.modal.is_some() {
            self.modal_scroll = (self.modal_scroll - dy).max(0.0);
        } else if self.panel && self.panel_rect().has(self.m.0, self.m.1) {
            self.panel_scroll = (self.panel_scroll - dy).max(0.0);
        } else if self.sharing && self.m.0 >= SW {
            self.share_scroll = (self.share_scroll - dy).max(0.0);
        } else if self.m.0 < SW {
            self.side_scroll = (self.side_scroll - dy).max(0.0);
        } else {
            self.scroll_to -= dy;
            self.clamp();
            self.scroll = self.scroll_to;
        }
    }
    /// Two fingers moving apart (`k` above 1) or together.
    #[cfg(target_os = "macos")]
    pub fn pinch(&mut self, k: f32) {
        if let Some(d) = self.viewer.as_mut().and_then(|v| v.doc.as_mut()) {
            d.zoom_by(k);
        } else if let Some(v) = self.viewer.as_mut() {
            v.zoom = (v.zoom * k).clamp(1.0, 12.0);
            if v.zoom <= 1.01 {
                v.pan = (0.0, 0.0);
            }
        }
    }
    fn clamp(&mut self) {
        let max = (self.height - self.content().h).max(0.0);
        self.scroll_to = self.scroll_to.clamp(0.0, max);
    }

    /// The text field that has the caret.
    pub fn field(&mut self) -> Option<(&mut Edit, &mut Gfx)> {
        Some((
            match self.focus {
                Field::None => return None,
                Field::Search => &mut self.search,
                Field::A => &mut self.fa,
                Field::B => &mut self.fb,
            },
            &mut self.g,
        ))
    }
    pub fn typed(&mut self, s: &str) {
        self.blink = Instant::now();
        if let Some((e, _)) = self.field() {
            e.insert(s);
            if self.focus == Field::Search {
                self.searched();
            }
        }
    }

    pub fn key(&mut self, vk: u16, ctrl: bool, shift: bool) {
        const BACK: u16 = 0x08;
        const TAB: u16 = 0x09;
        const ENTER: u16 = 0x0D;
        const ESC: u16 = 0x1B;
        const SPACE: u16 = 0x20;
        const PGUP: u16 = 0x21;
        const PGDN: u16 = 0x22;
        const END: u16 = 0x23;
        const HOME: u16 = 0x24;
        const LEFT: u16 = 0x25;
        const UP: u16 = 0x26;
        const RIGHT: u16 = 0x27;
        const DOWN: u16 = 0x28;
        const DEL: u16 = 0x2E;
        let k = vk;
        let ch = |c: char| ctrl && k == c as u16;
        self.blink = Instant::now();
        if k == TAB && !ctrl {
            return self.step_focus(!shift);
        }
        if self.menu.is_some() && matches!(k, UP | DOWN) {
            return self.step_focus(k == DOWN);
        }
        if self.focus == Field::None
            && matches!(k, ENTER | SPACE)
            && let Some(a) = self.kf.clone().filter(|a| self.stops.iter().any(|s| s.act == *a))
        {
            return self.act(a);
        }
        if self.focus != Field::None {
            let search = self.focus == Field::Search;
            let mut changed = false;
            let mut handled = true;
            if let Some((e, _)) = self.field() {
                match k {
                    LEFT => e.arrow(-1, shift, ctrl),
                    RIGHT => e.arrow(1, shift, ctrl),
                    HOME => e.jump(false, shift),
                    END => e.jump(true, shift),
                    BACK => changed = e.back(false, ctrl),
                    DEL => changed = e.back(true, ctrl),
                    _ if ch('A') => e.select_all(),
                    _ if ch('C') || ch('X') => {
                        if let Some(s) = e.selected() {
                            win::copy(&s);
                            if ch('X') {
                                changed = e.back(false, false);
                            }
                        }
                    }
                    _ if ch('V') => {
                        if let Some(s) = win::paste() {
                            e.insert(&s);
                            changed = true;
                        }
                    }
                    _ => handled = false,
                }
            }
            if changed && search {
                self.searched();
            }
            if handled {
                return;
            }
            match k {
                ENTER => {
                    return match self.screen {
                        Screen::Setup => self.act(Act::Setup),
                        Screen::Login(_) => self.act(Act::LoginGo),
                        _ if search => self.focus = Field::None,
                        _ => self.submit(),
                    };
                }
                ESC if search => {
                    self.focus = Field::None;
                    return self.act(Act::ClearSearch);
                }
                _ => {}
            }
        }
        if !matches!(self.screen, Screen::Main) {
            if k == ESC && self.login.is_some() && self.can_return() {
                self.act(Act::LoginCancel);
            }
            return;
        }
        if self.menu.is_some() {
            self.menu = None;
            return;
        }
        if self.modal.is_some() {
            match k {
                ESC => self.act(Act::CloseModal),
                ENTER if !matches!(self.modal, Some(Modal::Settings | Modal::Info(..) | Modal::Album(_) | Modal::Shared(_))) => self.submit(),
                _ => {}
            }
            return;
        }
        if let Some(d) = self.viewer.as_mut().and_then(|v| v.doc.as_mut()) {
            let page = d.view_h() * 0.9;
            match k {
                UP => return d.y -= 60.0,
                DOWN => return d.y += 60.0,
                PGUP => return d.y -= page,
                PGDN | SPACE => return d.y += page,
                HOME => return d.y = 0.0,
                END => return d.y = f32::MAX,
                // + and -, on the main keys and the number pad.
                0xBB | 0x6B => return d.zoom_by(1.2),
                0xBD | 0x6D => return d.zoom_by(1.0 / 1.2),
                _ => {}
            }
        }
        if self.viewer.is_some() {
            return match k {
                ESC | SPACE => self.close_viewer(),
                LEFT | UP => self.step_viewer(-1),
                RIGHT | DOWN => self.step_viewer(1),
                ENTER => self.act(Act::ViewerOpen),
                _ if ch('C') => self.act(Act::Copy(false)),
                DEL => self.act(Act::Trash),
                _ => {}
            };
        }
        match k {
            _ if ch('F') || k == 0x72 => self.focus = Field::Search,
            _ if ch('A') => self.sel = self.items.iter().map(|i| i.id.clone()).collect(),
            _ if ch('U') => self.act(Act::UploadFiles),
            _ if ch('D') => self.act(Act::Download(false)),
            _ if ch('C') && self.view != View::Trash => self.act(Act::Copy(false)),
            _ if ctrl && shift && k == b'N' as u16 => self.act(Act::NewFolder),
            0x74 => self.act(Act::Sync),
            0x71 => self.act(Act::Rename),
            ESC => self.sel.clear(),
            BACK => self.act(Act::Back),
            DEL => self.act(if self.view == View::Trash { Act::PurgeAsk } else { Act::Trash }),
            ENTER | SPACE => {
                if let Some(i) = self.cur {
                    self.open(i)
                }
            }
            LEFT | RIGHT | UP | DOWN | HOME | END | PGUP | PGDN => {
                let n = self.items.len();
                if n == 0 {
                    return;
                }
                let c = self.content().h;
                let page = ((c / LINE) as i32).max(1);
                let i = self.cur.map_or(-1, |c| c as i32);
                let to = match k {
                    HOME => 0,
                    END => n as i32 - 1,
                    LEFT => i - 1,
                    RIGHT => i + 1,
                    UP | DOWN => self.vertical(i.max(0) as usize, k == DOWN) as i32,
                    PGUP => i - page,
                    _ => i + page,
                }
                .clamp(0, n as i32 - 1) as usize;
                self.cur = Some(to);
                if shift {
                    self.sel = (self.anchor.min(to)..=self.anchor.max(to)).map(|k| self.items[k].id.clone()).collect();
                } else {
                    self.anchor = to;
                    self.sel = HashSet::from([self.items[to].id.clone()]);
                }
                if let Some(w) = self.rows.iter().find(|w| matches!(w.k, RowK::Cells { a, b, .. } if (a..b).contains(&to))) {
                    let (y, h) = (w.y, w.h);
                    if y < self.scroll_to {
                        self.scroll_to = y - 8.0;
                    } else if y + h > self.scroll_to + c {
                        self.scroll_to = y + h - c + 8.0;
                    }
                    self.clamp();
                }
            }
            _ => {}
        }
    }
    /// Moves the keyboard to the next control. The file list counts as one stop, where the arrow keys take over.
    fn step_focus(&mut self, fwd: bool) {
        let list = matches!(self.screen, Screen::Main) && self.modal.is_none() && self.menu.is_none() && self.viewer.is_none();
        let mut v: Vec<Option<Act>> = if list { vec![None] } else { vec![] };
        for s in &self.stops {
            let a = Some(s.act.clone());
            if !matches!(s.act, Act::Item(_) | Act::Check(_)) && !v.contains(&a) {
                v.push(a);
            }
        }
        if v.is_empty() {
            return;
        }
        let now = if self.focus != Field::None { Some(Act::Focus(self.focus)) } else { self.kf.clone() };
        let n = v.len();
        let i = match v.iter().position(|a| *a == now) {
            Some(i) => (i + if fwd { 1 } else { n - 1 }) % n,
            None => if fwd { 0 } else { n - 1 },
        };
        self.set_focus(v[i].clone());
    }
    pub fn set_focus(&mut self, a: Option<Act>) {
        self.focus = Field::None;
        self.kf = None;
        match a {
            Some(Act::Focus(f)) => {
                self.focus = f;
                if let Some((e, _)) = self.field() {
                    e.select_all();
                }
            }
            Some(Act::Item(i)) => self.pick(i),
            a => self.kf = a,
        }
        // Bring a control that is scrolled out of a dialog back into view.
        let now = if self.focus != Field::None { Some(Act::Focus(self.focus)) } else { self.kf.clone() };
        if self.modal.is_some()
            && let Some(s) = self.stops.iter().find(|s| Some(&s.act) == now.as_ref())
            && let Some(c) = s.clip
        {
            self.modal_scroll += (s.q.bottom() + 12.0 - c.bottom()).max(0.0) - (c.y + 12.0 - s.q.y).max(0.0);
            self.modal_scroll = self.modal_scroll.max(0.0);
        }
    }
    pub fn pick(&mut self, i: usize) {
        if let Some(it) = self.items.get(i) {
            self.sel = HashSet::from([it.id.clone()]);
            self.cur = Some(i);
            self.anchor = i;
        }
    }
    pub fn cursor(&self) -> Option<usize> {
        self.cur
    }
    /// Menu key or Shift+F10.
    pub fn menu_key(&mut self) {
        let Some(i) = self.cur.filter(|_| matches!(self.screen, Screen::Main) && self.modal.is_none() && self.viewer.is_none()) else { return };
        let at = self.stops.iter().find(|s| s.act == Act::Item(i)).map(|s| (s.q.x + 24.0, s.q.y + 24.0));
        if self.items.get(i).is_some_and(|x| !self.sel.contains(&x.id)) {
            self.pick(i);
        }
        self.item_menu();
        if let (Some(m), Some(at)) = (&mut self.menu, at) {
            (m.x, m.y) = at;
        }
    }

    /// The item directly above or below in the grid.
    fn vertical(&self, i: usize, down: bool) -> usize {
        let rows: Vec<(usize, usize)> = self
            .rows
            .iter()
            .filter_map(|w| if let RowK::Cells { a, b, .. } = w.k { Some((a, b)) } else { None })
            .collect();
        let Some(p) = rows.iter().position(|(a, b)| (*a..*b).contains(&i)) else { return i };
        let q = if down { p + 1 } else { p.wrapping_sub(1) };
        rows.get(q).map_or(i, |(a, b)| (a + i - rows[p].0).min(b - 1))
    }

    // ---- drawing ----

    pub fn hot(&self, q: R) -> bool {
        let top = if self.menu.is_some() {
            3
        } else if self.modal.is_some() {
            2
        } else if self.viewer.is_some() {
            1
        } else {
            0
        };
        self.level == top && q.has(self.m.0, self.m.1) && self.clip.is_none_or(|c| c.has(self.m.0, self.m.1))
    }
    pub fn on(&mut self, q: R, act: Act) {
        let q = match self.clip {
            Some(c) => {
                let (x, y) = (q.x.max(c.x), q.y.max(c.y));
                r(x, y, q.right().min(c.right()) - x, q.bottom().min(c.bottom()) - y)
            }
            None => q,
        };
        if q.w > 0.0 && q.h > 0.0 {
            self.hits.push(Hit { q, act });
        }
    }
    /// A control with a name: clickable, reachable with Tab and visible to screen readers.
    pub fn ctl(&mut self, q: R, act: Act, role: Role, name: &str, on: Option<bool>) {
        self.stops.push(Stop { q, clip: self.clip, act: act.clone(), role, name: name.into(), on });
        self.on(q, act);
    }
    pub fn say(&mut self, q: R, s: &str) {
        if !s.is_empty() {
            self.says.push((q, s.into()));
        }
    }
    fn layer(&mut self, n: u8) {
        self.level = n;
        self.hits.clear();
        self.stops.clear();
        self.says.clear();
    }
    pub fn push_clip(&mut self, q: R) {
        self.g.clip(q);
        self.clip = Some(q);
    }
    pub fn pop_clip(&mut self) {
        self.g.unclip();
        self.clip = None;
    }

    pub fn icon_btn(&mut self, q: R, i: char, tip: &str, act: Act, c: C) {
        if self.hot(q) {
            self.g.round(q, 7.0, if self.viewer.is_some() { C(0xFFFFFF, 0.14) } else { self.th.hover });
            self.tip = Some((q, tip.into()));
        }
        self.g.icon(i, q, 15.5, c);
        self.ctl(q, act, Role::Button, tip, None);
    }
    /// `main`: primary button with a filled background; `danger`: delete button.
    pub fn button(&mut self, q: R, icon: Option<char>, s: &str, main: bool, danger: bool, act: Act) {
        let hot = self.hot(q);
        let th = self.th;
        let fg = if main || danger { C(0xFFFFFF, 1.0) } else { th.text };
        if danger {
            self.g.round(q, 8.0, th.danger.a(if hot { 0.85 } else { 1.0 }));
        } else if main {
            self.g.round(q, 8.0, if th.dark { C(0x2F74E6, 1.0) } else { th.accent });
            if hot {
                self.g.round(q, 8.0, C(0xFFFFFF, 0.12));
            }
        } else {
            self.g.round(q, 8.0, th.card);
            if hot {
                self.g.round(q, 8.0, th.hover);
            }
            self.g.stroke(q, 8.0, th.line, 1.0);
        }
        let w = self.g.width(s, 13.5, Wt::Semi);
        let iw = if icon.is_some() { 24.0 } else { 0.0 };
        let x = q.x + (q.w - w - iw).max(0.0) / 2.0;
        if let Some(i) = icon {
            self.g.icon(i, r(x - 2.0, q.y, 20.0, q.h), 14.0, fg);
        }
        self.g.text(s, r(x + iw, q.y, (q.right() - x - iw).max(0.0), q.h), 13.5, Wt::Semi, Al::L, fg);
        self.ctl(q, act, Role::Button, s, None);
    }
    pub fn logo(&mut self, q: R) {
        let th = self.th;
        self.g.gradient(q, q.w * 0.28, C(0x2F6BFF, 1.0), th.accent2);
        let (a, b, l, rr) = (q.y + q.h * 0.27, q.y + q.h * 0.73, q.x + q.w * 0.31, q.x + q.w * 0.69);
        let s = q.w * 0.11;
        self.g.line(l, a, rr, b, C(0xFFFFFF, 1.0), s);
        self.g.line(l, a - s * 0.3, l, b + s * 0.3, C(0xFFFFFF, 1.0), s);
        self.g.line(rr, a - s * 0.3, rr, b + s * 0.3, C(0xFFFFFF, 1.0), s);
    }

    pub fn paint(&mut self) {
        (self.w, self.h) = self.g.size();
        self.frame += 1;
        self.anim = false;
        let th = self.th;
        if self.g.begin(th.bg).is_err() {
            return;
        }
        if self.g.epoch != self.epoch {
            self.epoch = self.g.epoch;
            self.thumbs.clear();
            if let Some(v) = self.viewer.take() {
                self.view_item(v.item);
            }
        }
        self.layer(0);
        self.tip = None;
        self.clip = None;
        if matches!(self.screen, Screen::Main) {
            self.main();
        } else {
            self.welcome();
        }
        #[cfg(windows)] // macOS draws its own window buttons
        self.caption();
        if self.viewer.is_some() {
            self.layer(1);
            self.draw_viewer();
        }
        if self.modal.is_some() {
            self.layer(2);
            let all = r(0.0, 0.0, self.w, self.h);
            self.g.fill(all, C(0x05070C, if th.dark { 0.6 } else { 0.38 }));
            self.on(all, Act::CloseModal);
            self.draw_modal();
        }
        if self.menu.is_some() {
            self.layer(3);
            self.draw_menu();
        }
        // A control that is gone cannot keep the keyboard.
        if self.kf.is_some() {
            match self.stops.iter().find(|s| Some(&s.act) == self.kf.as_ref()).map(|s| s.q) {
                Some(q) => self.g.stroke(q.inset(-2.0), 9.0, th.accent, 2.0),
                None => self.kf = None,
            }
        }
        self.draw_toasts();
        self.draw_float();
        if !self.g.end() {
            win::redraw(self.hwnd);
        }
        if self.thumbs.len() > 500 {
            let f = self.frame;
            self.thumbs.retain(|_, (t, at)| matches!(t, Thumb::Wait) || *at + 2 > f);
        }
        if self.anim {
            win::redraw(self.hwnd);
        }
    }

    /// Whether periodic redraws are needed (blinking caret, tooltip, notification).
    pub fn wants_tick(&self) -> bool {
        self.focus != Field::None || !self.toasts.is_empty() || self.tip.is_some() || matches!(self.drag, Drag::Band { .. })
    }
    pub fn caret(&self) -> bool {
        self.blink.elapsed().as_millis() % 1060 < 530
    }

    #[cfg(windows)]
    fn caption(&mut self) {
        let th = self.th;
        for (i, (g, a)) in [('\u{E8BB}', Act::Close), ('\u{E922}', Act::Max), ('\u{E921}', Act::Min)].into_iter().enumerate() {
            let q = r(self.w - 46.0 * (i + 1) as f32, 0.0, 46.0, 32.0);
            let g = if i == 1 && win::is_max(self.hwnd) { '\u{E923}' } else { g };
            let hot = q.has(self.m.0, self.m.1);
            if hot {
                self.g.fill(q, if i == 0 { C(0xC42B1C, 1.0) } else { th.hover });
            }
            self.g.glyph(g, q, 10.0, if hot && i == 0 { C(0xFFFFFF, 1.0) } else { th.text });
            let name = [t("Đóng", "Close"), t("Phóng to", "Maximize"), t("Thu nhỏ", "Minimize")][i];
            self.ctl(q, a, Role::Button, name, None);
        }
    }

    pub fn content(&self) -> R {
        r(SW, TB + BAR, self.w - SW, self.h - TB - BAR)
    }
    /// (needs a scrollbar, thumb height, thumb position)
    fn bar(&self) -> (bool, f32, f32) {
        let c = self.content();
        if self.height <= c.h {
            return (false, 0.0, 0.0);
        }
        let h = (c.h * c.h / self.height).max(36.0);
        (true, h, c.y + (c.h - h) * self.scroll / (self.height - c.h))
    }

    fn main(&mut self) {
        let th = self.th;
        self.g.fill(r(0.0, 0.0, SW, self.h), th.side);
        self.g.line(SW, 0.0, SW, self.h, th.line.a(0.7), 1.0);
        self.sidebar();
        self.topbar();
        if self.sharing { self.draw_shares() } else { self.body() }
        if self.panel && self.has_transfers() {
            self.draw_panel();
        }
        if !self.sel.is_empty() && self.viewer.is_none() {
            self.selection_bar();
        }
        if self.shell_drop {
            let c = self.content().inset(10.0);
            self.g.round(c, 14.0, th.accent.a(0.12));
            self.g.stroke(c, 14.0, th.accent, 2.0);
            let q = r(c.x + c.w / 2.0 - 160.0, c.bottom() - 74.0, 320.0, 44.0);
            self.g.round(q, 22.0, th.accent);
            self.g.text(t("Thả để tải lên Telegram", "Drop to upload to Telegram"), q, 15.0, Wt::Semi, Al::C, C(0xFFFFFF, 1.0));
        }
    }

    pub fn nav(&mut self, y: f32, icon: char, s: &str, v: View, tail: &str, col: Option<C>) {
        let th = self.th;
        let q = r(10.0, y, SW - 20.0, 34.0);
        let on = !self.sharing && self.view == v || (!self.sharing && matches!(self.view, View::Folder(_)) && v == View::Folder(String::new()));
        let a = Act::Nav(v);
        let dropping = self.drag == Drag::Items && self.hot(q) && self.drop_ops(&a, vec![]).is_some();
        if on || dropping {
            self.g.round(q, 8.0, if dropping { th.accent.a(0.35) } else { th.sel });
        } else if self.hot(q) {
            self.g.round(q, 8.0, th.hover);
        }
        self.g.icon(icon, r(q.x + 8.0, q.y, 22.0, q.h), 15.0, col.unwrap_or(if on { th.accent } else { th.sub }));
        let tw = if tail.is_empty() { 0.0 } else { self.g.width(tail, 12.0, Wt::Normal) + 6.0 };
        self.g.text(s, r(q.x + 38.0, q.y, q.w - 48.0 - tw, q.h), 13.5, if on { Wt::Semi } else { Wt::Normal }, Al::L, th.text);
        self.g.text(tail, r(q.x, q.y, q.w - 10.0, q.h), 12.0, Wt::Normal, Al::R, th.sub);
        self.ctl(q, a, Role::Tab, s, Some(on));
    }

    fn sidebar(&mut self) {
        let th = self.th;
        let x = win::caption(self.hwnd).0;
        self.logo(r(14.0 + x, 10.0, 26.0, 26.0));
        self.g.text("NexDrive", r(50.0 + x, 10.0, 130.0, 26.0), 15.0, Wt::Bold, Al::L, th.text);
        if self.guest.is_some() {
            return self.guest_sidebar();
        }
        self.button(r(14.0, TB + 8.0, SW - 28.0, 40.0), Some('\u{E710}'), t("Mới", "New"), true, false, Act::NewMenu);
        let mut y = TB + 62.0;
        for (i, s, v) in [
            (icons::FOLDER, t("Tất cả file", "All files"), View::Folder(String::new())),
            (icons::IMAGE, t("Ảnh & video", "Photos & videos"), View::Photos),
            (icons::RECENT, t("Gần đây", "Recent"), View::Recent),
            (icons::STAR, t("Gắn sao", "Starred"), View::Starred),
            (icons::TRASH, t("Thùng rác", "Trash"), View::Trash),
        ] {
            self.nav(y, i, s, v, "", None);
            y += 36.0;
            // Between what is on top and what is out of the way.
            if s == t("Gắn sao", "Starred") {
                self.shares_nav(y);
                y += 36.0;
            }
        }
        y += 14.0;
        self.g.text(t("Bộ sưu tập", "Collections"), r(20.0, y, 150.0, 24.0), 12.0, Wt::Semi, Al::L, th.sub);
        self.icon_btn(r(SW - 40.0, y - 2.0, 28.0, 28.0), '\u{E710}', t("Bộ sưu tập mới", "New collection"), Act::NewAlbum, th.sub);
        y += 28.0;
        let ready = match &self.update {
            update::State::Ready(f) => Some((f.version.clone(), Act::UpdateInstall)),
            update::State::Page(v) => Some((v.clone(), Act::UpdatePage)),
            _ => None,
        };
        let foot = if ready.is_some() { 162.0 } else { 116.0 };
        let area = r(0.0, y, SW, (self.h - foot - y).max(0.0));
        let albums = self.albums.clone();
        self.side_scroll = self.side_scroll.min((albums.len() as f32 * 36.0 - area.h).max(0.0));
        self.push_clip(area);
        if albums.is_empty() {
            self.g.para(
                t("Gom ảnh và file từ nhiều thư mục vào một chỗ.", "Group files from any folder in one place."),
                r(20.0, y + 2.0, SW - 40.0, 60.0),
                12.5,
                Wt::Normal,
                Al::L,
                th.sub,
            );
        }
        for (i, a) in albums.iter().enumerate() {
            let y = y + i as f32 * 36.0 - self.side_scroll;
            if y > area.y - 36.0 && y < area.bottom() {
                self.nav(y, icons::ALBUM, &a.name, View::Album(a.id.clone()), &a.count.to_string(), None);
            }
        }
        self.pop_clip();

        // Storage in use, colored by file type.
        let y = self.h - foot;
        self.g.line(14.0, y, SW - 14.0, y, th.line.a(0.7), 1.0);
        let y = if let Some((v, a)) = ready {
            let s = format!("{} {v}", t("Cập nhật lên", "Update to"));
            self.button(r(14.0, y + 10.0, SW - 28.0, 36.0), Some('\u{E896}'), &s, true, false, a);
            y + 46.0
        } else {
            y
        };
        let unit = t("file", if self.stats.files == 1 { "file" } else { "files" });
        let s = format!("{} · {} {unit}", human(self.stats.bytes), self.stats.files);
        self.g.text(&s, r(18.0, y + 10.0, SW - 36.0, 20.0), 12.5, Wt::Normal, Al::L, th.sub);
        let bar = r(18.0, y + 36.0, SW - 36.0, 6.0);
        self.g.round(bar, 3.0, th.line);
        if self.stats.bytes > 0 {
            let mut x = bar.x;
            let by = self.stats.by_cat;
            for (i, b) in by.iter().enumerate() {
                let w = bar.w * *b as f32 / self.stats.bytes as f32;
                if w >= 1.0 {
                    self.g.round(r(x, bar.y, (w - 1.5).max(1.5), bar.h), 2.0, tint(Cat::from_u8(i as u8)));
                }
                x += w;
            }
        }
        let q = r(10.0, y + 56.0, SW - 20.0, 48.0);
        if self.hot(q) {
            self.g.round(q, 9.0, th.hover);
        }
        let name = self.acc.as_ref().map_or(String::new(), |a| a.name.clone());
        self.g.gradient(r(q.x + 8.0, q.y + 8.0, 32.0, 32.0), 16.0, C(0x6A7CFF, 1.0), th.accent2);
        let ini: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
        self.g.text(&ini, r(q.x + 8.0, q.y + 8.0, 32.0, 32.0), 14.0, Wt::Bold, Al::C, C(0xFFFFFF, 1.0));
        self.g.text(&name, r(q.x + 50.0, q.y + 6.0, q.w - 86.0, 18.0), 13.0, Wt::Semi, Al::L, th.text);
        let n = self.slots.len();
        let sub = match (self.demo, n) {
            (true, _) => t("Chạy thử trên máy", "Local demo").to_string(),
            (_, 0 | 1) => "Telegram".into(),
            _ => format!("Telegram · {n} {}", t("tài khoản", "accounts")),
        };
        let sub = &sub;
        self.g.text(sub, r(q.x + 50.0, q.y + 24.0, q.w - 86.0, 16.0), 12.0, Wt::Normal, Al::L, th.sub);
        self.ctl(q, Act::AccountMenu, Role::Button, &format!("{}: {name}", t("Tài khoản", "Account")), None);
        self.icon_btn(r(q.right() - 38.0, q.y + 8.0, 32.0, 32.0), icons::SETTINGS, t("Cài đặt", "Settings"), Act::Settings, th.sub);
    }

    /// Notifications on screen, which screen readers announce.
    pub fn notices(&self) -> Vec<String> {
        self.toasts.iter().map(|t| t.text.clone()).collect()
    }

    /// Frees graphics memory while the window is hidden in the tray.
    pub fn rest(&mut self) {
        self.thumbs.clear();
        self.viewer = None;
        self.menu = None;
        self.g.release();
    }

    fn has_transfers(&self) -> bool {
        let l = &self.transfers;
        l.active + l.queued + l.paused + l.failed + l.done > 0
    }

    fn topbar(&mut self) {
        let th = self.th;
        self.search.hint = t("Tìm file, gõ không dấu cũng được", "Search files").into();
        let q = r(SW + 16.0, 7.0, (self.w - SW - 192.0 - win::caption(self.hwnd).1).clamp(160.0, 460.0), 34.0);
        let (f, c) = (self.focus == Field::Search, self.caret());
        self.search.draw(&mut self.g, &th, q, f, c);
        self.ctl(q, Act::Focus(Field::Search), Role::SearchInput, t("Tìm file", "Search files"), None);
        if !self.search.text.is_empty() {
            self.icon_btn(r(q.right() - 32.0, q.y + 4.0, 26.0, 26.0), '\u{E8BB}', t("Xoá tìm kiếm", "Clear search"), Act::ClearSearch, th.sub);
        }
        // Sync status and transfer queue button.
        let mut x = self.w - 44.0 - win::caption(self.hwnd).1;
        let (busy, err) = self.sync.clone();
        let (i, col, tip) = match (&err, busy) {
            (Some(e), _) => ('\u{E783}', th.danger, e.clone()),
            (None, true) => ('\u{E895}', th.accent, t("Đang đồng bộ", "Syncing").into()),
            _ if self.copies > 0 => (
                '\u{E895}',
                th.accent,
                format!("{} {}", t("Đang tạo ảnh xem nhanh, còn", "Making quick previews, left:"), self.copies),
            ),
            _ => (icons::SYNCED, th.ok, t(own("Đã đồng bộ, bấm để kiểm tra lại (F5)", "Đã đồng bộ, bấm để kiểm tra lại (⌘R)"), own("In sync, click to check again (F5)", "In sync, click to check again (⌘R)")).into()),
        };
        self.icon_btn(r(x, 8.0, 32.0, 32.0), i, &tip, Act::Sync, col);
        if self.has_transfers() {
            x -= 38.0;
            // Files on the move in blue. When everything stands still, the paused ones in amber.
            let (left, paused) = (self.transfers.active + self.transfers.queued, self.transfers.paused);
            let still = left == 0 && paused > 0;
            let n = if still { paused } else { left };
            let c = if self.transfers.failed > 0 { th.danger } else { th.text };
            let tip = if still { paused_text(paused) } else { t("Truyền file", "Transfers").into() };
            self.icon_btn(r(x, 8.0, 32.0, 32.0), '\u{E8AB}', &tip, Act::Panel, c);
            if n > 0 {
                let s = if n > 99 { "99+".into() } else { n.to_string() };
                let w = self.g.width(&s, 10.0, Wt::Bold) + 9.0;
                let b = r(x + 32.0 - w * 0.6, 6.0, w, 15.0);
                self.g.round(b, 7.5, if still { th.star } else { th.accent });
                self.g.text(&s, b, 10.0, Wt::Bold, Al::C, if still { C(0x2A1C00, 1.0) } else { C(0xFFFFFF, 1.0) });
            }
        }

        if self.sharing {
            return self.shares_bar();
        }
        // Breadcrumbs.
        let y = TB;
        let mut x = SW + 16.0;
        let end = self.w - 110.0 - self.sort_label().1;
        if !self.back.is_empty() {
            self.icon_btn(r(x, y + 11.0, 32.0, 32.0), '\u{E72B}', t("Quay lại", "Back"), Act::Back, th.text);
            x += 40.0;
        }
        let title = match &self.view {
            View::Folder(_) if self.guest.is_some() => self.guest_name(),
            View::Folder(_) => t("Tất cả file", "All files").to_string(),
            View::Photos => t("Ảnh & video", "Photos & videos").into(),
            View::Recent => t("Gần đây", "Recent").into(),
            View::Starred => t("Gắn sao", "Starred").into(),
            View::Trash => t("Thùng rác", "Trash").into(),
            View::Album(id) => self.albums.iter().find(|a| &a.id == id).map_or(String::new(), |a| a.name.clone()),
            View::Search(_) => format!("{} {}", self.items.len(), t("kết quả", "results")),
        };
        let mut parts = vec![(String::new(), title)];
        parts.extend(self.crumbs.clone());
        // When the path is too long, drop the middle items.
        if parts.len() > 4 {
            let n = parts.len();
            parts.splice(1..n - 2, [(parts[n - 3].0.clone(), "…".to_string())]);
        }
        let n = parts.len();
        for (i, (id, s)) in parts.into_iter().enumerate() {
            let last = i == n - 1;
            let w = (self.g.width(&s, 17.0, Wt::Semi) + 14.0).min((end - x).max(0.0)).min(if last { 600.0 } else { 220.0 });
            let q = r(x, y + 11.0, w, 32.0);
            if !last {
                let a = Act::Nav(View::Folder(id));
                if self.hot(q) {
                    let c = if self.drag == Drag::Items { th.accent.a(0.35) } else { th.hover };
                    self.g.round(q, 7.0, c);
                }
                self.ctl(q, a, Role::Link, &s, None);
            } else {
                self.say(q, &s);
            }
            self.g.text(&s, r(q.x + 7.0, q.y, q.w - 8.0, q.h), 17.0, Wt::Semi, Al::L, if last { th.text } else { th.sub });
            x += w;
            if !last {
                self.g.icon('\u{E76C}', r(x, q.y, 18.0, q.h), 10.0, th.sub);
                x += 18.0;
            }
        }
        let mut x = self.w - 48.0;
        if self.view == View::Trash {
            if !self.items.is_empty() {
                self.button(r(self.w - 156.0, y + 10.0, 140.0, 34.0), None, t("Dọn sạch", "Empty trash"), false, false, Act::EmptyAsk);
            }
        } else if !matches!(self.view, View::Photos) {
            let (i, s) = if self.cfg.list { ('\u{F0E2}', t("Xem dạng lưới", "Grid view")) } else { ('\u{E8FD}', t("Xem dạng danh sách", "List view")) };
            self.icon_btn(r(x, y + 11.0, 32.0, 32.0), i, s, Act::Grid, th.text);
            x -= 38.0;
            if !matches!(self.view, View::Recent) {
                let (name, w) = self.sort_label();
                let q = r(x + 32.0 - w, y + 11.0, w, 32.0);
                let tip = format!("{}: {name}", t("Sắp xếp", "Sort"));
                self.g.round(q, 8.0, th.hover);
                if self.hot(q) {
                    self.g.round(q, 8.0, th.hover);
                    self.tip = Some((q, tip.clone()));
                }
                self.g.icon('\u{E8CB}', r(q.x + 7.0, q.y, 22.0, q.h), 14.5, th.accent);
                self.g.text(name, r(q.x + 35.0, q.y, w - 42.0, q.h), 13.0, Wt::Semi, Al::L, th.text);
                self.ctl(q, Act::SortMenu, Role::Button, &tip, None);
            }
        }
    }

    /// Current order and the width of its button.
    fn sort_label(&mut self) -> (&'static str, f32) {
        let s = match self.sort {
            SortBy::Name => t("Tên", "Name"),
            SortBy::Date => t("Ngày tải lên", "Date uploaded"),
            SortBy::Modified => t("Ngày sửa file", "Date modified"),
            SortBy::Size => t("Dung lượng", "Size"),
            SortBy::Kind => t("Loại", "Type"),
        };
        (s, self.g.width(s, 13.0, Wt::Semi).ceil() + 48.0)
    }

    fn layout_rows(&mut self) {
        let c = self.content();
        let key = (Arc::as_ptr(&self.items) as usize, c.w.to_bits(), self.cfg.list, self.seq);
        if key == self.rows_key {
            return;
        }
        self.rows_key = key;
        let w = c.w - 40.0;
        let mut rows = vec![];
        let mut y = 4.0;
        let n = self.items.len();
        let grid = |rows: &mut Vec<Row>, y: &mut f32, a: usize, b: usize, min: f32, h: &dyn Fn(f32) -> f32, k: Kind| {
            let gap = if k == Kind::Photo { 6.0 } else { 14.0 };
            let cols = (((w + gap) / (min + gap)) as usize).max(1);
            let cw = (w + gap) / cols as f32 - gap;
            let mut i = a;
            while i < b {
                let e = (i + cols).min(b);
                rows.push(Row { y: *y, h: h(cw), k: RowK::Cells { a: i, b: e, cols, k } });
                *y += h(cw) + gap;
                i = e;
            }
        };
        if self.view == View::Photos {
            let mut a = 0;
            while a < n {
                let m = month(self.items[a].mtime);
                let b = (a..n).find(|i| month(self.items[*i].mtime) != m).unwrap_or(n);
                let s = if nex_core::lang::is_english() { format!("{}/{}", m.1, m.0) } else { format!("Tháng {}, {}", m.1, m.0) };
                rows.push(Row { y, h: 40.0, k: RowK::Head(s) });
                y += 40.0;
                grid(&mut rows, &mut y, a, b, 150.0, &|w| w, Kind::Photo);
                y += 12.0;
                a = b;
            }
        } else if self.cfg.list {
            for i in 0..n {
                rows.push(Row { y, h: LINE, k: RowK::Cells { a: i, b: i + 1, cols: 1, k: Kind::Line } });
                y += LINE;
            }
        } else {
            // In the grid, folders are small cards at the top; mixed lists are drawn as contiguous runs.
            let mut a = 0;
            while a < n {
                let f = self.items[a].is_folder();
                let b = (a..n).find(|i| self.items[*i].is_folder() != f).unwrap_or(n);
                if f {
                    grid(&mut rows, &mut y, a, b, 210.0, &|_| 56.0, Kind::Chip);
                    y += 8.0;
                } else {
                    grid(&mut rows, &mut y, a, b, 178.0, &|w| (w * 0.68).round() + 54.0, Kind::Card);
                }
                a = b;
            }
        }
        self.height = y + 84.0;
        self.rows = rows;
        self.clamp();
    }
    fn cell(&self, w: &Row, i: usize, cols: usize, k: Kind) -> R {
        let c = self.content();
        let full = c.w - 40.0;
        let gap = if k == Kind::Photo { 6.0 } else { 14.0 };
        let cw = (full + gap) / cols as f32 - gap;
        r(c.x + 20.0 + i as f32 * (cw + gap), w.y, cw, w.h)
    }

    fn body(&mut self) {
        self.layout_rows();
        let c = self.content();
        let th = self.th;
        let d = self.scroll_to - self.scroll;
        if d.abs() > 0.5 {
            self.scroll += d * 0.28;
            self.anim = true;
        } else {
            self.scroll = self.scroll_to;
        }
        self.on(c, Act::Blank);
        if self.items.is_empty() {
            return self.empty(c);
        }
        self.push_clip(c);
        let first = self.rows.partition_point(|w| w.y + w.h < self.scroll);
        let rows = std::mem::take(&mut self.rows);
        for w in &rows[first..] {
            let dy = c.y - self.scroll;
            if w.y + dy > c.bottom() {
                break;
            }
            match &w.k {
                RowK::Head(s) => self.g.text(s, r(c.x + 20.0, w.y + dy, 400.0, w.h), 15.0, Wt::Semi, Al::L, th.text),
                RowK::Cells { a, b, cols, k } => {
                    for i in *a..*b {
                        let mut q = self.cell(w, i - a, *cols, *k);
                        q.y += dy;
                        self.draw_item(i, q, *k);
                    }
                }
            }
        }
        self.rows = rows;
        if let Drag::Band { x, y } = self.drag {
            let y = y + c.y - self.scroll;
            let q = r(x.min(self.m.0), y.min(self.m.1), (x - self.m.0).abs(), (y - self.m.1).abs());
            self.g.fill(q, th.accent.a(0.12));
            self.g.stroke(q, 0.0, th.accent.a(0.7), 1.0);
        }
        self.pop_clip();
        let (need, h, y) = self.bar();
        if need {
            let track = r(self.w - 14.0, c.y, 14.0, c.h);
            let on = self.hot(track) || matches!(self.drag, Drag::Bar { .. });
            let w = if on { 8.0 } else { 4.0 };
            self.g.round(r(self.w - w - 3.0, y + 2.0, w, h - 4.0), w / 2.0, th.sub.a(if on { 0.7 } else { 0.4 }));
            self.on(track, Act::Scroll);
        }
    }

    fn empty(&mut self, c: R) {
        let th = self.th;
        if self.guest.is_some() && matches!(self.view, View::Folder(_)) {
            let (busy, err) = self.sync.clone();
            let s = err.unwrap_or_else(|| if busy { t("Đang mở…", "Opening…") } else { t("Không có gì ở đây", "Nothing here") }.into());
            let y = c.y + c.h * 0.32;
            self.g.icon(icons::PEOPLE, r(c.x, y - 44.0, c.w, 88.0), 72.0, th.accent);
            self.say(r(c.x, y + 62.0, c.w, 28.0), &s);
            return self.g.text(&s, r(c.x, y + 62.0, c.w, 28.0), 16.0, Wt::Semi, Al::C, th.text);
        }
        let (icon, a, b) = match &self.view {
            View::Folder(_) => (
                UPLOAD,
                t("Kéo file vào đây để bắt đầu", "Drop files here to start"),
                t("File gửi thẳng vào kênh NexDrive từ điện thoại cũng hiện ở đây.", "Files you send to the NexDrive channel from your phone show up here too."),
            ),
            View::Photos => (icons::IMAGE, t("Chưa có ảnh hay video", "No photos or videos yet"), t("Ảnh tải lên sẽ tự xếp theo tháng.", "Uploads are grouped by month.")),
            View::Recent => (icons::RECENT, t("Chưa có gì gần đây", "Nothing recent"), ""),
            View::Starred => (icons::STAR, t("Chưa gắn sao mục nào", "Nothing starred"), t("Gắn sao những thứ hay dùng để tìm nhanh.", "Star the things you use often.")),
            View::Album(_) => (icons::ALBUM, t("Bộ sưu tập đang trống", "This collection is empty"), t("Kéo file thả vào tên bộ sưu tập ở bên trái.", "Drag files onto the collection name on the left.")),
            View::Trash => (icons::TRASH, t("Thùng rác trống", "Trash is empty"), ""),
            View::Search(_) => ('\u{E721}', t("Không tìm thấy gì", "Nothing found"), t("Thử từ khoá ngắn hơn.", "Try a shorter keyword.")),
        };
        let y = c.y + c.h * 0.32;
        let cx = c.x + c.w / 2.0;
        self.g.circle(cx, y, 44.0, th.accent.a(0.12));
        self.g.icon(icon, r(cx - 44.0, y - 44.0, 88.0, 88.0), 34.0, th.accent);
        self.g.text(a, r(c.x, y + 62.0, c.w, 28.0), 18.0, Wt::Semi, Al::C, th.text);
        self.say(r(c.x, y + 62.0, c.w, 52.0), &format!("{a}. {b}"));
        self.g.text(b, r(c.x, y + 92.0, c.w, 22.0), 13.5, Wt::Normal, Al::C, th.sub);
        if matches!(self.view, View::Folder(_)) {
            self.button(r(cx - 80.0, y + 130.0, 160.0, 38.0), Some(UPLOAD), t("Chọn file", "Choose files"), true, false, Act::UploadFiles);
        }
    }

    pub fn thumb_of(&self, it: &Item) -> Option<Bmp> {
        match self.thumbs.get(&it.id) {
            Some((Thumb::Yes(b), _)) => Some(b.clone()),
            _ => None,
        }
    }
    /// Draws the thumbnail if there is one, otherwise the file type icon.
    pub fn draw_thumb(&mut self, it: &Item, q: R, rad: f32, icon: f32) {
        // Pages of a document are unreadable at list size; its icon says more.
        let small = q.w < 60.0;
        if !(small && it.cat == Cat::Doc) && matches!(it.cat, Cat::Image | Cat::Video | Cat::Doc) {
            match self.thumbs.get_mut(&it.id) {
                None => {
                    self.thumbs.insert(it.id.clone(), (Thumb::Wait, self.frame));
                    self.send(Cmd::Thumb(it.id.clone()));
                }
                Some((Thumb::Yes(b), at)) => {
                    *at = self.frame;
                    let b = b.clone();
                    self.g.cover(&b, q, rad);
                    if it.cat == Cat::Video && q.w > 60.0 {
                        let (x, y) = (q.x + q.w / 2.0, q.y + q.h / 2.0);
                        self.g.circle(x, y, 18.0, C(0, 0.55));
                        self.g.icon('\u{E768}', r(x - 17.0, y - 18.0, 36.0, 36.0), 15.0, C(0xFFFFFF, 1.0));
                    }
                    return;
                }
                Some((_, at)) => *at = self.frame,
            }
        }
        if !small {
            self.g.round(q, rad, tint(it.cat).a(if self.th.dark { 0.10 } else { 0.08 }));
        }
        self.g.icon(icons::of(it.cat, &it.name), q, if small { q.w * 0.8 } else { icon * 1.4 }, C(0xFFFFFF, 1.0));
    }

    fn draw_item(&mut self, i: usize, q: R, k: Kind) {
        let th = self.th;
        let items = self.items.clone();
        let it = &items[i];
        let sel = self.sel.contains(&it.id);
        let hot = self.hot(q);
        let target = self.drag == Drag::Items && hot && it.is_folder() && !sel;
        let cur = self.cur == Some(i) && self.focus == Field::None;
        let icon = icons::of(it.cat, &it.name);
        let white = C(0xFFFFFF, 1.0);
        let mut name = it.name.clone();
        if it.is_folder() {
            name += &format!(", {}", t("thư mục", "folder"));
        } else {
            name += &format!(", {}, {}", human(it.size), stamp(it.created));
        }
        if it.starred {
            name += &format!(", {}", t("có gắn sao", "starred"));
        }
        self.ctl(q, Act::Item(i), Role::ListBoxOption, &name, Some(sel));
        let check = match k {
            Kind::Line => {
                if sel || target {
                    self.g.round(q, 7.0, if target { th.accent.a(0.35) } else { th.sel });
                } else if hot {
                    self.g.round(q, 7.0, th.hover);
                }
                let tq = r(q.x + 38.0, q.y + 7.0, 30.0, 30.0);
                self.draw_thumb(it, tq, 5.0, 15.0);
                let right = 250.0;
                self.g.text(&it.name, r(q.x + 80.0, q.y, q.w - 90.0 - right, q.h), 13.5, Wt::Normal, Al::L, th.text);
                let size = if it.is_folder() { "—".into() } else { human(it.size) };
                self.g.text(&size, r(q.right() - right, q.y, 90.0, q.h), 12.5, Wt::Normal, Al::R, th.sub);
                self.g.text(&stamp(it.created), r(q.right() - 150.0, q.y, 138.0, q.h), 12.5, Wt::Normal, Al::R, th.sub);
                if it.starred {
                    self.g.icon('\u{E735}', r(q.right() - right - 20.0, q.y, 18.0, q.h), 12.0, th.star);
                }
                r(q.x + 9.0, q.y + 12.0, 20.0, 20.0)
            }
            Kind::Chip => {
                self.g.round(q, 11.0, if target { th.accent.a(0.35) } else if sel { th.sel } else { th.card });
                if hot && !sel && !target {
                    self.g.round(q, 11.0, th.hover);
                }
                self.g.stroke(q, 11.0, if sel || target { th.accent } else { th.line }, 1.0);
                self.g.icon(icon, r(q.x + 10.0, q.y, 32.0, q.h), 23.0, white);
                let s = if it.starred { 24.0 } else { 0.0 };
                self.g.text(&it.name, r(q.x + 50.0, q.y, q.w - 60.0 - s, q.h), 13.5, Wt::Semi, Al::L, th.text);
                if it.starred {
                    self.g.icon('\u{E735}', r(q.right() - 30.0, q.y, 18.0, q.h), 12.0, th.star);
                }
                r(0.0, 0.0, 0.0, 0.0)
            }
            Kind::Card => {
                let ph = q.h - 54.0;
                self.g.round(q, 12.0, if sel { th.sel } else { th.card });
                self.draw_thumb(it, r(q.x + 6.0, q.y + 6.0, q.w - 12.0, ph - 4.0), 8.0, 34.0);
                if hot && !sel {
                    self.g.round(q, 12.0, th.hover);
                }
                self.g.stroke(q, 12.0, if sel { th.accent } else { th.line }, if sel { 1.5 } else { 1.0 });
                self.g.icon(icon, r(q.x + 8.0, q.y + ph + 7.0, 22.0, 18.0), 14.5, white);
                self.g.text(&it.name, r(q.x + 33.0, q.y + ph + 6.0, q.w - 42.0, 20.0), 13.0, Wt::Semi, Al::L, th.text);
                let s = format!("{} · {}", human(it.size), stamp(it.created));
                self.g.text(&s, r(q.x + 33.0, q.y + ph + 26.0, q.w - 42.0, 18.0), 11.5, Wt::Normal, Al::L, th.sub);
                self.badges(it, q.right() - 12.0, q.y + 12.0);
                r(q.x + 13.0, q.y + 13.0, 22.0, 22.0)
            }
            Kind::Photo => {
                self.draw_thumb(it, q, 8.0, 34.0);
                if sel {
                    self.g.round(q, 8.0, th.accent.a(0.28));
                    self.g.stroke(q, 8.0, th.accent, 3.0);
                } else if hot {
                    self.g.round(q, 8.0, C(0, 0.18));
                }
                self.badges(it, q.right() - 8.0, q.y + 8.0);
                r(q.x + 8.0, q.y + 8.0, 22.0, 22.0)
            }
        };
        if cur && !sel {
            self.g.stroke(q, 8.0, th.accent.a(0.6), 1.0);
        }
        if check.w > 0.0 && (sel || hot) && self.drag != Drag::Items {
            if sel {
                self.g.round(check, 6.0, th.accent);
                self.g.icon('\u{E73E}', check, 12.0, C(0xFFFFFF, 1.0));
            } else {
                self.g.round(check, 6.0, th.card.a(0.92));
                self.g.stroke(check, 6.0, th.sub, 1.2);
            }
            self.on(check, Act::Check(i));
        }
    }
    fn badges(&mut self, it: &Item, right: f32, y: f32) {
        let mut x = right;
        for (on, g, c) in [(it.starred, '\u{E735}', self.th.star), (it.enc, '\u{E72E}', C(0xFFFFFF, 1.0))] {
            if on {
                x -= 22.0;
                let q = r(x, y, 20.0, 20.0);
                self.g.round(q, 10.0, C(0, 0.5));
                self.g.icon(g, q, 11.0, c);
            }
        }
    }

    fn selection_bar(&mut self) {
        let th = self.th;
        let trash = self.view == View::Trash;
        let starred = self.items.iter().filter(|i| self.sel.contains(&i.id)).all(|i| i.starred);
        let label = format!("{} {}", self.sel.len(), t("đã chọn", "selected"));
        let bytes: u64 = self.items.iter().filter(|i| self.sel.contains(&i.id)).map(|i| i.size).sum();
        let label = if bytes > 0 { format!("{label} · {}", human(bytes)) } else { label };
        let mut v: Vec<(char, &str, Act)> = if trash {
            vec![('\u{E7A7}', t("Khôi phục", "Restore"), Act::Restore), ('\u{E74D}', t("Xoá vĩnh viễn", "Delete forever"), Act::PurgeAsk)]
        } else {
            vec![
                ('\u{E8C8}', t(own("Sao chép (Ctrl+C)", "Sao chép (⌘C)"), own("Copy (Ctrl+C)", "Copy (⌘C)")), Act::Copy(false)),
                ('\u{E896}', t("Tải xuống", "Download"), Act::Download(false)),
                (icons::SHARE, t("Chia sẻ", "Share"), Act::ShareAsk),
                if starred {
                    ('\u{E735}', t("Bỏ gắn sao", "Unstar"), Act::Star(false))
                } else {
                    ('\u{E734}', t("Gắn sao", "Star"), Act::Star(true))
                },
                ('\u{E93C}', t("Thêm vào bộ sưu tập", "Add to collection"), Act::AlbumAsk),
                ('\u{E8DE}', t("Chuyển đến", "Move to"), Act::MoveAsk),
                ('\u{E74D}', t("Chuyển vào thùng rác", "Move to trash"), Act::Trash),
            ]
        };
        if self.guest.is_some() {
            v.truncate(2);
            v.push((UPLOAD, t("Lưu vào kho của tôi", "Save to my library"), Act::ShareSave));
        }
        v.push(('\u{E8BB}', t("Bỏ chọn", "Clear selection"), Act::Unselect));
        let lw = self.g.width(&label, 13.5, Wt::Semi) + 30.0;
        let w = lw + v.len() as f32 * 40.0 + 10.0;
        let c = self.content();
        let q = r(c.x + (c.w - w) / 2.0, self.h - 66.0, w, 48.0);
        self.g.shadow(q, 14.0, 16.0, 0.35);
        self.g.round(q, 14.0, th.card);
        self.g.stroke(q, 14.0, th.line, 1.0);
        self.on(q, Act::Nothing);
        self.g.text(&label, r(q.x + 18.0, q.y, lw, q.h), 13.5, Wt::Semi, Al::L, th.text);
        self.say(r(q.x + 18.0, q.y, lw, q.h), &label);
        for (i, (g, s, a)) in v.into_iter().enumerate() {
            let c = if matches!(a, Act::Trash | Act::PurgeAsk) { th.danger } else { th.text };
            self.icon_btn(r(q.x + lw + i as f32 * 40.0, q.y + 6.0, 36.0, 36.0), g, s, a, c);
        }
    }

    fn panel_rect(&self) -> R {
        let n = self.transfers.rows.len().min(6) as f32;
        let h = (58.0 + n * 58.0).min(self.h - TB - 90.0);
        let up = if self.sel.is_empty() { 16.0 } else { 78.0 };
        r(self.w - 396.0, self.h - h - up, 380.0, h)
    }
    fn draw_panel(&mut self) {
        let th = self.th;
        let l = self.transfers.clone();
        let q = self.panel_rect();
        self.g.shadow(q, 14.0, 18.0, 0.35);
        self.g.round(q, 14.0, th.card);
        self.g.stroke(q, 14.0, th.line, 1.0);
        self.on(q, Act::Nothing);
        let left = l.active + l.queued;
        let speed: u64 = l.rows.iter().map(|x| x.speed).sum();
        let head = if l.flood_secs > 0 {
            let s = rest(l.flood_secs);
            if speed > 0 { format!("{s} · {}/s", human(speed)) } else { s }
        } else if left > 0 {
            format!("{} {left} {} · {}/s", t("Đang truyền", "Transferring"), t("file", if left == 1 { "file" } else { "files" }), human(speed))
        } else if l.failed > 0 {
            format!("{} {}", l.failed, t("file lỗi", "failed"))
        } else if l.paused > 0 {
            paused_text(l.paused)
        } else {
            t("Đã xong", "All done").into()
        };
        self.g.text(&head, r(q.x + 18.0, q.y, q.w - 126.0, 48.0), if l.flood_secs > 0 { 13.0 } else { 14.0 }, Wt::Semi, Al::L, if l.flood_secs > 0 { th.star } else { th.text });
        self.say(r(q.x + 18.0, q.y, q.w - 140.0, 48.0), &head);
        let mut x = q.right() - 42.0;
        self.icon_btn(r(x, q.y + 8.0, 32.0, 32.0), '\u{E70D}', t("Thu gọn", "Collapse"), Act::Panel, th.sub);
        if l.done > 0 {
            x -= 34.0;
            self.icon_btn(r(x, q.y + 8.0, 32.0, 32.0), '\u{E75C}', t("Xoá mục đã xong", "Clear finished"), Act::ClearDone, th.sub);
        }
        // With nothing moving, going on is the one thing to do here, so it gets a real button.
        if left == 0 && l.paused > 0 {
            let s = t("Tiếp tục", "Resume");
            let w = self.g.width(s, 13.5, Wt::Semi) + 46.0;
            self.button(r(x - w - 6.0, q.y + 9.0, w, 30.0), Some('\u{E768}'), s, true, false, Act::Resume(None));
        }
        x -= 34.0;
        if left > 0 {
            self.icon_btn(r(x, q.y + 8.0, 32.0, 32.0), '\u{E769}', t("Tạm dừng tất cả", "Pause all"), Act::Pause(None), th.sub);
        } else if l.paused == 0 && l.failed > 0 {
            self.icon_btn(r(x, q.y + 8.0, 32.0, 32.0), '\u{E768}', t("Tiếp tục tất cả", "Resume all"), Act::Resume(None), th.sub);
        }
        let area = r(q.x, q.y + 48.0, q.w, q.h - 54.0);
        self.panel_scroll = self.panel_scroll.min((l.rows.len() as f32 * 58.0 - area.h).max(0.0));
        self.push_clip(area);
        for (i, x) in l.rows.iter().enumerate() {
            let y = area.y + i as f32 * 58.0 - self.panel_scroll;
            if y > area.bottom() || y < area.y - 58.0 {
                continue;
            }
            let c = match x.state {
                TState::Done => th.ok,
                TState::Failed => th.danger,
                TState::Running => th.accent,
                _ => th.sub,
            };
            let ic = r(q.x + 14.0, y + 9.0, 34.0, 34.0);
            self.g.round(ic, 9.0, c.a(0.14));
            self.g.icon(if x.state == TState::Done { '\u{E73E}' } else if x.up { UPLOAD } else { '\u{E896}' }, ic, 14.0, c);
            self.g.text(&x.name, r(q.x + 58.0, y + 6.0, q.w - 140.0, 18.0), 13.0, Wt::Semi, Al::L, th.text);
            let sub = match x.state {
                TState::Running if x.done == 0 => t("Đang chuẩn bị…", "Preparing…").into(),
                TState::Running if x.up && x.done >= x.size => format!("{} · {}", human(x.size), t("Đã tải lên, chờ Telegram nhận", "Uploaded, waiting for Telegram")),
                TState::Running => format!("{} / {} · {}/s", human(x.done), human(x.size), human(x.speed)),
                TState::Queued => t("Đang chờ", "Queued").into(),
                TState::Paused => format!("{} · {}", t("Tạm dừng", "Paused"), human(x.done)),
                TState::Done if x.at > 0 => format!("{} · {}", human(x.size), stamp(x.at)),
                TState::Done => human(x.size),
                TState::Failed => x.error.clone(),
            };
            self.g.text(&sub, r(q.x + 58.0, y + 24.0, q.w - 140.0, 16.0), 11.5, Wt::Normal, Al::L, if x.state == TState::Failed { th.danger } else { th.sub });
            self.say(r(q.x + 58.0, y + 6.0, q.w - 140.0, 34.0), &format!("{}: {sub}", x.name));
            if matches!(x.state, TState::Running | TState::Paused) {
                let b = r(q.x + 58.0, y + 45.0, q.w - 76.0, 4.0);
                self.g.round(b, 2.0, th.line);
                let p = (x.done as f32 / x.size.max(1) as f32).min(1.0);
                self.g.round(r(b.x, b.y, (b.w * p).max(4.0), b.h), 2.0, c);
            }
            let b1 = r(q.right() - 74.0, y + 8.0, 30.0, 30.0);
            let b2 = r(q.right() - 42.0, y + 8.0, 30.0, 30.0);
            match x.state {
                TState::Running | TState::Queued => self.icon_btn(b1, '\u{E769}', t("Tạm dừng", "Pause"), Act::Pause(Some(x.id)), th.sub),
                TState::Paused => self.icon_btn(b1, '\u{E768}', t("Tiếp tục", "Resume"), Act::Resume(Some(x.id)), th.sub),
                TState::Failed => self.icon_btn(b1, '\u{E72C}', t("Thử lại", "Retry"), Act::Resume(Some(x.id)), th.sub),
                TState::Done => {}
            }
            if x.state != TState::Done {
                self.icon_btn(b2, '\u{E711}', t("Huỷ", "Cancel"), Act::Cancel(x.id), th.sub);
            }
        }
        self.pop_clip();
    }

    fn draw_menu(&mut self) {
        let th = self.th;
        let all = r(0.0, 0.0, self.w, self.h);
        self.on(all, Act::CloseMenu);
        let Some(m) = self.menu.take() else { return };
        let mut w: f32 = 190.0;
        let mut h = 12.0;
        for i in &m.items {
            h += if i.is_some() { 34.0 } else { 9.0 };
            if let Some(i) = i {
                w = w.max(self.g.width(&i.label, 13.5, Wt::Normal) + 66.0);
            }
        }
        w = w.min(360.0);
        let q = r(m.x.min(self.w - w - 8.0).max(8.0), m.y.min(self.h - h - 8.0).max(8.0), w, h);
        self.g.shadow(q, 12.0, 16.0, 0.35);
        self.g.round(q, 12.0, th.card);
        self.g.stroke(q, 12.0, th.line, 1.0);
        self.on(q, Act::Nothing);
        // Reset before computing the hot area, because `hot` depends on whether a menu is open.
        self.menu = Some(m);
        let m = self.menu.as_ref().unwrap().items.iter().map(|i| i.as_ref().map(|i| (i.icon, i.label.clone(), i.act.clone(), i.danger))).collect::<Vec<_>>();
        let mut y = q.y + 6.0;
        for i in m {
            let Some((icon, label, act, danger)) = i else {
                self.g.line(q.x + 12.0, y + 4.5, q.right() - 12.0, y + 4.5, th.line, 1.0);
                y += 9.0;
                continue;
            };
            let e = r(q.x + 6.0, y, q.w - 12.0, 34.0);
            let c = if danger { th.danger } else { th.text };
            if self.hot(e) {
                self.g.round(e, 7.0, if danger { th.danger.a(0.14) } else { th.hover });
            }
            self.g.icon(icon, r(e.x + 6.0, e.y, 24.0, e.h), 14.0, c);
            self.g.text(&label, r(e.x + 38.0, e.y, e.w - 44.0, e.h), 13.5, Wt::Normal, Al::L, c);
            self.ctl(e, act, Role::MenuItem, &label, None);
            y += 34.0;
        }
    }

    fn draw_toasts(&mut self) {
        let th = self.th;
        let now = Instant::now();
        self.toasts.retain(|t| t.until > now);
        let mut y = self.h - if self.sel.is_empty() { 66.0 } else { 122.0 };
        let list: Vec<(bool, String, Option<(String, Act)>)> =
            self.toasts.iter().rev().map(|t| (t.ok, t.text.clone(), t.act.clone())).collect();
        let level = std::mem::replace(&mut self.level, 9);
        for (ok, s, a) in list {
            let bw = a.as_ref().map_or(0.0, |a| self.g.width(&a.0, 13.0, Wt::Semi) + 28.0);
            let w = (self.g.width(&s, 13.5, Wt::Normal) + 62.0 + bw).min(self.w - 60.0);
            let q = r((self.w - w) / 2.0, y, w, 44.0);
            self.g.shadow(q, 12.0, 14.0, 0.35);
            self.g.round(q, 12.0, C(0x222938, 1.0));
            self.g.stroke(q, 12.0, C(0xFFFFFF, 0.08), 1.0);
            self.on(q, Act::Nothing);
            self.g.icon(if ok { '\u{E73E}' } else { '\u{E783}' }, r(q.x + 12.0, q.y, 24.0, q.h), 14.0, if ok { theme::DARK.ok } else { theme::DARK.danger });
            self.g.text(&s, r(q.x + 44.0, q.y, q.w - 56.0 - bw, q.h), 13.5, Wt::Normal, Al::L, C(0xFFFFFF, 1.0));
            if let Some((l, act)) = a {
                let b = r(q.right() - bw - 6.0, q.y + 6.0, bw, 32.0);
                if b.has(self.m.0, self.m.1) {
                    self.g.round(b, 8.0, C(0xFFFFFF, 0.1));
                }
                self.g.text(&l, b, 13.0, Wt::Semi, Al::C, C(0x7DB2FF, 1.0));
                self.ctl(b, act, Role::Button, &l, None);
            }
            y -= 52.0;
        }
        self.level = level;
        let _ = th;
    }

    /// Drag label, file opening progress, tooltip.
    fn draw_float(&mut self) {
        let th = self.th;
        if let Some((_, name, d, n)) = self.opening.clone() {
            let q = r((self.w - 340.0) / 2.0, TB + 8.0, 340.0, 46.0);
            self.g.shadow(q, 12.0, 12.0, 0.3);
            self.g.round(q, 12.0, th.card);
            self.g.stroke(q, 12.0, th.line, 1.0);
            self.g.text(&format!("{} {name}", if self.copying.is_some() { t("Đang sao chép", "Copying") } else { t("Đang mở", "Opening") }), r(q.x + 16.0, q.y + 4.0, q.w - 32.0, 26.0), 13.0, Wt::Normal, Al::L, th.text);
            let b = r(q.x + 16.0, q.y + 33.0, q.w - 32.0, 4.0);
            self.g.round(b, 2.0, th.line);
            self.g.round(r(b.x, b.y, (b.w * d as f32 / n.max(1) as f32).max(4.0), 4.0), 2.0, th.accent);
        }
        if self.drag == Drag::Items {
            let one = self.items.iter().find(|i| self.sel.contains(&i.id)).map_or(String::new(), |i| i.name.clone());
            let s = if self.sel.len() == 1 { one } else { format!("{} {}", self.sel.len(), t("mục", "items")) };
            let w = (self.g.width(&s, 13.0, Wt::Semi) + 28.0).min(280.0);
            let q = r(self.m.0 + 14.0, self.m.1 + 10.0, w, 32.0);
            self.g.shadow(q, 9.0, 10.0, 0.3);
            self.g.round(q, 9.0, th.accent);
            self.g.text(&s, r(q.x + 14.0, q.y, q.w - 26.0, q.h), 13.0, Wt::Semi, Al::L, C(0xFFFFFF, 1.0));
        }
        if let Some((q, s)) = self.tip.clone() {
            if self.tip_at.0 != q {
                self.tip_at = (q, Instant::now());
            }
            if self.tip_at.1.elapsed().as_millis() > 450 && !s.is_empty() && self.drag == Drag::None {
                let w = (self.g.width(&s, 12.0, Wt::Normal) + 20.0).min(420.0);
                let y = if q.bottom() + 36.0 > self.h { q.y - 34.0 } else { q.bottom() + 6.0 };
                let b = r((q.x + q.w / 2.0 - w / 2.0).clamp(6.0, (self.w - w - 6.0).max(6.0)), y, w, 28.0);
                self.g.shadow(b, 7.0, 8.0, 0.25);
                self.g.round(b, 7.0, C(0x222938, 1.0));
                self.g.text(&s, r(b.x + 10.0, b.y, b.w - 18.0, b.h), 12.0, Wt::Normal, Al::L, C(0xFFFFFF, 1.0));
            }
        } else {
            self.tip_at.0 = R::default();
        }
    }
}

/// (year, month, day) in local time.
fn civil(ts: i64) -> (i64, u32, u32) {
    let z = (ts + win::tz_offset()).div_euclid(86400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + (m <= 2) as i64, m, (doy - (153 * mp + 2) / 5 + 1) as u32)
}
fn month(ts: i64) -> (i64, u32) {
    let c = civil(ts);
    (c.0, c.1)
}
pub fn date(ts: i64) -> String {
    let (y, m, d) = civil(ts);
    format!("{d:02}/{m:02}/{y}")
}
/// "3 files paused".
pub fn paused_text(n: u32) -> String {
    format!("{n} {}", t("file đang tạm dừng", if n == 1 { "file paused" } else { "files paused" }))
}
/// Telegram wants a pause of this many seconds.
pub fn rest(secs: i64) -> String {
    if secs < 60 {
        return format!("{} {secs}s", t("Telegram cho nghỉ", "Telegram asked for a break of"));
    }
    let s = stamp(now() + secs);
    format!("{} {}", t("Telegram cho nghỉ, tự chạy tiếp lúc", "Telegram break, continues at"), &s[s.len() - 5..])
}
/// Date and time of day.
pub fn stamp(ts: i64) -> String {
    let s = (ts + win::tz_offset()).rem_euclid(86400);
    format!("{} {:02}:{:02}", date(ts), s / 3600, s / 60 % 60)
}

#[cfg(test)]
mod tests {
    #[test]
    fn dates() {
        let d = |t: i64| super::civil(t - super::win::tz_offset());
        assert_eq!(d(0), (1970, 1, 1));
        assert_eq!(d(951_782_400), (2000, 2, 29));
        assert_eq!(d(1_798_675_200), (2026, 12, 31));
        assert_eq!(super::stamp(1_798_675_200 + 15 * 3600 + 32 * 60 + 59 - super::win::tz_offset()), "31/12/2026 15:32");
    }
}
