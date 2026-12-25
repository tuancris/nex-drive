#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! NexDrive for Windows and macOS. `nexdrive --demo` runs on a simulated channel stored on disk;
//! `--hidden` starts in the system tray (the menu bar on macOS).
//!
//! State, layout and drawing are shared. Modules with a counterpart in `mac/` are what differs: the window, the
//! canvas, pictures and PDF, drag and drop, screen readers, and the network request behind updates.
mod a11y;
mod account;
#[cfg_attr(target_os = "macos", path = "mac/drag.rs")]
mod drag;
mod doc;
mod docview;
mod edit;
#[cfg_attr(target_os = "macos", path = "mac/gfx.rs")]
mod gfx;
mod icons;
#[cfg_attr(target_os = "macos", path = "mac/media.rs")]
mod media;
mod screens;
#[cfg(all(debug_assertions, target_os = "macos"))]
#[path = "mac/script.rs"]
mod script;
mod sharing;
mod theme;
mod ui;
mod update;
#[cfg(target_os = "macos")]
#[path = "mac/view.rs"]
mod view;
#[cfg_attr(target_os = "macos", path = "mac/win.rs")]
mod win;

/// Wording that depends on the system the app runs on.
pub fn own<'a>(windows: &'a str, mac: &'a str) -> &'a str {
    if cfg!(target_os = "macos") { mac } else { windows }
}

fn main() {
    let mut demo = false;
    let mut hidden = false;
    let mut files = vec![];
    for a in std::env::args_os().skip(1) {
        if a == "--demo" {
            demo = true;
        } else if a == "--hidden" {
            hidden = true;
        } else if !a.to_string_lossy().starts_with("-psn_") {
            files.extend(std::path::absolute(a));
        }
    }
    if win::hand_over(demo, hidden, &files) {
        return;
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .thread_stack_size(1 << 20)
        .enable_all()
        .build()
        .expect("could not create the runtime");
    if let Err(e) = win::run(rt.handle().clone(), demo, hidden, files) {
        eprintln!("{e}");
    }
    rt.shutdown_timeout(std::time::Duration::from_secs(1));
}
