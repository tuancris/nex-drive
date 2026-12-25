//! AppKit: the window with its own title bar, menus, menu bar item, single instance, file pickers, clipboard.
use crate::account::root;
use crate::ui::{Act, Screen, Ui};
use crate::view::View;
use crate::a11y;
use block2::RcBlock;
use dispatch2::DispatchQueue;
use nex_core::Cmd;
use nex_core::lang::t;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, ProtocolObject, Sel};
use objc2::{AnyThread, ClassType, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_user_notifications::*;
use std::cell::{Cell, RefCell};
use std::io::{Read as _, Write as _};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

const TICK: f64 = 0.12;
/// Nothing needs drawing while the window is hidden.
const TICK_HIDDEN: f64 = 1.0;
const ID: &str = "io.github.tuancris.nexdrive";

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
    static VIEW: RefCell<Option<Retained<View>>> = const { RefCell::new(None) };
    static APP: RefCell<Option<Retained<Delegate>>> = const { RefCell::new(None) };
    static STATUS: RefCell<Option<Retained<NSStatusItem>>> = const { RefCell::new(None) };
    static TIMER: RefCell<Option<Retained<NSTimer>>> = const { RefCell::new(None) };
    /// Keeps macOS from slowing the app down while files are moving.
    static BUSY: RefCell<Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>> = const { RefCell::new(None) };
    static LOAD: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    /// A system dialog is open.
    static MODAL: Cell<bool> = const { Cell::new(false) };
    /// Hide the window once it has left full screen.
    static HIDE_LATER: Cell<bool> = const { Cell::new(false) };
}

/// System dialogs run their own event loop and call back into the app, so actions that open one run while `Ui` is
/// borrowed; events nested inside that period are ignored.
pub fn with<T>(f: impl FnOnce(&mut Ui) -> T) -> Option<T> {
    UI.with(|u| u.try_borrow_mut().ok().and_then(|mut u| u.as_mut().map(f)))
}
/// Runs a handler on `Ui`, then redraws.
pub fn go(f: impl FnOnce(&mut Ui)) {
    if with(f).is_some() {
        redraw(Win);
    }
}
pub fn view() -> Option<Retained<View>> {
    VIEW.with(|v| v.borrow().clone())
}
fn window() -> Option<Retained<NSWindow>> {
    view()?.window()
}
fn main_thread() -> MainThreadMarker {
    MainThreadMarker::new().expect("main thread")
}
fn app() -> Retained<NSApplication> {
    NSApplication::sharedApplication(main_thread())
}
/// Runs on the main thread, after the current event.
fn later(f: impl FnOnce() + Send + 'static) {
    DispatchQueue::main().exec_async(f)
}
fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

/// The window, as the shared code knows it. There is only one.
#[derive(Clone, Copy)]
pub struct Win;
pub fn number(_: Win) -> isize {
    0
}
fn full_screen() -> bool {
    window().is_some_and(|w| w.styleMask().contains(NSWindowStyleMask::FullScreen))
}
/// Space that the window buttons take at the left and right of the title bar.
pub fn caption(_: Win) -> (f32, f32) {
    (if full_screen() { 0.0 } else { 72.0 }, 0.0)
}
/// Size of the contents in points.
pub fn size(_: Win) -> (f32, f32) {
    view().map(|v| v.bounds().size).map_or((0.0, 0.0), |s| (s.width as f32, s.height as f32))
}

/// From any thread: makes the window look at its messages.
pub fn wake(_: isize) {
    later(|| go(|u| u.pump()));
}
pub fn redraw(_: Win) {
    if !MODAL.get()
        && let Some(v) = view()
    {
        v.invalidate()
    }
}
pub fn redraw_soon() {
    later(|| redraw(Win))
}
/// VoiceOver wants something done.
pub fn a11y_asked() {
    later(|| {
        for q in a11y::requests() {
            go(|u| u.a11y_action(q));
        }
    })
}

