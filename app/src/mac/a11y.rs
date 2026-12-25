//! The macOS end of [`crate::a11y`]: NSAccessibility, for VoiceOver. The view passes its questions on to here.
use accesskit::*;
use accesskit_macos::{Adapter, NSPoint};
use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::null_mut;

thread_local! {
    static ADAPTER: RefCell<Option<Adapter>> = const { RefCell::new(None) };
    static REQUESTS: RefCell<Vec<ActionRequest>> = const { RefCell::new(vec![]) };
}

struct Handler;
impl ActionHandler for Handler {
    /// Called on the main thread.
    fn do_action(&mut self, q: ActionRequest) {
        REQUESTS.with(|r| r.borrow_mut().push(q));
        crate::win::a11y_asked();
    }
}
struct Later;
impl ActivationHandler for Later {
    /// The next frame provides the tree.
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        crate::win::redraw_soon();
        None
    }
}

/// `view`: the NSView that asks.
pub fn init(view: *mut c_void) {
    ADAPTER.set(Some(unsafe { Adapter::new(view, false, Handler) }));
}
pub fn end() {
    ADAPTER.take();
}
fn ask<T>(or: T, f: impl FnOnce(&mut Adapter) -> T) -> T {
    ADAPTER.with(|a| match a.try_borrow_mut() {
        Ok(mut a) => a.as_mut().map(f),
        Err(_) => None,
    })
    .unwrap_or(or)
}
/// An NSArray.
pub fn children() -> *mut c_void {
    ask(null_mut(), |a| a.view_children(&mut Later) as _)
}
/// The element with the focus, or null.
pub fn focused() -> *mut c_void {
    ask(null_mut(), |a| a.focus(&mut Later) as _)
}
/// The element at a point on the screen.
pub fn hit(x: f64, y: f64) -> *mut c_void {
    ask(null_mut(), |a| a.hit_test(NSPoint::new(x, y), &mut Later) as _)
}
pub fn focus(on: bool) {
    if let Some(e) = ask(None, |a| a.update_view_focus_state(on)) {
        e.raise();
    }
}
/// `tree` is only called when somebody is listening. Raising events can call back into the view,
/// so nothing may be borrowed at that point.
pub fn update(tree: impl FnOnce() -> TreeUpdate) {
    if let Some(e) = ask(None, |a| a.update_if_active(tree)) {
        e.raise();
    }
}
pub fn requests() -> Vec<ActionRequest> {
    REQUESTS.take()
}
