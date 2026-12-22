#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! NexDrive for Windows. `nexdrive --demo` runs on a simulated channel stored on disk.
mod account;
mod edit;
mod gfx;
mod media;
mod screens;
mod theme;
mod ui;
mod win;

fn main() {
    let mut demo = false;
    let mut files = vec![];
    for a in std::env::args_os().skip(1) {
        if a == "--demo" {
            demo = true;
        } else {
            files.extend(std::path::absolute(a));
        }
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .thread_stack_size(1 << 20)
        .enable_all()
        .build()
        .expect("could not create the runtime");
    if let Err(e) = win::run(rt.handle().clone(), demo, files) {
        eprintln!("{e}");
    }
    rt.shutdown_timeout(std::time::Duration::from_secs(1));
}