pub enum Show {
    Min,
    Toggle,
}
pub fn show(_: Win, s: Show) {
    later(move || {
        let Some(w) = window() else { return };
        match s {
            Show::Min => w.miniaturize(None),
            Show::Toggle => w.zoom(None),
        }
    })
}
/// What the red button does: hide, or quit.
pub fn close(_: Win) {
    later(|| {
        if let Some(w) = window() {
            w.performClose(None)
        }
    })
}
/// A double click on the title bar does what the user chose in System Settings.
pub fn title_clicked() {
    let v = NSUserDefaults::standardUserDefaults().stringForKey(&ns("AppleActionOnDoubleClick")).map(|s| s.to_string());
    match v.as_deref() {
        Some("Minimize") => show(Win, Show::Min),
        Some("None") => {}
        _ => show(Win, Show::Toggle),
    }
}
pub fn visible(_: Win) -> bool {
    window().is_some_and(|w| w.isVisible() && !w.isMiniaturized())
}
#[allow(deprecated)] // the replacement needs macOS 14
fn front(app: &NSApplication) {
    app.activateIgnoringOtherApps(true);
}
fn reveal() {
    let Some(w) = window() else { return };
    HIDE_LATER.set(false);
    let a = app();
    a.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    a.unhide(None);
    if w.isMiniaturized() {
        w.deminiaturize(None);
    }
    w.makeKeyAndOrderFront(None);
    front(&a);
    ticking(TICK);
    redraw(Win);
}
fn hide() {
    let Some(w) = window() else { return };
    if full_screen() {
        // A window that disappears in full screen would leave an empty space behind.
        HIDE_LATER.set(true);
        return w.toggleFullScreen(None);
    }
    w.orderOut(None);
    app().setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    ticking(TICK_HIDDEN);
    with(|u| {
        u.rest();
        if !u.cfg.tray_told {
            u.cfg.tray_told = true;
            u.cfg.save();
            let s = t("NexDrive vẫn chạy trên thanh menu. Bấm vào biểu tượng ở đó để mở lại hoặc thoát.", "NexDrive keeps running in the menu bar. Click its icon there to open or quit.");
            notify(Win, "NexDrive", s);
        }
    });
}
fn ticking(every: f64) {
    let block = RcBlock::new(|_| tick());
    let t = unsafe { NSTimer::timerWithTimeInterval_repeats_block(every, true, &block) };
    t.setTolerance(every / 10.0);
    unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&t, NSRunLoopCommonModes) };
    if let Some(old) = TIMER.replace(Some(t)) {
        old.invalidate();
    }
}
fn tick() {
    if visible(Win) && with(|u| u.wants_tick()).unwrap_or(false) {
        redraw(Win);
    }
    // Messages that arrive while a system dialog is open are picked up on a later tick.
    let moving = with(|u| {
        u.pump_if_any();
        u.tick();
        u.load().0 > 0
    });
    if let Some(moving) = moving
        && moving != BUSY.with(|b| b.borrow().is_some())
    {
        let p = NSProcessInfo::processInfo();
        let why = NSActivityOptions::UserInitiatedAllowingIdleSystemSleep;
        let old = BUSY.replace(moving.then(|| p.beginActivityWithOptions_reason(why, &ns("Transferring files"))));
        if let Some(o) = old {
            unsafe { p.endActivity(&o) }
        }
    }
}
/// Ends the app the way that lets [`run`] return.
pub fn quit() {
    later(|| {
        let a = app();
        a.stop(None);
        // `stop` takes effect after the next event.
        let e = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
            NSEventType::ApplicationDefined,
            NSPoint::default(),
            NSEventModifierFlags::empty(),
            0.0,
            0,
            None,
            0,
            0,
            0,
        );
        if let Some(e) = e {
            a.postEvent_atStart(&e, true);
        }
    })
}

// ---- menu bar item and notifications ----

/// `(files waiting or moving, files paused)`.
fn tip_text((left, paused): (usize, usize)) -> String {
    match left {
        0 if paused > 0 => format!("NexDrive · {}", crate::ui::paused_text(paused as u32)),
        0 => "NexDrive".into(),
        1 => format!("NexDrive · {}", t("còn 1 file", "1 file left")),
        n => format!("NexDrive · {}", t("còn {} file", "{} files left").replace("{}", &n.to_string())),
    }
}
/// The logo in one color, which macOS adapts to the menu bar.
const MARK: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="18" height="18" viewBox="0 0 18 18"><path fill="#000" fill-rule="evenodd" d="M5.4 1.5h7.2a3.9 3.9 0 0 1 3.9 3.9v7.2a3.9 3.9 0 0 1-3.9 3.9H5.4a3.9 3.9 0 0 1-3.9-3.9V5.4a3.9 3.9 0 0 1 3.9-3.9ZM5.4 13.1h1.9V8.2l3.5 4.9h1.8V4.9h-1.9v4.9L7.2 4.9H5.4Z"/></svg>"##;
/// Adds or removes the item in the menu bar.
pub fn tray(_: Win, on: bool) {
    let bar = NSStatusBar::systemStatusBar();
    if let Some(old) = STATUS.take() {
        bar.removeStatusItem(&old);
    }
    if !on {
        return;
    }
    let mtm = main_thread();
    let i = bar.statusItemWithLength(NSSquareStatusItemLength);
    if let Some(b) = i.button(mtm) {
        if let Some(img) = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(MARK.as_bytes())) {
            img.setSize(NSSize::new(18.0, 18.0));
            img.setTemplate(true);
            b.setImage(Some(&img));
        }
        b.setToolTip(Some(&ns(&tip_text(LOAD.get()))));
    }
    // Filled in each time it opens.
    let m = NSMenu::new(mtm);
    m.setAutoenablesItems(false);
    APP.with(|d| m.setDelegate(d.borrow().as_deref().map(ProtocolObject::from_ref)));
    i.setMenu(Some(&m));
    STATUS.set(Some(i));
}
pub fn tray_tip(_: Win, load: (usize, usize)) {
    if LOAD.replace(load) != load {
        STATUS.with(|s| {
            if let Some(b) = s.borrow().as_ref().and_then(|s| s.button(main_thread())) {
                b.setToolTip(Some(&ns(&tip_text(load))));
            }
        })
    }
}
/// A notification from macOS, which asks the user for permission the first time.
pub fn notify(_: Win, title: &str, text: &str) {
    // Only apps in a bundle can have notifications.
    if crate::update::bundle().is_none() || NSBundle::mainBundle().bundleIdentifier().is_none() {
        return;
    }
    let c = UNMutableNotificationContent::new();
    c.setTitle(&ns(title));
    c.setBody(&ns(text));
    let q = UNNotificationRequest::requestWithIdentifier_content_trigger(&NSUUID::UUID().UUIDString(), &c, None);
    let center = UNUserNotificationCenter::currentNotificationCenter();
    APP.with(|d| center.setDelegate(d.borrow().as_deref().map(ProtocolObject::from_ref)));
    let to = center.clone();
    let ready = RcBlock::new(move |ok: objc2::runtime::Bool, _: *mut NSError| {
        if ok.as_bool() {
            to.addNotificationRequest_withCompletionHandler(&q, None);
        }
    });
    center.requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound, &ready);
}

