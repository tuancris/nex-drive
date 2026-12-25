//! Win32 window: custom frame, events, system tray, single instance, drag and drop, file pickers, clipboard.
use crate::account::root;
use crate::{a11y, drag};
use crate::ui::{Act, Field, Ui};
use nex_core::Cmd;
use nex_core::lang::t;
use std::cell::{Cell, RefCell};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::System::Time::*;
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::Ime::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

thread_local!(static UI: RefCell<Option<Ui>> = const { RefCell::new(None) });
const TICK: usize = 1;
const TICK_MS: u32 = 120;
/// Nothing needs drawing while the window is hidden in the tray.
const TICK_HIDDEN_MS: u32 = 1000;
/// The core has something to say, see [`wake`].
const WM_WAKE: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
const WM_DRAG_OUT: u32 = WM_APP + 3;

/// System dialogs run their own message loop and call back into wndproc, so actions that open one
/// run while `Ui` is borrowed; events nested inside that period are ignored.
fn with<T>(f: impl FnOnce(&mut Ui) -> T) -> Option<T> {
    UI.with(|u| u.try_borrow_mut().ok().and_then(|mut u| u.as_mut().map(f)))
}

/// The window, as the shared code knows it.
pub type Win = HWND;
/// Space that the window buttons take at the left and right of the title bar.
pub fn caption(_: Win) -> (f32, f32) {
    (0.0, 138.0)
}
/// From any thread: makes the window look at its messages. `h` is the window as a number.
pub fn wake(h: isize) {
    unsafe {
        let _ = PostMessageW(Some(HWND(h as _)), WM_WAKE, WPARAM(0), LPARAM(0));
    }
}
pub fn number(h: Win) -> isize {
    h.0 as isize
}
/// The language changed. Everything here asks for its text when it is shown.
pub fn relabel(_: Win) {}

pub fn redraw(h: HWND) {
    unsafe {
        let _ = InvalidateRect(Some(h), None, false);
    }
}
pub enum Show {
    Min,
    Toggle,
}
pub fn show(h: HWND, s: Show) {
    // Resizing sends WM_SIZE synchronously; post it instead to avoid a nested call.
    let c = match s {
        Show::Min => SC_MINIMIZE,
        Show::Toggle if is_max(h) => SC_RESTORE,
        Show::Toggle => SC_MAXIMIZE,
    };
    unsafe {
        let _ = PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(c as usize), LPARAM(0));
    }
}
/// What the user's close button does: hide in the tray, or quit. A bare WM_CLOSE always quits; the installer relies on it.
pub fn close(h: HWND) {
    unsafe {
        let _ = PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0));
    }
}
pub fn visible(h: HWND) -> bool {
    unsafe { IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() }
}
fn reveal(h: HWND) {
    unsafe {
        let _ = ShowWindow(h, if IsIconic(h).as_bool() { SW_RESTORE } else { SW_SHOW });
        let _ = SetForegroundWindow(h);
        SetTimer(Some(h), TICK, TICK_MS, None);
    }
    redraw(h);
}
fn hide(h: HWND) {
    unsafe {
        let _ = ShowWindow(h, SW_HIDE);
        SetTimer(Some(h), TICK, TICK_HIDDEN_MS, None);
    }
    with(|u| {
        u.rest();
        if !u.cfg.tray_told {
            u.cfg.tray_told = true;
            u.cfg.save();
            let s = t(
                "NexDrive vẫn chạy ở đây. Bấm chuột phải vào biểu tượng để thoát.",
                "NexDrive is still running here. Right-click the icon to quit.",
            );
            notify(h, "NexDrive", s);
        }
    });
}

// ---- system tray ----

