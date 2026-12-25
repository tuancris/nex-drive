//! The view that fills the window: drawing, mouse, trackpad, keyboard, input methods and dropped files.
use crate::edit::Edit;
use crate::ui::{Act, Field, Ui};
use crate::win::{self, go, redraw, with};
use crate::{a11y, drag};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{AnyThread as _, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;

#[derive(Default)]
pub struct Vars {
    /// Paces animations; paused in between.
    link: RefCell<Option<Retained<AnyObject>>>,
    /// Another frame was asked for while drawing this one.
    again: Cell<bool>,
    painting: Cell<bool>,
    /// The button went down for a menu or on the title bar, so its release means nothing.
    skip_up: Cell<bool>,
    /// The app's own files are being dragged.
    dragging: Cell<bool>,
    drag_wanted: Cell<bool>,
}

const BACK: u16 = 0x08;
const TAB: u16 = 0x09;
const ENTER: u16 = 0x0D;
const ESC: u16 = 0x1B;
const PGUP: u16 = 0x21;
const PGDN: u16 = 0x22;
const END: u16 = 0x23;
const HOME: u16 = 0x24;
const LEFT: u16 = 0x25;
const UP: u16 = 0x26;
const RIGHT: u16 = 0x27;
const DOWN: u16 = 0x28;
const DEL: u16 = 0x2E;

/// The key codes of the shared code are the Windows ones.
fn vk(code: u16, chars: &str) -> u16 {
    match code {
        36 | 76 => ENTER,
        48 => TAB,
        49 => 0x20,
        51 => BACK,
        53 => ESC,
        117 => DEL,
        115 => HOME,
        119 => END,
        116 => PGUP,
        121 => PGDN,
        123 => LEFT,
        124 => RIGHT,
        125 => DOWN,
        126 => UP,
        120 => 0x71, // F2
        99 => 0x72,  // F3
        96 => 0x74,  // F5
        24 | 69 => 0xBB,
        27 | 78 => 0xBD,
        _ => match chars.chars().next() {
            Some(c) if c.is_ascii_alphanumeric() => c.to_ascii_uppercase() as u16,
            _ => 0,
        },
    }
}

/// What an editing command means: key, whole word, extend the selection.
fn command(s: &str) -> Vec<(u16, bool, bool)> {
    let (base, shift) = match s.strip_suffix("AndModifySelection:") {
        Some(b) => (b, true),
        None => (s.trim_end_matches(':'), false),
    };
    let k = match base {
        "insertNewline" | "insertLineBreak" | "insertNewlineIgnoringFieldEditor" => (ENTER, false),
        "cancelOperation" | "complete" => (ESC, false),
        "insertTab" => (TAB, false),
        "insertBacktab" => return vec![(TAB, false, true)],
        "deleteBackward" | "deleteBackwardByDecomposingPreviousCharacter" => (BACK, false),
        "deleteForward" => (DEL, false),
        "deleteWordBackward" => (BACK, true),
        "deleteWordForward" => (DEL, true),
        "deleteToBeginningOfLine" | "deleteToBeginningOfParagraph" => return vec![(HOME, false, true), (BACK, false, false)],
        "deleteToEndOfLine" | "deleteToEndOfParagraph" => return vec![(END, false, true), (BACK, false, false)],
        "moveLeft" | "moveBackward" => (LEFT, false),
        "moveRight" | "moveForward" => (RIGHT, false),
        "moveWordLeft" | "moveWordBackward" => (LEFT, true),
        "moveWordRight" | "moveWordForward" => (RIGHT, true),
        "moveUp" => (UP, false),
        "moveDown" => (DOWN, false),
        "moveToBeginningOfLine" | "moveToLeftEndOfLine" | "moveToBeginningOfParagraph" | "moveToBeginningOfDocument" | "scrollToBeginningOfDocument" => (HOME, false),
        "moveToEndOfLine" | "moveToRightEndOfLine" | "moveToEndOfParagraph" | "moveToEndOfDocument" | "scrollToEndOfDocument" => (END, false),
        "scrollPageUp" | "pageUp" => (PGUP, false),
        "scrollPageDown" | "pageDown" => (PGDN, false),
        _ => return vec![],
    };
    vec![(k.0, k.1, shift)]
}

// Text is counted in UTF-16 units by the system and in characters by `Edit`.
fn units(t: &[char], n: usize) -> usize {
    t[..n.min(t.len())].iter().map(|c| c.len_utf16()).sum()
}
fn chars(t: &[char], units: usize) -> usize {
    let mut left = units;
    t.iter().position(|c| left.checked_sub(c.len_utf16()).map(|l| left = l).is_none()).unwrap_or(t.len())
}
fn part(e: &Edit, q: NSRange) -> (usize, usize) {
    (chars(&e.text, q.location), chars(&e.text, q.location.saturating_add(q.length)))
}
const NOWHERE: NSRange = NSRange { location: NSNotFound as usize, length: 0 };

/// Puts text from the keyboard or an input method into the focused field. `caret`: it is still being composed.
fn put(u: &mut Ui, s: &str, over: NSRange, caret: Option<usize>) {
    let Some((e, _)) = u.field() else { return };
    let (a, b) = if over.location != NSNotFound as usize {
        part(e, over)
    } else if let Some(m) = e.mark {
        m
    } else {
        (e.at.min(e.sel), e.at.max(e.sel))
    };
    (e.sel, e.at) = (a.min(e.text.len()), b.min(e.text.len()));
    u.typed(s);
    let Some((e, _)) = u.field() else { return };
    e.mark = None;
    if let Some(c) = caret {
        let new: Vec<char> = e.text[a..e.at].to_vec();
        e.mark = (!new.is_empty()).then_some((a, e.at));
        e.at = a + chars(&new, c);
        e.sel = e.at;
    }
}

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NexDriveView"]
    #[ivars = Vars]
    pub struct View;

    impl View {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
        #[unsafe(method(isOpaque))]
        fn is_opaque(&self) -> bool {
            true
        }
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }
        /// As on Windows, the click that brings the window to the front already counts.
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _: Option<&NSEvent>) -> bool {
            true
        }
        #[unsafe(method(mouseDownCanMoveWindow))]
        fn can_move_window(&self) -> bool {
            false
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: NSRect) {
            let Some(c) = NSGraphicsContext::currentContext().map(|c| c.CGContext()) else { return };
            let v = self.ivars();
            v.again.set(false);
            v.painting.set(true);
            let scale = self.window().map_or(2.0, |w| w.backingScaleFactor()) as f32;
            let done = with(|u| {
                u.g.set_dpi(96.0 * scale);
                u.g.ctx = Some(c.into());
                u.paint();
                u.g.ctx = None;
            });
            v.painting.set(false);
            win::lights();
            if done.is_some() {
                a11y::update(|| with(|u| u.tree()).unwrap_or_else(a11y::empty));
            }
            self.pace(v.again.get());
        }
        /// The display is about to show another frame.
        #[unsafe(method(nextFrame:))]
        fn next_frame(&self, _: &AnyObject) {
            self.setNeedsDisplay(true);
        }
        #[unsafe(method(viewDidChangeBackingProperties))]
        fn backing_changed(&self) {
            self.setNeedsDisplay(true);
        }

        // ---- mouse ----

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, ev: &NSEvent) {
            self.drop_mark();
            self.ivars().skip_up.set(true);
            let f = ev.modifierFlags();
            if f.contains(NSEventModifierFlags::Control) {
                return self.at(ev, |u| u.right_up());
            }
            let (x, y) = self.point(ev);
            if with(|u| u.is_caption(x, y)) == Some(true) {
                return if ev.clickCount() == 2 { win::title_clicked() } else { self.window().map(|w| w.performWindowDragWithEvent(ev)).unwrap_or_default() };
            }
            self.ivars().skip_up.set(false);
            let (cmd, shift) = (f.contains(NSEventModifierFlags::Command), f.contains(NSEventModifierFlags::Shift));
            self.at(ev, |u| u.mouse_down(cmd, shift, ev.clickCount() == 2))
        }
        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, ev: &NSEvent) {
            if self.ivars().skip_up.get() {
                return;
            }
            self.at(ev, |u| u.mouse_move());
            if self.ivars().drag_wanted.replace(false) {
                self.drag_out(ev);
            }
        }
        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, ev: &NSEvent) {
            if !self.ivars().skip_up.replace(false) {
                self.at(ev, |u| u.mouse_up())
            }
        }
        #[unsafe(method(rightMouseDown:))]
        fn right_down(&self, ev: &NSEvent) {
            self.at(ev, |u| u.right_up())
        }
        #[unsafe(method(rightMouseUp:))]
        fn right_up(&self, _: &NSEvent) {}
        /// The back button of a mouse.
        #[unsafe(method(otherMouseUp:))]
        fn other_up(&self, ev: &NSEvent) {
            if ev.buttonNumber() == 3 {
                go(|u| u.act(Act::Back))
            }
        }
        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, ev: &NSEvent) {
            self.at(ev, |u| u.mouse_move())
        }
        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _: &NSEvent) {
            go(|u| u.m = (-1.0, -1.0))
        }
        #[unsafe(method(scrollWheel:))]
        fn scroll(&self, ev: &NSEvent) {
            let (dx, dy) = (ev.scrollingDeltaX() as f32, ev.scrollingDeltaY() as f32);
            if dx == 0.0 && dy == 0.0 {
                return;
            }
            let zoom = ev.modifierFlags().contains(NSEventModifierFlags::Command);
            self.at(ev, |u| match (ev.hasPreciseScrollingDeltas(), zoom) {
                (true, true) => u.pinch(1.01f32.powf(dy)),
                (true, false) => u.glide(dx, dy),
                // One notch of a mouse wheel is a line or less at first and grows with speed. With shift, macOS
                // turns it sideways.
                _ => {
                    let d = if dy != 0.0 { dy } else { dx };
                    u.wheel(d.signum() * (d.abs() * 0.5).clamp(0.5, 5.0), zoom)
                }
            })
        }
        #[unsafe(method(magnifyWithEvent:))]
        fn magnify(&self, ev: &NSEvent) {
            self.at(ev, |u| u.pinch(1.0 + ev.magnification() as f32))
        }

        // ---- keyboard ----

        #[unsafe(method(keyDown:))]
        fn key_down(&self, ev: &NSEvent) {
            let f = ev.modifierFlags();
            let (cmd, shift) = (f.contains(NSEventModifierFlags::Command), f.contains(NSEventModifierFlags::Shift));
            let typing = with(|u| u.focus != Field::None).unwrap_or(false);
            if self.composing() || (typing && !cmd) {
                return self.interpretKeyEvents(&NSArray::from_slice(&[ev]));
            }
            let c = ev.charactersIgnoringModifiers().map(|s| s.to_string()).unwrap_or_default();
            let k = vk(ev.keyCode(), &c);
            let ctrl = cmd || f.contains(NSEventModifierFlags::Control);
            go(|u| match (cmd, k) {
                (true, BACK) if typing => {
                    u.key(HOME, false, true);
                    u.key(BACK, false, false)
                }
                (true, LEFT) if typing => u.key(HOME, false, shift),
                (true, RIGHT) if typing => u.key(END, false, shift),
                (true, UP) if typing || u.viewer.is_some() => u.key(HOME, false, shift),
                (true, DOWN) if typing || u.viewer.is_some() => u.key(END, false, shift),
                // The same as in Finder.
                (true, BACK) => u.key(DEL, false, shift),
                (true, UP) => u.key(BACK, false, false),
                (true, DOWN) => u.key(ENTER, false, false),
                (true, 0) if c == "[" => u.key(BACK, false, false),
                // The menu of the selected files, as with the menu key on Windows.
                (false, ENTER) if ctrl => u.menu_key(),
                (false, _) if shift && ev.keyCode() == 109 => u.menu_key(), // F10
                (_, 0) => {}
                _ => u.key(k, ctrl, shift),
            })
        }
        #[unsafe(method(copy:))]
        fn copy(&self, _: Option<&AnyObject>) {
            go(|u| u.key(b'C' as u16, true, false))
        }
        #[unsafe(method(cut:))]
        fn cut(&self, _: Option<&AnyObject>) {
            go(|u| u.key(b'X' as u16, true, false))
        }
        #[unsafe(method(paste:))]
        fn paste(&self, _: Option<&AnyObject>) {
            go(|u| u.key(b'V' as u16, true, false))
        }
        #[unsafe(method(selectAll:))]
        fn select_all(&self, _: Option<&AnyObject>) {
            go(|u| u.key(b'A' as u16, true, false))
        }

        // ---- files dragged over the window ----

        #[unsafe(method(draggingEntered:))]
        fn drag_enter(&self, d: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            self.over(d, true)
        }
        #[unsafe(method(draggingUpdated:))]
        fn drag_over(&self, d: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            self.over(d, true)
        }
        #[unsafe(method(draggingExited:))]
        fn drag_leave(&self, _: Option<&ProtocolObject<dyn NSDraggingInfo>>) {
            go(|u| {
                u.shell_drop = false;
                u.m = (-1.0, -1.0);
            })
        }
        #[unsafe(method(performDragOperation:))]
        fn dropped(&self, d: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            self.take(d)
        }

        // ---- VoiceOver ----

        #[unsafe(method(accessibilityChildren))]
        fn ax_children(&self) -> *mut AnyObject {
            a11y::children() as _
        }
        #[unsafe(method(accessibilityFocusedUIElement))]
        fn ax_focused(&self) -> *mut AnyObject {
            a11y::focused() as _
        }
        #[unsafe(method(accessibilityHitTest:))]
        fn ax_hit(&self, p: NSPoint) -> *mut AnyObject {
            a11y::hit(p.x, p.y) as _
        }
        #[unsafe(method(isAccessibilityElement))]
        fn ax_element(&self) -> bool {
            false
        }
    }

    unsafe impl NSObjectProtocol for View {}

    unsafe impl NSTextInputClient for View {
        #[unsafe(method(insertText:replacementRange:))]
        fn insert_text(&self, s: &AnyObject, over: NSRange) {
            let s = text_of(s);
            go(|u| put(u, &s, over, None))
        }
        #[unsafe(method(setMarkedText:selectedRange:replacementRange:))]
        fn set_marked(&self, s: &AnyObject, sel: NSRange, over: NSRange) {
            let s = text_of(s);
            go(|u| put(u, &s, over, Some(sel.location.saturating_add(sel.length))))
        }
        #[unsafe(method(unmarkText))]
        fn unmark(&self) {
            end_mark()
        }
        #[unsafe(method(doCommandBySelector:))]
        fn do_command(&self, s: Sel) {
            for (k, word, shift) in command(&s.name().to_string_lossy()) {
                go(|u| u.key(k, word, shift))
            }
        }
        #[unsafe(method(selectedRange))]
        fn selected_range(&self) -> NSRange {
            field(|e| {
                let (a, b) = (units(&e.text, e.at.min(e.sel)), units(&e.text, e.at.max(e.sel)));
                NSRange::new(a, b - a)
            })
            .unwrap_or(NOWHERE)
        }
        #[unsafe(method(markedRange))]
        fn marked_range(&self) -> NSRange {
            field(|e| e.mark.map(|(a, b)| NSRange::new(units(&e.text, a), units(&e.text, b) - units(&e.text, a)))).flatten().unwrap_or(NOWHERE)
        }
        #[unsafe(method(hasMarkedText))]
        fn has_marked(&self) -> bool {
            self.composing()
        }
        /// Vietnamese input methods read back what was typed. Passwords stay in here.
        #[unsafe(method_id(attributedSubstringForProposedRange:actualRange:))]
        fn substring(&self, q: NSRange, actual: *mut NSRange) -> Option<Retained<NSAttributedString>> {
            typed_text(q).map(|(s, at)| {
                if let Some(o) = unsafe { actual.as_mut() } {
                    *o = at;
                }
                NSAttributedString::from_nsstring(&NSString::from_str(&s))
            })
        }
        #[unsafe(method_id(validAttributesForMarkedText))]
        fn valid_attributes(&self) -> Retained<NSArray<NSString>> {
            NSArray::new()
        }
        /// Where the candidate window goes.
        #[unsafe(method(firstRectForCharacterRange:actualRange:))]
        fn first_rect(&self, q: NSRange, _: *mut NSRange) -> NSRect {
            let at = with(|u| {
                let (e, g) = u.field()?;
                let n = part(e, q).0;
                Some(NSRect::new(NSPoint::new(e.x_of(g, n) as f64, (e.area.y + e.area.h / 2.0 - 10.0) as f64), NSSize::new(1.0, 20.0)))
            });
            let q = self.convertRect_toView(at.flatten().unwrap_or_default(), None);
            self.window().map_or(q, |w| w.convertRectToScreen(q))
        }
        #[unsafe(method(characterIndexForPoint:))]
        fn index_at(&self, _: NSPoint) -> usize {
            NSNotFound as usize
        }
    }
);