// ---- menus ----

const OPEN: isize = 1;
const PAUSE: isize = 2;
const RESUME: isize = 3;
const QUIT: isize = 4;
const SETTINGS: isize = 5;
const UPLOAD: isize = 6;
const DOWNLOAD: isize = 7;
const NEW_FOLDER: isize = 8;
const FIND: isize = 9;
const SYNC: isize = 10;
const ABOUT: isize = 11;

fn chosen(tag: isize) {
    let key = |c: char, shift| go(|u| u.key(c as u16, true, shift));
    match tag {
        OPEN => reveal(),
        PAUSE => go(|u| u.send_all(Cmd::Pause(None))),
        RESUME => go(|u| u.send_all(Cmd::Resume(None))),
        QUIT => quit(),
        SETTINGS | ABOUT => {
            reveal();
            go(|u| {
                if matches!(u.screen, Screen::Main) && u.modal.is_none() {
                    u.act(Act::Settings)
                }
            })
        }
        UPLOAD => key('U', false),
        DOWNLOAD => key('D', false),
        NEW_FOLDER => key('N', true),
        FIND => key('F', false),
        SYNC => go(|u| u.key(0x74, false, false)),
        _ => {}
    }
}
fn item(m: &NSMenu, title: &str, action: Option<Sel>, key: &str) -> Retained<NSMenuItem> {
    unsafe { m.addItemWithTitle_action_keyEquivalent(&ns(title), action, &ns(key)) }
}
/// An item that ends up in [`chosen`].
fn own_item(m: &NSMenu, title: &str, tag: isize, key: &str) -> Retained<NSMenuItem> {
    let i = item(m, title, Some(sel!(chosen:)), key);
    i.setTag(tag);
    APP.with(|d| unsafe { i.setTarget(d.borrow().as_deref().map(|d| d as &AnyObject)) });
    i
}
fn line(m: &NSMenu) {
    m.addItem(&NSMenuItem::separatorItem(main_thread()));
}
/// The language changed.
pub fn relabel(_: Win) {
    let mtm = main_thread();
    let bar = NSMenu::new(mtm);
    let sub = |title: &str| {
        let m = NSMenu::initWithTitle(NSMenu::alloc(mtm), &ns(title));
        item(&bar, title, None, "").setSubmenu(Some(&m));
        m
    };
    let a = app();
    let m = sub("NexDrive");
    own_item(&m, t("Giới thiệu NexDrive", "About NexDrive"), ABOUT, "");
    line(&m);
    own_item(&m, t("Cài đặt…", "Settings…"), SETTINGS, ",");
    line(&m);
    item(&m, t("Ẩn NexDrive", "Hide NexDrive"), Some(sel!(hide:)), "h");
    let i = item(&m, t("Ẩn các app khác", "Hide Others"), Some(sel!(hideOtherApplications:)), "h");
    i.setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Option);
    item(&m, t("Hiện tất cả", "Show All"), Some(sel!(unhideAllApplications:)), "");
    line(&m);
    own_item(&m, t("Thoát NexDrive", "Quit NexDrive"), QUIT, "q");

    let m = sub(t("Tệp", "File"));
    own_item(&m, t("Tải file lên…", "Upload Files…"), UPLOAD, "u");
    own_item(&m, t("Tải xuống", "Download"), DOWNLOAD, "d");
    own_item(&m, t("Thư mục mới", "New Folder"), NEW_FOLDER, "N");
    line(&m);
    item(&m, t("Đóng cửa sổ", "Close Window"), Some(sel!(performClose:)), "w");

    let m = sub(t("Sửa", "Edit"));
    item(&m, t("Cắt", "Cut"), Some(sel!(cut:)), "x");
    item(&m, t("Sao chép", "Copy"), Some(sel!(copy:)), "c");
    item(&m, t("Dán", "Paste"), Some(sel!(paste:)), "v");
    item(&m, t("Chọn tất cả", "Select All"), Some(sel!(selectAll:)), "a");
    line(&m);
    own_item(&m, t("Tìm…", "Find…"), FIND, "f");

    let m = sub(t("Xem", "View"));
    own_item(&m, t("Đồng bộ", "Sync"), SYNC, "r");
    line(&m);
    let i = item(&m, t("Toàn màn hình", "Enter Full Screen"), Some(sel!(toggleFullScreen:)), "f");
    i.setKeyEquivalentModifierMask(NSEventModifierFlags::Command | NSEventModifierFlags::Control);

    let m = sub(t("Cửa sổ", "Window"));
    item(&m, t("Thu nhỏ", "Minimize"), Some(sel!(performMiniaturize:)), "m");
    item(&m, t("Phóng to", "Zoom"), Some(sel!(performZoom:)), "");
    line(&m);
    item(&m, t("Đưa tất cả ra trước", "Bring All to Front"), Some(sel!(arrangeInFront:)), "");
    a.setMainMenu(Some(&bar));
    a.setWindowsMenu(Some(&m));
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NexDriveApp"]
    struct Delegate;

    impl Delegate {
        #[unsafe(method(chosen:))]
        fn chosen(&self, i: &NSMenuItem) {
            chosen(i.tag())
        }
        #[unsafe(method(themeChanged:))]
        fn theme_changed(&self, _: &NSNotification) {
            // The setting is written a moment after the announcement.
            let _ = DispatchQueue::main().after(dispatch2::DispatchTime::NOW.time(200_000_000), || go(|u| u.retheme()));
        }
    }

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        /// The Dock icon was clicked, or the app was opened again.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopen(&self, _: &NSApplication, _: bool) -> bool {
            reveal();
            false
        }
        /// Files dropped on the Dock icon, or opened with this app.
        #[unsafe(method(application:openURLs:))]
        fn open(&self, _: &NSApplication, urls: &NSArray<NSURL>) {
            let f: Vec<PathBuf> = urls.iter().filter(|u| u.isFileURL()).filter_map(|u| path_of(&u)).collect();
            if !f.is_empty() {
                receive(f, 50);
                reveal();
            }
        }
        /// Logging out, or Quit in the Dock.
        #[unsafe(method(applicationWillTerminate:))]
        fn terminating(&self, _: &NSNotification) {
            finish();
        }
        #[unsafe(method(applicationSupportsSecureRestorableState:))]
        fn secure_state(&self, _: &NSApplication) -> bool {
            true
        }
    }

    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowShouldClose:))]
        fn should_close(&self, _: &NSWindow) -> bool {
            match with(|u| u.cfg.tray.unwrap_or(true)) {
                Some(true) => hide(),
                Some(false) => quit(),
                // A system dialog is open.
                None => {}
            }
            false
        }
        #[unsafe(method(windowDidResize:))]
        fn resized(&self, _: &NSNotification) {
            lights();
        }
        #[unsafe(method(windowDidBecomeKey:))]
        fn focused(&self, _: &NSNotification) {
            lights();
            a11y::focus(true);
            redraw(Win);
        }
        #[unsafe(method(windowDidResignKey:))]
        fn unfocused(&self, _: &NSNotification) {
            a11y::focus(false);
        }
        #[unsafe(method(windowDidEnterFullScreen:))]
        fn entered(&self, _: &NSNotification) {
            redraw(Win);
        }
        #[unsafe(method(windowDidExitFullScreen:))]
        fn exited(&self, _: &NSNotification) {
            lights();
            redraw(Win);
            if HIDE_LATER.replace(false) {
                hide();
            }
        }
        #[unsafe(method(windowDidMiniaturize:))]
        fn small(&self, _: &NSNotification) {
            ticking(TICK_HIDDEN);
        }
        #[unsafe(method(windowDidDeminiaturize:))]
        fn back(&self, _: &NSNotification) {
            ticking(TICK);
            redraw(Win);
        }
    }

    unsafe impl NSMenuDelegate for Delegate {
        #[unsafe(method(menuNeedsUpdate:))]
        fn fill(&self, m: &NSMenu) {
            let (moving, paused) = with(|u| u.load()).unwrap_or_default();
            m.removeAllItems();
            if moving + paused > 0 {
                item(m, tip_text((moving, paused)).trim_start_matches("NexDrive · "), None, "").setEnabled(false);
                line(m);
            }
            own_item(m, t("Mở NexDrive", "Open NexDrive"), OPEN, "");
            line(m);
            own_item(m, t("Tạm dừng truyền file", "Pause transfers"), PAUSE, "").setEnabled(moving > 0);
            own_item(m, t("Tiếp tục truyền file", "Resume transfers"), RESUME, "").setEnabled(paused > 0);
            line(m);
            own_item(m, t("Thoát", "Quit"), QUIT, "");
        }
    }

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn clicked(&self, _: &UNUserNotificationCenter, _: &UNNotificationResponse, done: &block2::DynBlock<dyn Fn()>) {
            later(reveal);
            done.call(());
        }
    }
);

