#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! NexDrive for Windows. `nexdrive --demo` runs on a simulated channel stored on disk;
//! `--hidden` starts in the system tray.
mod a11y;
mod account;
mod drag;
mod doc;
mod docview;
mod edit;
mod gfx;
mod icons;
mod media;
mod screens;
mod sharing;
mod theme;
mod ui;
mod update;
mod win;

fn main() {
    let mut demo = false;
    let mut hidden = false;
    let mut files = vec![];
    for a in std::env::args_os().skip(1) {
        if a == "--demo" {
            demo = true;
        } else if a == "--hidden" {
            hidden = true;
        } else {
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
