//! Win32 window: custom frame, events, drag and drop, file pickers, clipboard.
use crate::account::WM_WAKE;
use crate::ui::{Act, Ui};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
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

/// System dialogs run their own message loop and call back into wndproc, so actions that open one
/// run while `Ui` is borrowed; events nested inside that period are ignored.
fn with<T>(f: impl FnOnce(&mut Ui) -> T) -> Option<T> {
    UI.with(|u| u.try_borrow_mut().ok().and_then(|mut u| u.as_mut().map(f)))
}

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
pub fn close(h: HWND) {
    unsafe {
        let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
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
            u.shell_drop = on && ok && u.engine.is_some();
            if !eff.is_null() {
                unsafe { *eff = if u.shell_drop { DROPEFFECT_COPY } else { DROPEFFECT_NONE } }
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
thread_local!(static HAS_FILES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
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
        with(|u| u.shell_drop = false);
        redraw(self.0);
        Ok(())
    }
    fn Drop(&self, d: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        self.at(p, false, e, false);
        let f = files(d);
        with(|u| {
            let to = u.drop_folder();
            u.upload(f, to)
        });
        Ok(())
    }
}

// ---- window lifecycle ----

pub fn run(rt: tokio::runtime::Handle, demo: bool, start: Vec<PathBuf>) -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        OleInitialize(None)?;
        let inst: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = w!("NexDriveWindow");
        let icon = LoadIconW(Some(inst), PCWSTR(1 as _)).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS | CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(proc),
            hInstance: inst,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: icon,
            hIconSm: icon,
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let dpi = GetDpiForSystem() as f32;
        let px = |v: f32| (v * dpi / 96.0) as i32;
        let mut wa = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut _ as _), Default::default());
        let (w, h) = (px(1240.0).min(wa.right - wa.left), px(800.0).min(wa.bottom - wa.top));
        let (x, y) = (wa.left + (wa.right - wa.left - w) / 2, wa.top + (wa.bottom - wa.top - h) / 2);
        let hwnd = CreateWindowExW(WS_EX_ACCEPTFILES, class, w!("NexDrive"), WS_OVERLAPPEDWINDOW, x, y, w, h, None, None, Some(inst), None)?;
        let ui = Ui::new(hwnd, GetDpiForWindow(hwnd) as f32, rt, demo, start)?;
        UI.with(|u| *u.borrow_mut() = Some(ui));
        // A 1px glass border keeps the system shadow on a custom-drawn window.
        let _ = DwmExtendFrameIntoClientArea(hwnd, &MARGINS { cyTopHeight: 1, ..Default::default() });
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER);
        let target: IDropTarget = Drop(hwnd).into();
        RegisterDragDrop(hwnd, &target)?;
        let _ = ShowWindow(hwnd, SW_SHOW);
        SetTimer(Some(hwnd), TICK, 120, None);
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
                with(|u| u.paint());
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
                with(|u| u.pump_if_any());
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
            WM_KEYDOWN => go(h, |u| u.key(w.0 as u16, down(VK_CONTROL), down(VK_SHIFT))),
            WM_CHAR => {
                thread_local!(static HIGH: std::cell::Cell<u16> = const { std::cell::Cell::new(0) });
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
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(h, msg, w, l),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_vietnamese;

    #[test]
    fn only_vietnamese_windows_gets_vietnamese() {
        assert!(is_vietnamese(1066)); // vi-VN
        for other in [1033, 2057, 1036, 1041] {
            assert!(!is_vietnamese(other)); // en-US, en-GB, fr-FR, ja-JP
        }
    }
}