/// Tries again while a system dialog is open.
fn receive(f: Vec<PathBuf>, tries: u32) {
    let copy = f.clone();
    if with(|u| u.receive(f)).is_none() && tries > 0 {
        let _ = DispatchQueue::main().after(dispatch2::DispatchTime::NOW.time(200_000_000), move || receive(copy, tries - 1));
    }
    redraw(Win);
}

// ---- one running copy ----

/// Copies with another data folder, and the demo, are separate apps.
fn instance(demo: bool) -> u64 {
    let s = format!("{}|{demo}", root().display());
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}
/// In the user's own temporary folder, because the path of a socket must be short.
fn socket(demo: bool) -> PathBuf {
    std::env::temp_dir().join(format!("nexdrive-{:x}.sock", instance(demo)))
}
/// Held until the process ends.
fn lock(demo: bool) -> bool {
    use std::os::fd::IntoRawFd;
    let _ = std::fs::create_dir_all(root());
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(root().join(if demo { "demo.lock" } else { "app.lock" }));
    // Without a place to keep a lock there is nothing to protect either.
    let Ok(f) = f else { return true };
    let fd = f.into_raw_fd();
    let ok = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) } == 0;
    if !ok {
        unsafe { libc::close(fd) };
    }
    ok
}
/// `true`: NexDrive is already running and took over, so this process should exit.
pub fn hand_over(demo: bool, hidden: bool, files: &[PathBuf]) -> bool {
    // The other copy may still be starting or closing (an update restarts the app), so try for a while.
    for _ in 0..100 {
        if lock(demo) {
            return false;
        }
        if hidden || offer(&socket(demo), files).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    true
}
fn offer(at: &Path, files: &[PathBuf]) -> std::io::Result<()> {
    let mut s = UnixStream::connect(at)?;
    s.set_read_timeout(Some(Duration::from_secs(3)))?;
    s.write_all(&files.iter().map(|f| f.as_os_str().as_bytes()).collect::<Vec<_>>().join(&0))?;
    s.shutdown(std::net::Shutdown::Write)?;
    s.read_exact(&mut [0])
}
fn listen(at: PathBuf, got: impl Fn(Vec<PathBuf>) -> bool + Send + 'static) -> std::io::Result<()> {
    let _ = std::fs::remove_file(&at);
    let l = UnixListener::bind(&at)?;
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let mut b = vec![];
            let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
            if (&s).take(4 << 20).read_to_end(&mut b).is_err() {
                continue;
            }
            let f = b.split(|c| *c == 0).filter(|p| !p.is_empty()).map(|p| std::ffi::OsString::from_vec(p.to_vec()).into()).collect();
            if got(f) {
                let _ = s.write_all(&[1]);
            }
        }
    });
    Ok(())
}

