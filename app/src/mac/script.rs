//! For UI tests in debug builds: `NEXDRIVE_SCRIPT` names a file whose lines are carried out as real events.
//!
//! `wait 500`, `move x y`, `click x y`, `double x y`, `right x y`, `down x y`, `drag x y`, `up x y`, `scroll dy`,
//! `key 53 [cmd shift opt ctrl]` (hardware key code), `type text`, `size w h`, `shot file.png`, `real file.png` (with the window buttons), `time` (milliseconds
//! for a frame), `quit`.
use crate::gfx::canvas;
use crate::win::{Win, quit, size, view, with};
use objc2::rc::Retained;
use objc2::{MainThreadOnly as _, msg_send};
use objc2_app_kit::*;
use objc2_core_foundation::{CFRetained, CFString, CFURL, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGBitmapContextCreateImage, CGContext, CGImage};
use objc2_foundation::*;
use objc2_image_io::CGImageDestination;
use std::collections::VecDeque;
use std::ptr::NonNull;
use std::time::Instant;

pub fn start() {
    let Some(f) = std::env::var_os("NEXDRIVE_SCRIPT") else { return };
    let lines: VecDeque<String> = std::fs::read_to_string(f).expect("script").lines().map(Into::into).collect();
    next(lines);
}
fn next(mut lines: VecDeque<String>) {
    let Some(l) = lines.pop_front() else { return };
    let wait = l.strip_prefix("wait ").and_then(|n| n.parse().ok());
    if wait.is_none() && !l.is_empty() {
        run(&l);
    }
    let ns = wait.unwrap_or(30i64) * 1_000_000;
    let _ = dispatch2::DispatchQueue::main().after(dispatch2::DispatchTime::NOW.time(ns), move || next(lines));
}
fn mouse(kind: NSEventType, x: f64, y: f64, clicks: isize) {
    let Some(w) = view().and_then(|v| v.window()) else { return };
    let p = NSPoint::new(x, w.contentView().map_or(0.0, |v| v.frame().size.height) - y);
    let t = NSProcessInfo::processInfo().systemUptime();
    let e = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(kind, p, NSEventModifierFlags::empty(), t, w.windowNumber(), None, 0, clicks, 1.0);
    // Not through the application: the test must not depend on which window is in front.
    match (e, view()) {
        (Some(e), Some(v)) => match kind {
            NSEventType::MouseMoved => v.mouseMoved(&e),
            _ => w.sendEvent(&e),
        },
        _ => eprintln!("no event"),
    }
}
fn key(code: u16, chars: &str, f: NSEventModifierFlags) {
    let Some(w) = view().and_then(|v| v.window()) else { return };
    let s = NSString::from_str(chars);
    let e = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(NSEventType::KeyDown, NSPoint::default(), f, 0.0, w.windowNumber(), None, &s, &s, false, code);
    let Some(e) = e else { return };
    let menu = NSApplication::sharedApplication(w.mtm()).mainMenu();
    if !(f.contains(NSEventModifierFlags::Command) && menu.is_some_and(|m| m.performKeyEquivalent(&e))) {
        view().inspect(|v| v.keyDown(&e));
    }
}
fn run(l: &str) {
    let mut p = l.split(' ');
    let cmd = p.next().unwrap_or("");
    let rest = l[cmd.len()..].trim_start().to_string();
    let n: Vec<f64> = p.clone().map_while(|v| v.parse().ok()).collect();
    use NSEventType as E;
    match (cmd, &n[..]) {
        ("move", [x, y]) => mouse(E::MouseMoved, *x, *y, 0),
        ("down", [x, y]) => mouse(E::LeftMouseDown, *x, *y, 1),
        ("drag", [x, y]) => mouse(E::LeftMouseDragged, *x, *y, 1),
        ("up", [x, y]) => mouse(E::LeftMouseUp, *x, *y, 1),
        ("right", [x, y]) => mouse(E::RightMouseDown, *x, *y, 1),
        ("click" | "double", [x, y]) => {
            for i in 1..=if cmd == "double" { 2 } else { 1 } {
                mouse(E::LeftMouseDown, *x, *y, i);
                mouse(E::LeftMouseUp, *x, *y, i);
            }
        }
        ("scroll", [dy]) => drop(with(|u| u.glide(0.0, *dy as f32))),
        ("pinch", [k]) => drop(with(|u| u.pinch(*k as f32))),
        ("key", [code, ..]) => {
            let mut f = NSEventModifierFlags::empty();
            for (n, m) in [("cmd", NSEventModifierFlags::Command), ("shift", NSEventModifierFlags::Shift), ("opt", NSEventModifierFlags::Option), ("ctrl", NSEventModifierFlags::Control)] {
                f.set(m, l.split(' ').any(|w| w == n));
            }
            let c = l.split(' ').skip(2).find(|w| w.chars().count() == 1).unwrap_or(match *code as u16 {
                36 => "\r",
                48 => "\t",
                51 => "\u{7f}",
                53 => "\u{1b}",
                123 => "\u{f702}",
                124 => "\u{f703}",
                125 => "\u{f701}",
                126 => "\u{f700}",
                _ => "",
            });
            key(*code as u16, c, f)
        }
        ("type", _) => {
            if let Some(v) = view() {
                let s = NSString::from_str(&rest);
                unsafe { v.insertText_replacementRange(&s, NSRange::new(NSNotFound as usize, 0)) };
            }
        }
        ("mark", _) => {
            if let Some(v) = view() {
                let s = NSString::from_str(&rest);
                unsafe { v.setMarkedText_selectedRange_replacementRange(&s, NSRange::new(s.length(), 0), NSRange::new(NSNotFound as usize, 0)) };
            }
        }
        ("size", [w, h]) => {
            if let Some(v) = view().and_then(|v| v.window()) {
                v.setContentSize(NSSize::new(*w, *h))
            }
        }
        ("shot", _) => shot(&rest),
        // What VoiceOver gets to see.
        ("ax", _) => {
            fn walk(o: &NSObject, deep: usize) {
                let v: *mut NSArray<NSObject> = unsafe { msg_send![o, accessibilityChildren] };
                for c in unsafe { v.as_ref() }.map(|a| a.to_vec()).unwrap_or_default() {
                    let (role, name): (Option<Retained<NSString>>, Option<Retained<NSString>>) = unsafe { (msg_send![&c, accessibilityRole], msg_send![&c, accessibilityLabel]) };
                    let title: Option<Retained<NSString>> = unsafe { msg_send![&c, accessibilityTitle] };
                    let text = |s: Option<Retained<NSString>>| s.map(|s| s.to_string()).unwrap_or_default();
                    println!("ax {}{} {} {}", "  ".repeat(deep), text(role), text(title), text(name));
                    walk(&c, deep + 1);
                }
            }
            view().inspect(|v| walk(v, 0));
        }
        ("real", _) => real(&rest),
        ("time", _) => {
            let t = Instant::now();
            for _ in 0..20 {
                frame();
            }
            println!("frame: {:.1} ms", t.elapsed().as_secs_f64() * 50.0);
        }
        ("id", _) => println!("window {}", view().and_then(|v| v.window()).map_or(0, |w| w.windowNumber())),
        ("quit", _) => quit(),
        _ => eprintln!("script: {l}"),
    }
    view().inspect(|v| v.invalidate());
}
fn frame() -> Option<CFRetained<CGContext>> {
    let ((w, h), k) = (size(Win), 2.0);
    let c = canvas((w as f64 * k) as usize, (h as f64 * k) as usize)?;
    CGContext::translate_ctm(Some(&c), 0.0, h as f64 * k);
    CGContext::scale_ctm(Some(&c), k, -k);
    with(|u| {
        u.g.set_dpi(192.0);
        u.g.ctx = Some(c.clone());
        u.paint();
        u.g.ctx = None;
    })?;
    Some(c)
}
/// The window as it is on screen, with its buttons. An app may look at its own windows without permission.
fn real(to: &str) {
    unsafe extern "C-unwind" {
        fn CGWindowListCreateImage(area: CGRect, what: u32, window: u32, how: u32) -> Option<NonNull<CGImage>>;
    }
    let Some(w) = view().and_then(|v| v.window()) else { return };
    let none = CGRect { origin: CGPoint { x: f64::INFINITY, y: f64::INFINITY }, size: CGSize { width: 0.0, height: 0.0 } };
    save(unsafe { CGWindowListCreateImage(none, 8, w.windowNumber() as u32, 9).map(|i| CFRetained::from_raw(i)) }, to)
}
fn shot(to: &str) {
    save(frame().and_then(|c| CGBitmapContextCreateImage(Some(&c))), to)
}
fn save(i: Option<CFRetained<CGImage>>, to: &str) {
    let done = move || unsafe {
        let i = i?;
        let u = CFURL::from_file_path(to)?;
        let d = CGImageDestination::with_url(&u, &CFString::from_static_str("public.png"), 1, None)?;
        d.add_image(&i, None);
        d.finalize().then_some(())
    };
    if done().is_none() {
        eprintln!("shot failed: {to}");
    }
}