fn wide<const N: usize>(s: &str) -> [u16; N] {
    let mut out = [0; N];
    // The last element stays zero.
    for (a, b) in out[..N - 1].iter_mut().zip(s.encode_utf16()) {
        *a = b;
    }
    out
}
fn tray_data(h: HWND, flags: NOTIFY_ICON_DATA_FLAGS) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: h, uID: 1, uFlags: flags, ..Default::default() }
}
thread_local!(static TIP: Cell<(usize, usize)> = const { Cell::new((0, 0)) });
/// `(files waiting or moving, files paused)`.
fn tip_text((left, paused): (usize, usize)) -> String {
    match left {
        0 if paused > 0 => format!("NexDrive · {}", crate::ui::paused_text(paused as u32)),
        0 => "NexDrive".into(),
        1 => format!("NexDrive · {}", t("còn 1 file", "1 file left")),
        n => format!("NexDrive · {}", t("còn {} file", "{} files left").replace("{}", &n.to_string())),
    }
}
/// Adds or removes the tray icon.
pub fn tray(h: HWND, on: bool) {
    unsafe {
        let mut d = tray_data(h, NIF_ICON | NIF_MESSAGE | NIF_TIP);
        if on {
            let d_ = GetDpiForSystem();
            let (w, y) = (GetSystemMetricsForDpi(SM_CXSMICON, d_), GetSystemMetricsForDpi(SM_CYSMICON, d_));
            let inst = GetModuleHandleW(None).unwrap_or_default();
            // LR_SHARED: the system owns the icon.
            d.hIcon = LoadImageW(Some(inst.into()), PCWSTR(1 as _), IMAGE_ICON, w, y, LR_SHARED).map(|i| HICON(i.0)).unwrap_or_default();
            d.uCallbackMessage = WM_TRAY;
            d.szTip = wide(&tip_text(TIP.get()));
            let _ = Shell_NotifyIconW(NIM_ADD, &d);
        } else {
            let _ = Shell_NotifyIconW(NIM_DELETE, &d);
        }
    }
}
pub fn tray_tip(h: HWND, load: (usize, usize)) {
    if TIP.replace(load) != load {
        let mut d = tray_data(h, NIF_TIP);
        d.szTip = wide(&tip_text(load));
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }
}
/// A Windows notification. Needs the tray icon; without it nothing is shown.
pub fn notify(h: HWND, title: &str, text: &str) {
    let mut d = tray_data(h, NIF_INFO);
    d.szInfoTitle = wide(title);
    d.szInfo = wide(text);
    d.dwInfoFlags = NIIF_USER | NIIF_RESPECT_QUIET_TIME;
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
    }
}
fn tray_menu(h: HWND) {
    let Some((moving, paused)) = with(|u| u.load()) else { return reveal(h) };
    let cmd = unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let add = |id: usize, s: &str, on: bool| {
            let _ = AppendMenuW(m, if on { MF_STRING } else { MF_STRING | MF_GRAYED }, id, &HSTRING::from(s));
        };
        add(1, t("Mở NexDrive", "Open NexDrive"), true);
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        add(2, t("Tạm dừng truyền file", "Pause transfers"), moving > 0);
        add(3, t("Tiếp tục truyền file", "Resume transfers"), paused > 0);
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        add(4, t("Thoát", "Quit"), true);
        let _ = SetMenuDefaultItem(m, 1, 0);
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        // Without this the menu would stay open when the user clicks elsewhere.
        let _ = SetForegroundWindow(h);
        let c = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, None, h, None);
        let _ = DestroyMenu(m);
        c.0
    };
    match cmd {
        1 => reveal(h),
        2 => drop(with(|u| u.send_all(Cmd::Pause(None)))),
        3 => drop(with(|u| u.send_all(Cmd::Resume(None)))),
        4 => unsafe {
            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
        },
        _ => {}
    }
}

// ---- one running copy ----