// ---- open at login, installed copy ----

fn agent() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(format!("Library/LaunchAgents/{ID}.plist")))
}
fn agent_text() -> Option<String> {
    let exe = std::env::current_exe().ok()?.display().to_string().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    Some(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{ID}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{exe}</string>
		<string>--hidden</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
	<key>ProcessType</key>
	<string>Interactive</string>
	<key>AssociatedBundleIdentifiers</key>
	<string>{ID}</string>
</dict>
</plist>
"#
    ))
}
pub fn autostart() -> bool {
    agent().and_then(|p| std::fs::read_to_string(p).ok()).is_some_and(|s| Some(s) == agent_text())
}
pub fn set_autostart(on: bool) {
    let Some(p) = agent() else { return };
    if !on {
        let _ = std::fs::remove_file(p);
    } else if let (Some(d), Some(s)) = (p.parent(), agent_text()) {
        let _ = std::fs::create_dir_all(d).and_then(|_| std::fs::write(&p, s));
    }
}
/// Runs from a bundle that can be replaced, as opposed to a disk image or a build folder.
pub fn installed() -> bool {
    let Some(b) = crate::update::bundle() else { return false };
    let free = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).is_ok_and(|c| unsafe { libc::access(c.as_ptr(), libc::W_OK) } == 0);
    free(&b) && b.parent().is_some_and(free) && !b.components().any(|c| c.as_os_str() == "AppTranslocation")
}
pub fn digest(b: &[u8]) -> [u8; 32] {
    unsafe extern "C" {
        fn CC_SHA256(data: *const u8, len: u32, out: *mut u8) -> *mut u8;
    }
    let mut out = [0u8; 32];
    unsafe { CC_SHA256(b.as_ptr(), b.len() as u32, out.as_mut_ptr()) };
    out
}
pub fn sha256(b: &[u8]) -> Option<String> {
    Some(digest(b).iter().map(|x| format!("{x:02x}")).collect())
}
pub fn system_dark() -> bool {
    NSUserDefaults::standardUserDefaults().stringForKey(&ns("AppleInterfaceStyle")).is_some_and(|s| s.to_string() == "Dark")
}
/// Language used until the user picks one in the app: the first one in System Settings.
pub fn default_english() -> bool {
    NSLocale::preferredLanguages().firstObject().is_none_or(|l| !is_vietnamese(&l.to_string()))
}
fn is_vietnamese(tag: &str) -> bool {
    tag.split(['-', '_']).next() == Some("vi")
}
pub fn dark_frame(_: Win, dark: bool) {
    if let Some(w) = window() {
        let n = unsafe { if dark { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua } };
        w.setAppearance(NSAppearance::appearanceNamed(n).as_deref());
        w.layoutIfNeeded();
        lights();
    }
}
pub fn tz_offset() -> i64 {
    use std::sync::OnceLock;
    static O: OnceLock<i64> = OnceLock::new();
    *O.get_or_init(|| unsafe {
        let mut z: libc::tm = std::mem::zeroed();
        libc::localtime_r(&libc::time(std::ptr::null_mut()), &mut z);
        z.tm_gmtoff
    })
}

