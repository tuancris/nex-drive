//! The Windows end of [`crate::a11y`]: UI Automation.
use accesskit::*;
use accesskit_windows::Adapter;
use parking_lot::Mutex;
use std::cell::RefCell;
use std::sync::Arc;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_A11Y: u32 = WM_APP + 4;

type Requests = Arc<Mutex<Vec<ActionRequest>>>;
struct Bridge {
    adapter: Adapter,
    requests: Requests,
}
thread_local!(static BRIDGE: RefCell<Option<Bridge>> = const { RefCell::new(None) });

struct Handler(Requests, isize);
impl ActionHandler for Handler {
    fn do_action(&mut self, q: ActionRequest) {
        self.0.lock().push(q);
        unsafe {
            let _ = PostMessageW(Some(HWND(self.1 as _)), WM_A11Y, WPARAM(0), LPARAM(0));
        }
    }
}
struct Later;
impl ActivationHandler for Later {
    /// The next frame provides the tree.
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        None
    }
}

/// Must run before the window can receive WM_GETOBJECT.
pub fn init(h: HWND) {
    let requests = Requests::default();
    let adapter = Adapter::new(h, false, Handler(requests.clone(), h.0 as isize));
    BRIDGE.set(Some(Bridge { adapter, requests }));
}
pub fn end() {
    BRIDGE.take();
}
pub fn get_object(w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    let r = BRIDGE.with(|b| b.try_borrow_mut().ok()?.as_mut()?.adapter.handle_wm_getobject(w, l, &mut Later));
    r.map(Into::into)
}
pub fn focus(on: bool) {
    let e = BRIDGE.with(|b| b.try_borrow_mut().ok()?.as_mut()?.adapter.update_window_focus_state(on));
    if let Some(e) = e {
        e.raise();
    }
}
/// `tree` is only called when somebody is listening. Raising events can call back into the window procedure,
/// so nothing may be borrowed at that point.
pub fn update(tree: impl FnOnce() -> TreeUpdate) {
    let e = BRIDGE.with(|b| b.try_borrow_mut().ok()?.as_mut()?.adapter.update_if_active(tree));
    if let Some(e) = e {
        e.raise();
    }
}
pub fn requests() -> Vec<ActionRequest> {
    BRIDGE.with(|b| b.borrow().as_ref().map(|b| std::mem::take(&mut *b.requests.lock())).unwrap_or_default())
}