const INSTANCE: PCWSTR = w!("NexDriveInstance");
const HANDOVER: usize = 0x4E58;
/// Copies with another data folder, and the demo, are separate apps.
fn instance(demo: bool) -> usize {
    let s = format!("{}|{demo}", root().display()).to_lowercase();
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3)) as usize | 1
}
fn other(key: usize) -> Option<HWND> {
    let mut h = None;
    loop {
        let w = unsafe { FindWindowExW(None, h, CLASS, None) }.ok().filter(|w| !w.is_invalid())?;
        if unsafe { GetPropW(w, INSTANCE) }.0 as usize == key {
            return Some(w);
        }
        h = Some(w);
    }
}
/// `true`: NexDrive is already running and took over, so this process should exit.
pub fn hand_over(demo: bool, hidden: bool, files: &[PathBuf]) -> bool {
    let key = instance(demo);
    let name = HSTRING::from(format!("Local\\NexDrive-{key:x}"));
    let data: Vec<u16> = files.iter().flat_map(|f| f.as_os_str().encode_wide().chain([0])).collect();
    // The other copy may still be starting or closing (an update restarts the app), so try for a while.
    for _ in 0..100 {
        unsafe {
            match CreateMutexW(None, false, &name) {
                // Held until the process ends.
                Ok(_) if GetLastError() != ERROR_ALREADY_EXISTS => return false,
                Ok(m) => drop(CloseHandle(m)),
                Err(_) => {}
            }
            if let Some(w) = other(key) {
                if hidden {
                    return true;
                }
                let mut pid = 0;
                GetWindowThreadProcessId(w, Some(&mut pid));
                let _ = AllowSetForegroundWindow(pid);
                let c = COPYDATASTRUCT { dwData: HANDOVER, cbData: (data.len() * 2) as u32, lpData: data.as_ptr() as _ };
                let mut ok = 0;
                SendMessageTimeoutW(w, WM_COPYDATA, WPARAM(0), LPARAM(&c as *const _ as isize), SMTO_ABORTIFHUNG, 3000, Some(&mut ok));
                if ok == 1 {
                    return true;
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    true
}
fn received(c: &COPYDATASTRUCT) -> Vec<PathBuf> {
    if c.lpData.is_null() || c.cbData < 2 {
        return vec![];
    }
    let bytes = unsafe { std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize) };
    let u: Vec<u16> = bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
    u.split(|c| *c == 0).filter(|p| !p.is_empty()).map(|p| std::ffi::OsString::from_wide(p).into()).collect()
}

// ---- start with Windows, installed copy ----

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
fn run_line() -> Option<String> {
    Some(format!("\"{}\" --hidden", std::env::current_exe().ok()?.display()))
}
pub fn autostart() -> bool {
    let mut buf = [0u16; 1024];
    let mut n = size_of_val(&buf) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, w!("NexDrive"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut n)) };
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    r.is_ok() && run_line() == Some(String::from_utf16_lossy(&buf[..len]))
}
pub fn set_autostart(on: bool) {
    unsafe {
        if !on {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, w!("NexDrive"));
        } else if let Some(s) = run_line() {
            let u: Vec<u16> = s.encode_utf16().chain([0]).collect();
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN, w!("NexDrive"), REG_SZ.0, Some(u.as_ptr() as _), (u.len() * 2) as u32);
        }
    }
}
/// Set up by the installer, as opposed to the portable exe.
pub fn installed() -> bool {
    std::env::current_exe().is_ok_and(|p| p.with_file_name("Uninstall.exe").exists())
}
pub fn sha256(b: &[u8]) -> Option<String> {
    let mut out = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, b, &mut out) }.is_ok().then(|| out.iter().map(|x| format!("{x:02x}")).collect())
}
pub fn is_max(h: HWND) -> bool {
    unsafe { IsZoomed(h).as_bool() }
}
pub fn system_dark() -> bool {
    let (mut v, mut n) = (1u32, 4u32);
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as _),
            Some(&mut n),
        );
    }
    v == 0
}
/// Language used until the user picks one in the app: the installer's choice, otherwise the Windows display language.
pub fn default_english() -> bool {
    let mut buf = [0u16; 16];
    let mut n = size_of_val(&buf) as u32;
    let setup = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\NexDrive"),
            w!("SetupLanguage"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as _),
            Some(&mut n),
        )
    };
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    let setup = setup.is_ok().then(|| String::from_utf16_lossy(&buf[..len])).and_then(|s| s.parse().ok());
    !is_vietnamese(setup.unwrap_or_else(|| unsafe { GetUserDefaultUILanguage() }))
}
/// The low 10 bits of a LANGID are the primary language, the rest is the region.
fn is_vietnamese(langid: u16) -> bool {
    langid & 0x3ff == 0x2a
}
pub fn dark_frame(h: HWND, dark: bool) {
    let v = BOOL::from(dark);
    unsafe {
        let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, &v as *const _ as _, 4);
    }
}
pub fn tz_offset() -> i64 {
    use std::sync::OnceLock;
    static O: OnceLock<i64> = OnceLock::new();
    *O.get_or_init(|| unsafe {
        let mut z = TIME_ZONE_INFORMATION::default();
        let k = GetTimeZoneInformation(&mut z);
        let extra = if k == 2 { z.DaylightBias } else { z.StandardBias };
        -((z.Bias + extra) as i64) * 60
    })
}