// ---- other programs, dialogs, clipboard ----

fn path_of(u: &NSURL) -> Option<PathBuf> {
    u.path().map(|p| PathBuf::from(p.to_string()))
}
fn url_of(p: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&ns(&p.to_string_lossy()))
}
/// A web address, or a file or folder.
pub fn shell_open(_: Win, s: &str) {
    let u = if s.contains("://") { NSURL::URLWithString(&ns(s)) } else { Some(url_of(Path::new(s))) };
    if let Some(u) = u {
        NSWorkspace::sharedWorkspace().openURL(&u);
    }
}
/// Programs and scripts are only revealed in Finder; something just downloaded is never launched automatically.
pub fn open_file(h: Win, p: &Path) {
    const RISKY: [&str; 34] = [
        "app", "command", "tool", "sh", "bash", "zsh", "csh", "fish", "pkg", "mpkg", "dmg", "iso", "scpt", "scptd", "applescript", "terminal",
        "term", "workflow", "action", "prefpane", "kext", "jar", "jnlp", "py", "pl", "rb", "php", "exe", "msi", "webloc", "inetloc", "fileloc",
        "url", "mobileconfig",
    ];
    use std::os::unix::fs::PermissionsExt;
    let e = p.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let runs = std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if RISKY.contains(&e.as_str()) || (e.is_empty() && runs) {
        NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[url_of(p)]));
    } else {
        shell_open(h, &p.to_string_lossy());
    }
}
pub fn downloads() -> Option<PathBuf> {
    let v = NSFileManager::defaultManager().URLsForDirectory_inDomains(NSSearchPathDirectory::DownloadsDirectory, NSSearchPathDomainMask::UserDomainMask);
    path_of(&*v.firstObject()?)
}
pub fn pick(_: Win, folder: bool) -> Vec<PathBuf> {
    #[cfg(debug_assertions)] // lets tests choose without the system dialog
    if let Some(p) = std::env::var_os("NEXDRIVE_PICK") {
        return vec![p.into()];
    }
    let d = NSOpenPanel::openPanel(main_thread());
    d.setCanChooseFiles(!folder);
    d.setCanChooseDirectories(folder);
    d.setCanCreateDirectories(folder);
    d.setAllowsMultipleSelection(!folder);
    d.setPrompt(Some(&ns(t("Chọn", "Choose"))));
    // Nothing can be drawn while the dialog is open, so the last frame stays.
    MODAL.set(true);
    let r = d.runModal();
    MODAL.set(false);
    redraw(Win);
    if r != NSModalResponseOK {
        return vec![];
    }
    d.URLs().iter().filter_map(|u| path_of(&u)).collect()
}