fn end_mark() {
    go(|u| {
        if let Some((e, _)) = u.field() {
            e.mark = None
        }
    })
}
fn field<T>(f: impl FnOnce(&Edit) -> T) -> Option<T> {
    with(|u| u.field().map(|(e, _)| f(e))).flatten()
}
fn typed_text(q: NSRange) -> Option<(String, NSRange)> {
    field(|e| {
        let (a, b) = part(e, q);
        let from = units(&e.text, a);
        (!e.secret && a < b).then(|| (e.text[a..b].iter().collect(), NSRange::new(from, units(&e.text, b) - from)))
    })
    .flatten()
}
fn text_of(o: &AnyObject) -> String {
    match o.downcast_ref::<NSAttributedString>() {
        Some(a) => a.string().to_string(),
        None => o.downcast_ref::<NSString>().map(|s| s.to_string()).unwrap_or_default(),
    }
}
fn files(d: &ProtocolObject<dyn NSDraggingInfo>) -> Vec<PathBuf> {
    win::files_on(&d.draggingPasteboard())
}

impl View {
    pub fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Vars::default());
        let v: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        v.setWantsLayer(true);
        v.setLayerContentsRedrawPolicy(NSViewLayerContentsRedrawPolicy::DuringViewResize);
        let o = NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::MouseMoved | NSTrackingAreaOptions::ActiveInActiveApp | NSTrackingAreaOptions::InVisibleRect;
        let t = unsafe { NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), NSRect::default(), o, Some(&v), None) };
        v.addTrackingArea(&t);
        // Promises are how the app's own files come back over the window.
        let mut kinds = vec![unsafe { NSPasteboardTypeFileURL }.into()];
        kinds.extend(NSFilePromiseReceiver::readableDraggedTypes().iter());
        v.registerForDraggedTypes(&NSArray::from_retained_slice(&kinds));
        v
    }

    /// Asks for a frame. While one is being drawn, the display decides when the next one comes.
    pub fn invalidate(&self) {
        if self.ivars().painting.get() { self.ivars().again.set(true) } else { self.setNeedsDisplay(true) }
    }
    fn pace(&self, on: bool) {
        let mut link = self.ivars().link.borrow_mut();
        if link.is_none() && on {
            *link = Some(self.clock());
        }
        if let Some(l) = &*link {
            unsafe {
                if l.class().instance_method(sel!(setPaused:)).is_some() {
                    let _: () = msg_send![l, setPaused: !on];
                } else {
                    // An ordinary timer: "never" is far away.
                    let at = if on { NSDate::now() } else { NSDate::distantFuture() };
                    let _: () = msg_send![l, setFireDate: &*at];
                }
            }
        }
    }
    fn clock(&self) -> Retained<AnyObject> {
        unsafe {
            if self.respondsToSelector(sel!(displayLinkWithTarget:selector:)) {
                let l = self.displayLinkWithTarget_selector(self, sel!(nextFrame:));
                l.addToRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSRunLoopCommonModes);
                return Retained::cast_unchecked(l);
            }
            let t = NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(1.0 / 60.0, self, sel!(nextFrame:), None, true);
            NSRunLoop::mainRunLoop().addTimer_forMode(&t, NSRunLoopCommonModes);
            Retained::cast_unchecked(t)
        }
    }

    fn point(&self, ev: &NSEvent) -> (f32, f32) {
        let p = self.convertPoint_fromView(ev.locationInWindow(), None);
        (p.x as f32, p.y as f32)
    }
    fn at(&self, ev: &NSEvent, f: impl FnOnce(&mut Ui)) {
        let m = self.point(ev);
        go(|u| {
            u.m = m;
            f(u)
        })
    }

    fn composing(&self) -> bool {
        field(|e| e.mark.is_some()).unwrap_or(false)
    }
    /// A click ends what an input method was composing.
    fn drop_mark(&self) {
        if self.composing() {
            end_mark();
            if let Some(c) = self.inputContext() {
                c.discardMarkedText();
            }
        }
    }

    /// Called while `Ui` is borrowed, so the drag starts once the event has been handled.
    pub fn want_drag(&self) {
        self.ivars().drag_wanted.set(!self.ivars().dragging.get());
    }
    fn drag_out(&self, ev: &NSEvent) {
        let Some(Some((engine, ids))) = with(|u| u.drag_files()) else { return };
        self.ivars().dragging.set(true);
        self.ivars().skip_up.set(true);
        let end = || {
            win::view().inspect(|v| v.ivars().dragging.set(false));
            go(|u| u.end_drag())
        };
        if let Err(e) = drag::run(self, ev, engine, ids, end) {
            end();
            go(|u| u.toast(false, &e.to_string(), None))
        }
    }
    fn take(&self, d: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
        self.over(d, false);
        if self.ivars().dragging.get() {
            go(|u| u.mouse_up());
            return true;
        }
        let f = files(d);
        if f.is_empty() {
            return false;
        }
        go(|u| {
            let to = u.drop_folder();
            u.upload(f, to)
        });
        true
    }
    fn over(&self, d: &ProtocolObject<dyn NSDraggingInfo>, on: bool) -> NSDragOperation {
        let p = self.convertPoint_fromView(d.draggingLocation(), None);
        let own = self.ivars().dragging.get();
        let any = own || !files(d).is_empty();
        let ok = with(|u| {
            u.m = (p.x as f32, p.y as f32);
            u.shell_drop = on && any && !own && u.engine.is_some();
            if own { u.can_drop() } else { u.shell_drop }
        });
        redraw(win::Win);
        if ok == Some(true) { NSDragOperation::Copy } else { NSDragOperation::None }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_positions_survive_emoji() {
        let t: Vec<char> = "a😀ế".chars().collect();
        assert_eq!((0..=3).map(|i| units(&t, i)).collect::<Vec<_>>(), [0, 1, 3, 4]);
        assert_eq!([0, 1, 3, 4, 9].map(|u| chars(&t, u)), [0, 1, 2, 3, 3]);
        assert_eq!(chars(&t, NSNotFound as usize), 3);
    }

    #[test]
    fn editing_commands_become_keys() {
        assert_eq!(command("moveWordLeftAndModifySelection:"), [(LEFT, true, true)]);
        assert_eq!(command("deleteBackward:"), [(BACK, false, false)]);
        assert_eq!(command("insertBacktab:"), [(TAB, false, true)]);
        assert_eq!(command("deleteToBeginningOfLine:").len(), 2);
        assert!(command("noop:").is_empty());
        assert_eq!((vk(0, "a"), vk(8, "C"), vk(36, "\r"), vk(33, "[")), (0x41, 0x43, ENTER, 0));
    }
}