pub fn shell_open(h: HWND, s: &str) {
    unsafe {
        ShellExecuteW(Some(h), w!("open"), &HSTRING::from(s), None, None, SW_SHOWNORMAL);
    }
}
/// Executable files are only revealed in Explorer; something just downloaded is never launched automatically.
pub fn open_file(h: HWND, p: &Path) {
    const RISKY: [&str; 22] = [
        "exe", "msi", "bat", "cmd", "com", "scr", "ps1", "vbs", "vbe", "js", "jse", "wsf", "hta", "lnk", "reg", "cpl", "jar",
        "msc", "url", "pif", "appx", "msix",
    ];
    let e = p.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    if RISKY.contains(&e.as_str()) {
        unsafe {
            let a = HSTRING::from(format!("/select,\"{}\"", p.display()));
            ShellExecuteW(Some(h), w!("open"), w!("explorer.exe"), &a, None, SW_SHOWNORMAL);
        }
    } else {
        shell_open(h, &p.to_string_lossy());
    }
}
pub fn downloads() -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

pub fn pick(h: HWND, folder: bool) -> Vec<PathBuf> {
    #[cfg(debug_assertions)] // lets tests on a hidden desktop choose without the system dialog
    if let Some(p) = std::env::var_os("NEXDRIVE_PICK") {
        return vec![p.into()];
    }
    let run = || -> Result<Vec<PathBuf>> {
        unsafe {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let o = d.GetOptions()? | FOS_FORCEFILESYSTEM | if folder { FOS_PICKFOLDERS } else { FOS_ALLOWMULTISELECT | FOS_FILEMUSTEXIST };
            d.SetOptions(o)?;
            d.Show(Some(h))?;
            let r = d.GetResults()?;
            let mut v = vec![];
            for i in 0..r.GetCount()? {
                let p = r.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                v.push(PathBuf::from(p.to_string().unwrap_or_default()));
                CoTaskMemFree(Some(p.0 as _));
            }
            Ok(v)
        }
    };
    run().unwrap_or_default()
}

const CF_TEXT16: u32 = 13;
pub fn copy(s: &str) {
    unsafe {
        if OpenClipboard(None).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        let u: Vec<u16> = s.encode_utf16().chain([0]).collect();
        if let Ok(m) = GlobalAlloc(GMEM_MOVEABLE, u.len() * 2) {
            std::ptr::copy_nonoverlapping(u.as_ptr(), GlobalLock(m) as *mut u16, u.len());
            let _ = GlobalUnlock(m);
            let _ = SetClipboardData(CF_TEXT16, Some(HANDLE(m.0)));
        }
        let _ = CloseClipboard();
    }
}
unsafe fn put(format: u16, parts: &[&[u8]]) -> bool {
    unsafe {
        let Ok(m) = GlobalAlloc(GMEM_MOVEABLE, parts.iter().map(|p| p.len()).sum()) else { return false };
        let mut at = GlobalLock(m) as *mut u8;
        for p in parts {
            std::ptr::copy_nonoverlapping(p.as_ptr(), at, p.len());
            at = at.add(p.len());
        }
        let _ = GlobalUnlock(m);
        // The clipboard owns the memory only if this worked.
        let ok = SetClipboardData(format as u32, Some(HANDLE(m.0))).is_ok();
        if !ok {
            let _ = GlobalFree(Some(m));
        }
        ok
    }
}
/// Another program may be reading the clipboard for a moment.
fn clipboard(f: impl FnOnce() -> bool) -> bool {
    unsafe {
        if !(0..10).any(|_| OpenClipboard(None).is_ok() || { std::thread::sleep(std::time::Duration::from_millis(20)); false }) {
            return false;
        }
        let ok = EmptyClipboard().is_ok() && f();
        let _ = CloseClipboard();
        ok
    }
}
/// The same as copying files in Explorer.
pub fn copy_files(files: &[PathBuf]) -> bool {
    let names: Vec<u8> = files
        .iter()
        .filter_map(|p| std::path::absolute(p).ok())
        .flat_map(|p| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>())
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    // DROPFILES: offset of the names, a point, two flags; the last one says the names are UTF-16.
    let head: Vec<u8> = [20u32, 0, 0, 0, 1].iter().flat_map(|v| v.to_le_bytes()).collect();
    clipboard(|| unsafe { put(CF_HDROP.0, &[&head, &names]) })
}
/// The pixels, for programs that insert pictures but do not take files. Transparent parts become white.
pub fn copy_picture(p: &crate::gfx::Pixels) -> bool {
    let head = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: p.w as i32,
        biHeight: p.h as i32,
        biPlanes: 1,
        biBitCount: 32,
        ..Default::default()
    };
    // Premultiplied colors, stored from the bottom row up.
    let row = p.w as usize * 4;
    let mut px = Vec::with_capacity(p.data.len());
    for line in p.data.chunks_exact(row).rev() {
        for c in line.chunks_exact(4) {
            let white = 255 - c[3];
            px.extend([c[0].saturating_add(white), c[1].saturating_add(white), c[2].saturating_add(white), 255]);
        }
    }
    let head = unsafe { std::slice::from_raw_parts(&head as *const _ as *const u8, size_of::<BITMAPINFOHEADER>()) };
    clipboard(|| unsafe { put(CF_DIB.0, &[head, &px]) })
}
pub fn paste() -> Option<String> {
    unsafe {
        OpenClipboard(None).ok()?;
        let s = GetClipboardData(CF_TEXT16).ok().and_then(|h| {
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            let s = (!p.is_null()).then(|| PCWSTR(p).to_string().ok()).flatten();
            let _ = GlobalUnlock(g);
            s
        });
        let _ = CloseClipboard();
        s
    }
}