fn board() -> Retained<NSPasteboard> {
    let b = NSPasteboard::generalPasteboard();
    b.clearContents();
    b
}
pub fn copy(s: &str) {
    board().setString_forType(&ns(s), unsafe { NSPasteboardTypeString });
}
/// The same as copying files in Finder.
pub fn copy_files(files: &[PathBuf]) -> bool {
    let v: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> =
        files.iter().filter_map(|p| std::path::absolute(p).ok()).map(|p| ProtocolObject::from_retained(url_of(&p))).collect();
    !v.is_empty() && board().writeObjects(&NSArray::from_retained_slice(&v))
}
/// The pixels, for programs that insert pictures but do not take files.
pub fn copy_picture(p: &crate::gfx::Pixels) -> bool {
    let Some(i) = crate::gfx::image_of(p) else { return false };
    let i = NSImage::initWithCGImage_size(NSImage::alloc(), &i, NSSize::new(p.w as f64, p.h as f64));
    board().writeObjects(&NSArray::from_retained_slice(&[ProtocolObject::from_retained(i)]))
}
pub fn paste() -> Option<String> {
    NSPasteboard::generalPasteboard().stringForType(unsafe { NSPasteboardTypeString }).map(|s| s.to_string())
}
/// Files on a pasteboard, such as those being dragged.
pub fn files_on(b: &NSPasteboard) -> Vec<PathBuf> {
    let yes = NSNumber::new_bool(true);
    let o = NSDictionary::from_slices(&[unsafe { NSPasteboardURLReadingFileURLsOnlyKey }], &[&*yes as &AnyObject]);
    let kinds = NSArray::<AnyClass>::from_slice(&[NSURL::class()]);
    let Some(v) = (unsafe { b.readObjectsForClasses_options(&kinds, Some(&o)) }) else { return vec![] };
    v.iter().filter_map(|u| path_of(u.downcast_ref::<NSURL>()?)).collect()
}
pub fn drag_out(_: Win) {
    if let Some(v) = view() {
        v.want_drag()
    }
}
pub fn shift() -> bool {
    NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Shift)
}

// ---- window lifecycle ----

/// Puts the three window buttons in the middle of the app's own title bar, which is taller than the usual one.
/// AppKit moves them back whenever it lays the window out, so every frame checks.
pub fn lights() {
    let Some(w) = window().filter(|_| !full_screen()) else { return };
    let of = |b| w.standardWindowButton(b);
    let (Some(a), Some(b), Some(c)) = (of(NSWindowButton::CloseButton), of(NSWindowButton::MiniaturizeButton), of(NSWindowButton::ZoomButton)) else { return };
    let Some(bar) = (unsafe { a.superview().and_then(|v| v.superview()) }) else { return };
    let h = crate::ui::TB as f64;
    let mut f = bar.frame();
    (f.origin.y, f.size.height) = (w.frame().size.height - h, h);
    if bar.frame() != f {
        bar.setFrame(f);
    }
    let step = (b.frame().origin.x - a.frame().origin.x).clamp(18.0, 24.0);
    for (i, b) in [a, b, c].iter().enumerate() {
        let to = NSPoint::new(16.0 + step * i as f64, ((h - b.frame().size.height) / 2.0).round());
        if b.frame().origin != to {
            b.setFrameOrigin(to);
        }
    }
}

/// Everything that must happen before the process ends.
fn finish() {
    if let Some(p) = SOCKET.take() {
        let _ = std::fs::remove_file(p);
    }
    a11y::end();
    if let Some(t) = TIMER.take() {
        t.invalidate();
    }
    let ui = UI.with(|u| u.try_borrow_mut().ok().and_then(|mut u| u.take()));
    drop(ui);
}
thread_local!(static SOCKET: Cell<Option<PathBuf>> = const { Cell::new(None) });