// ---- dragging out to Explorer ----

thread_local!(static DRAGGING: Cell<bool> = const { Cell::new(false) });
/// Called while `Ui` is borrowed, so the drag starts from a message of its own.
pub fn drag_out(h: HWND) {
    if !DRAGGING.get() {
        unsafe {
            let _ = PostMessageW(Some(h), WM_DRAG_OUT, WPARAM(0), LPARAM(0));
        }
    }
}
fn run_drag(h: HWND) {
    if DRAGGING.get() {
        return;
    }
    let Some(Some((engine, ids))) = with(|u| u.drag_files()) else { return };
    unsafe {
        let _ = ReleaseCapture();
    }
    DRAGGING.set(true);
    let r = drag::run(engine, ids);
    DRAGGING.set(false);
    go(h, |u| {
        u.end_drag();
        if let Err(e) = r {
            u.toast(false, &e.message(), None);
        }
    });
}

// ---- dragging in from Explorer ----

#[implement(IDropTarget)]
struct Drop(HWND);
impl Drop_Impl {
    fn at(&self, p: &POINTL, on: bool, eff: *mut DROPEFFECT, ok: bool) {
        let mut q = POINT { x: p.x, y: p.y };
        unsafe {
            let _ = ScreenToClient(self.0, &mut q);
        }
        with(|u| {
            let k = 96.0 / u.g.dpi;
            u.m = (q.x as f32 * k, q.y as f32 * k);
            // Our own files came back over the window: they can still go to a folder or collection.
            let own = DRAGGING.get();
            u.shell_drop = on && ok && !own && u.engine.is_some();
            if !eff.is_null() {
                let accept = if own { u.can_drop() } else { u.shell_drop || (!on && ok) };
                unsafe { *eff = if accept { DROPEFFECT_COPY } else { DROPEFFECT_NONE } }
            }
        });
        redraw(self.0);
    }
}
fn files(d: Ref<IDataObject>) -> Vec<PathBuf> {
    let Some(d) = d.as_ref() else { return vec![] };
    let f = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
    unsafe {
        let Ok(mut m) = d.GetData(&f) else { return vec![] };
        let h = HDROP(m.u.hGlobal.0);
        let n = DragQueryFileW(h, u32::MAX, None);
        let mut v = vec![];
        for i in 0..n {
            let mut b = vec![0u16; DragQueryFileW(h, i, None) as usize + 1];
            let n = DragQueryFileW(h, i, Some(&mut b)) as usize;
            v.push(PathBuf::from(String::from_utf16_lossy(&b[..n])));
        }
        ReleaseStgMedium(&mut m);
        v
    }
}
thread_local!(static HAS_FILES: Cell<bool> = const { Cell::new(false) });
impl IDropTarget_Impl for Drop_Impl {
    fn DragEnter(&self, d: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        HAS_FILES.set(!files(d).is_empty());
        self.at(p, true, e, HAS_FILES.get());
        Ok(())
    }
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        self.at(p, true, e, HAS_FILES.get());
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        with(|u| {
            u.shell_drop = false;
            u.m = (-1.0, -1.0);
        });
        redraw(self.0);
        Ok(())
    }
    fn Drop(&self, d: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        if DRAGGING.get() {
            self.at(p, false, e, false);
            with(|u| u.mouse_up());
            return Ok(());
        }
        let f = files(d);
        self.at(p, false, e, !f.is_empty());
        with(|u| {
            let to = u.drop_folder();
            u.upload(f, to)
        });
        Ok(())
    }
}

// ---- window lifecycle ----

const CLASS: PCWSTR = w!("NexDriveWindow");