pub fn run(rt: tokio::runtime::Handle, demo: bool, hidden: bool, start: Vec<PathBuf>) -> Result<(), crate::gfx::NoTarget> {
    let mtm = main_thread();
    let a = NSApplication::sharedApplication(mtm);
    let d: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(mtm), init] };
    a.setDelegate(Some(ProtocolObject::from_ref(&*d)));
    APP.set(Some(d.clone()));
    NSWindow::setAllowsAutomaticWindowTabbing(false, mtm);
    // Holding a letter repeats it, as on Windows. The menu with accents needs a native text field.
    let off = NSNumber::new_bool(false);
    let all = NSDictionary::from_slices(&[&*ns("ApplePressAndHoldEnabled")], &[&*off as &AnyObject]);
    unsafe { NSUserDefaults::standardUserDefaults().registerDefaults(&all) };

    let area = NSScreen::mainScreen(mtm).map_or(NSRect::new(NSPoint::default(), NSSize::new(1280.0, 800.0)), |s| s.visibleFrame());
    let (w, h) = (area.size.width.min(1240.0), area.size.height.min(800.0));
    let at = NSPoint::new(area.origin.x + (area.size.width - w) / 2.0, area.origin.y + (area.size.height - h) / 2.0);
    let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable | NSWindowStyleMask::Resizable | NSWindowStyleMask::FullSizeContentView;
    let frame = NSRect::new(at, NSSize::new(w, h));
    let win = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), frame, style, NSBackingStoreType::Buffered, false) };
    unsafe { win.setReleasedWhenClosed(false) };
    win.setFrame_display(frame, false);
    win.setTitle(&ns("NexDrive"));
    win.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    win.setTitlebarAppearsTransparent(true);
    win.setMovable(false);
    win.setRestorable(false);
    win.setContentMinSize(NSSize::new(760.0, 560.0));
    // Colors are given in sRGB; without a conversion for each frame, drawing is faster.
    win.setColorSpace(Some(&NSColorSpace::sRGBColorSpace()));
    let v = View::new(mtm, NSRect::new(NSPoint::default(), frame.size));
    win.setContentView(Some(&v));
    win.makeFirstResponder(Some(&v));
    VIEW.set(Some(v.clone()));
    a11y::init(Retained::as_ptr(&v) as *mut _);

    let ui = Ui::new(Win, 96.0 * win.backingScaleFactor() as f32, rt, demo, start)?;
    UI.set(Some(ui));
    win.setDelegate(Some(ProtocolObject::from_ref(&*d)));
    lights();
    relabel(Win);
    unsafe {
        NSDistributedNotificationCenter::defaultCenter().addObserver_selector_name_object(&d, sel!(themeChanged:), Some(&ns("AppleInterfaceThemeChangedNotification")), None);
    }
    let path = socket(demo);
    let heard = listen(path.clone(), |f| {
        let (tx, rx) = std::sync::mpsc::channel();
        later(move || {
            // Busy with a system dialog: the sender tries again.
            let ok = f.is_empty() || with(|u| u.receive(f)).is_some();
            if ok {
                reveal();
            }
            let _ = tx.send(ok);
        });
        rx.recv_timeout(Duration::from_secs(2)).unwrap_or(false)
    });
    match heard {
        Ok(()) => SOCKET.set(Some(path)),
        Err(e) => eprintln!("{}: {e}", path.display()),
    }

    let in_tray = with(|u| u.cfg.tray.unwrap_or(true)).unwrap_or(true);
    tray(Win, in_tray);
    if !hidden {
        reveal();
    } else if in_tray {
        a.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        ticking(TICK_HIDDEN);
    } else {
        a.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        win.miniaturize(None);
        ticking(TICK_HIDDEN);
    }
    #[cfg(debug_assertions)]
    crate::script::start();
    a.run();
    tray(Win, false);
    win.orderOut(None);
    finish();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn only_a_vietnamese_mac_gets_vietnamese() {
        assert!(is_vietnamese("vi-VN") && is_vietnamese("vi"));
        for other in ["en-US", "en-VN", "fr", "vie"] {
            assert!(!is_vietnamese(other));
        }
    }

    #[test]
    fn sha256_matches_the_standard() {
        assert_eq!(sha256(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn paths_survive_the_hand_over() {
        let at = std::env::temp_dir().join(format!("nexdrive-test-{}.sock", std::process::id()));
        let (tx, rx) = std::sync::mpsc::channel();
        listen(at.clone(), move |f| tx.send(f).is_ok()).unwrap();
        let odd = PathBuf::from(OsStr::from_bytes(b"/tmp/a b/\xc3\xa9\n.txt"));
        offer(&at, &[odd.clone(), "/x".into()]).unwrap();
        assert_eq!(rx.recv().unwrap(), [odd, PathBuf::from("/x")]);
        offer(&at, &[]).unwrap();
        assert!(rx.recv().unwrap().is_empty());
        let _ = std::fs::remove_file(at);
        assert!(offer(Path::new("/nonexistent.sock"), &[]).is_err());
    }

    #[test]
    fn files_and_pictures_reach_the_clipboard() {
        // A board of its own: the user's clipboard is none of a test's business.
        let b = NSPasteboard::pasteboardWithUniqueName();
        b.clearContents();
        let u: Retained<ProtocolObject<dyn NSPasteboardWriting>> = ProtocolObject::from_retained(url_of(Path::new("/tmp/é b.txt")));
        assert!(b.writeObjects(&NSArray::from_retained_slice(&[u])));
        let names: Vec<_> = files_on(&b).iter().map(|p| nex_core::model::disk_name(p.as_os_str())).collect();
        assert_eq!(names, ["/tmp/é b.txt"]);
        let _: () = unsafe { msg_send![&b, releaseGlobally] };
    }
}