pub fn run(rt: tokio::runtime::Handle, demo: bool, hidden: bool, start: Vec<PathBuf>) -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        OleInitialize(None)?;
        let inst: HINSTANCE = GetModuleHandleW(None)?.into();
        let icon = LoadIconW(Some(inst), PCWSTR(1 as _)).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS | CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(proc),
            hInstance: inst,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: icon,
            hIconSm: icon,
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let dpi = GetDpiForSystem() as f32;
        let px = |v: f32| (v * dpi / 96.0) as i32;
        let mut wa = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut _ as _), Default::default());
        let (w, h) = (px(1240.0).min(wa.right - wa.left), px(800.0).min(wa.bottom - wa.top));
        let (x, y) = (wa.left + (wa.right - wa.left - w) / 2, wa.top + (wa.bottom - wa.top - h) / 2);
        let hwnd = CreateWindowExW(WS_EX_ACCEPTFILES, CLASS, w!("NexDrive"), WS_OVERLAPPEDWINDOW, x, y, w, h, None, None, Some(inst), None)?;
        let ui = Ui::new(hwnd, GetDpiForWindow(hwnd) as f32, rt, demo, start)?;
        UI.with(|u| *u.borrow_mut() = Some(ui));
        // A 1px glass border keeps the system shadow on a custom-drawn window.
        let _ = DwmExtendFrameIntoClientArea(hwnd, &MARGINS { cyTopHeight: 1, ..Default::default() });
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER);
        let target: IDropTarget = Drop(hwnd).into();
        RegisterDragDrop(hwnd, &target)?;
        let _ = SetPropW(hwnd, INSTANCE, Some(HANDLE(instance(demo) as _)));
        a11y::init(hwnd);
        TASKBAR.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        let in_tray = with(|u| u.cfg.tray.unwrap_or(true)).unwrap_or(true);
        tray(hwnd, in_tray);
        if !hidden {
            let _ = ShowWindow(hwnd, SW_SHOW);
        } else if !in_tray {
            let _ = ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
        }
        SetTimer(Some(hwnd), TICK, if hidden { TICK_HIDDEN_MS } else { TICK_MS }, None);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        let ui = UI.with(|u| u.borrow_mut().take());
        drop(ui);
        OleUninitialize();
    }
    Ok(())
}

// Sent when Explorer restarts and has forgotten every tray icon.
thread_local!(static TASKBAR: Cell<u32> = const { Cell::new(0) });

pub fn shift() -> bool {
    down(VK_SHIFT)
}
fn down(k: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(k.0 as i32) < 0 }
}
fn xy(l: LPARAM) -> (i32, i32) {
    ((l.0 & 0xFFFF) as i16 as i32, ((l.0 >> 16) & 0xFFFF) as i16 as i32)
}
fn frame(h: HWND) -> i32 {
    unsafe {
        let d = GetDpiForWindow(h);
        GetSystemMetricsForDpi(SM_CXSIZEFRAME, d) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, d)
    }
}

fn hit_test(h: HWND, l: LPARAM) -> u32 {
    let (x, y) = xy(l);
    let mut w = RECT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut w);
    }
    let b = frame(h);
    if !is_max(h) {
        let (l, rr, t, bt) = (x < w.left + b, x >= w.right - b, y < w.top + b * 3 / 4, y >= w.bottom - b);
        let e = match (l, rr, t, bt) {
            (true, _, true, _) => HTTOPLEFT,
            (_, true, true, _) => HTTOPRIGHT,
            (true, _, _, true) => HTBOTTOMLEFT,
            (_, true, _, true) => HTBOTTOMRIGHT,
            (true, ..) => HTLEFT,
            (_, true, ..) => HTRIGHT,
            (_, _, true, _) => HTTOP,
            (_, _, _, true) => HTBOTTOM,
            _ => HTCLIENT,
        };
        if e != HTCLIENT {
            return e;
        }
    }
    let mut p = POINT { x, y };
    unsafe {
        let _ = ScreenToClient(h, &mut p);
    }
    with(|u| {
        let k = 96.0 / u.g.dpi;
        let (x, y) = (p.x as f32 * k, p.y as f32 * k);
        // Return HTMAXBUTTON so Windows 11 shows the snap layouts flyout.
        if u.max_rect().has(x, y) && u.viewer.is_none() && u.modal.is_none() {
            HTMAXBUTTON
        } else if u.is_caption(x, y) {
            HTCAPTION
        } else {
            HTCLIENT
        }
    })
    .unwrap_or(HTCLIENT)
}

/// Like [`go`], but takes the pointer position from the event itself (touch and pen do not send a move first).
fn at(h: HWND, l: LPARAM, f: impl FnOnce(&mut Ui)) -> LRESULT {
    let (x, y) = xy(l);
    go(h, |u| {
        let k = 96.0 / u.g.dpi;
        u.m = (x as f32 * k, y as f32 * k);
        f(u)
    })
}

/// Runs a handler on `Ui`, then redraws.
fn go(h: HWND, f: impl FnOnce(&mut Ui)) -> LRESULT {
    with(f);
    redraw(h);
    LRESULT(0)
}

extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_NCCALCSIZE if w.0 != 0 => {
                if is_max(h) {
                    let p = &mut *(l.0 as *mut NCCALCSIZE_PARAMS);
                    let b = frame(h);
                    let r = &mut p.rgrc[0];
                    r.left += b;
                    r.top += b;
                    r.right -= b;
                    r.bottom -= b;
                }
                LRESULT(0)
            }
            WM_NCHITTEST => LRESULT(hit_test(h, l) as isize),
            WM_NCACTIVATE => LRESULT(1),
            WM_NCMOUSEMOVE | WM_NCMOUSELEAVE => {
                let at = if msg == WM_NCMOUSEMOVE && w.0 as u32 == HTMAXBUTTON {
                    let (x, y) = xy(l);
                    let mut p = POINT { x, y };
                    let _ = ScreenToClient(h, &mut p);
                    Some(p)
                } else {
                    None
                };
                go(h, |u| {
                    let k = 96.0 / u.g.dpi;
                    u.m = at.map_or((-1.0, -1.0), |p| (p.x as f32 * k, p.y as f32 * k));
                });
                DefWindowProcW(h, msg, w, l)
            }
            WM_NCLBUTTONDOWN if w.0 as u32 == HTMAXBUTTON => LRESULT(0),
            WM_NCLBUTTONUP if w.0 as u32 == HTMAXBUTTON => {
                show(h, Show::Toggle);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let _ = ValidateRect(Some(h), None);
                if with(|u| u.paint()).is_some() {
                    a11y::update(|| with(|u| u.tree()).unwrap_or_else(a11y::empty));
                }
                LRESULT(0)
            }
            WM_GETOBJECT => match a11y::get_object(w, l) {
                Some(r) => {
                    // The next frame describes the window to whoever just connected.
                    redraw(h);
                    r
                }
                None => DefWindowProcW(h, msg, w, l),
            },
            a11y::WM_A11Y => {
                for q in a11y::requests() {
                    go(h, |u| u.a11y_action(q));
                }
                LRESULT(0)
            }
            WM_SETFOCUS | WM_KILLFOCUS => {
                a11y::focus(msg == WM_SETFOCUS);
                DefWindowProcW(h, msg, w, l)
            }
            // Menu key and Shift+F10. Right clicks are handled in WM_RBUTTONUP.
            WM_CONTEXTMENU => go(h, |u| u.menu_key()),
            WM_SYSCOMMAND if w.0 & 0xFFF0 == SC_CLOSE as usize => {
                if with(|u| u.cfg.tray.unwrap_or(true)).unwrap_or(false) {
                    hide(h);
                    LRESULT(0)
                } else {
                    DefWindowProcW(h, msg, w, l)
                }
            }
            WM_TRAY => {
                match l.0 as u32 & 0xFFFF {
                    WM_LBUTTONUP | NIN_BALLOONUSERCLICK => reveal(h),
                    WM_RBUTTONUP => tray_menu(h),
                    _ => {}
                }
                LRESULT(0)
            }
            WM_DRAG_OUT => {
                run_drag(h);
                LRESULT(0)
            }
            WM_COPYDATA => {
                let c = &*(l.0 as *const COPYDATASTRUCT);
                if c.dwData != HANDOVER {
                    return LRESULT(0);
                }
                let f = received(c);
                // Busy with a system dialog: the sender tries again.
                if !f.is_empty() && with(|u| u.receive(f)).is_none() {
                    return LRESULT(0);
                }
                reveal(h);
                LRESULT(1)
            }
            _ if msg == TASKBAR.get() && msg != 0 => {
                if with(|u| u.cfg.tray.unwrap_or(true)).unwrap_or(true) {
                    tray(h, true);
                }
                LRESULT(0)
            }
            WM_SIZE => go(h, |u| u.g.resize()),
            WM_DPICHANGED => {
                let r = &*(l.0 as *const RECT);
                let d = (w.0 & 0xFFFF) as f32;
                with(|u| u.g.set_dpi(d));
                let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                LRESULT(0)
            }
            WM_GETMINMAXINFO => {
                let k = GetDpiForWindow(h) as f32 / 96.0;
                (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (760.0 * k) as i32, y: (560.0 * k) as i32 };
                LRESULT(0)
            }
            WM_SETTINGCHANGE => go(h, |u| u.retheme()),
            WM_WAKE => go(h, |u| u.pump()),
            WM_TIMER => {
                if with(|u| u.wants_tick()).unwrap_or(false) {
                    redraw(h);
                }
                // Messages that arrive while a system dialog is open are picked up on a later tick.
                with(|u| {
                    u.pump_if_any();
                    u.tick()
                });
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut t);
                at(h, l, |u| u.mouse_move())
            }
            WM_MOUSELEAVE => go(h, |u| u.m = (-1.0, -1.0)),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                SetCapture(h);
                at(h, l, |u| u.mouse_down(down(VK_CONTROL), down(VK_SHIFT), msg == WM_LBUTTONDBLCLK))
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                at(h, l, |u| u.mouse_up())
            }
            WM_RBUTTONUP => at(h, l, |u| u.right_up()),
            WM_XBUTTONUP => {
                go(h, |u| u.act(Act::Back));
                LRESULT(1)
            }
            WM_MOUSEWHEEL => {
                let d = (w.0 >> 16) as i16 as f32 / 120.0;
                go(h, |u| u.wheel(d, down(VK_CONTROL)))
            }
            WM_KEYDOWN => {
                let typing = |u: &mut Ui| u.focus != Field::None;
                let before = with(typing);
                let r = go(h, |u| u.key(w.0 as u16, down(VK_CONTROL), down(VK_SHIFT)));
                if before == Some(false) && with(typing) == Some(true) {
                    // The key opened a text field; its character must not end up in there.
                    let mut m = MSG::default();
                    let _ = PeekMessageW(&mut m, Some(h), WM_CHAR, WM_CHAR, PM_REMOVE);
                }
                r
            }
            WM_CHAR => {
                thread_local!(static HIGH: Cell<u16> = const { Cell::new(0) });
                let c = w.0 as u16;
                if c < 32 || c == 127 {
                    return LRESULT(0);
                }
                // Emoji arrive as two surrogate halves.
                if (0xD800..0xDC00).contains(&c) {
                    HIGH.set(c);
                    return LRESULT(0);
                }
                let hi = HIGH.replace(0);
                let s = if hi != 0 { String::from_utf16_lossy(&[hi, c]) } else { String::from_utf16_lossy(&[c]) };
                go(h, |u| u.typed(&s))
            }
            WM_IME_STARTCOMPOSITION => {
                // Place the IME candidate window right below the text field.
                let at = with(|u| {
                    let k = u.g.dpi / 96.0;
                    u.field().map(|(e, _)| POINT { x: (e.area.x * k) as i32, y: ((e.area.y + 8.0) * k) as i32 })
                });
                if let Some(Some(p)) = at {
                    let c = ImmGetContext(h);
                    let f = COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: p, ..Default::default() };
                    let _ = ImmSetCompositionWindow(c, &f);
                    let _ = ImmReleaseContext(h, c);
                }
                DefWindowProcW(h, msg, w, l)
            }
            WM_DESTROY => {
                let _ = RevokeDragDrop(h);
                tray(h, false);
                a11y::end();
                let _ = RemovePropW(h, INSTANCE);
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(h, msg, w, l),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_vietnamese_windows_gets_vietnamese() {
        assert!(is_vietnamese(1066)); // vi-VN
        for other in [1033, 2057, 1036, 1041] {
            assert!(!is_vietnamese(other)); // en-US, en-GB, fr-FR, ja-JP
        }
    }

    #[test]
    fn sha256_matches_the_standard() {
        assert_eq!(sha256(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn paths_survive_the_hand_over() {
        let u: Vec<u16> = "C:\\a b\\é.txt\0D:\\x\0".encode_utf16().collect();
        let c = COPYDATASTRUCT { dwData: HANDOVER, cbData: (u.len() * 2) as u32, lpData: u.as_ptr() as _ };
        assert_eq!(received(&c), [PathBuf::from("C:\\a b\\é.txt"), PathBuf::from("D:\\x")]);
    }
}
