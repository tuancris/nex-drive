//! Automatic updates from GitHub Releases. Nothing is trusted except the Ed25519 signature on the manifest:
//! the manifest names the version and the SHA-256 of the installer, and both are checked before anything runs.
use crate::account::{Msg, Post, root};
use crate::win;
use anyhow::{Result, bail};
use nex_core::update::{KEY, parse, verify};
use std::io::Write as _;
use std::path::PathBuf;

#[cfg_attr(windows, path = "net_win.rs")]
#[cfg_attr(target_os = "macos", path = "mac/net.rs")]
mod net;
#[cfg(target_os = "macos")]
pub use net::bundle;
use net::{MANIFEST, PACKAGE, get, launch, manifest, published};

pub const PAGE: &str = "https://github.com/tuancris/nex-drive/releases/latest";
const MAX_MANIFEST: u64 = 64 << 10;
const MAX_SETUP: u64 = 200 << 20;

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Idle,
    Checking,
    Latest,
    /// Version, bytes received, total.
    Loading(String, u64, u64),
    Ready(Found),
    /// Portable copy: there is no installer to run, so only point to the download page.
    Page(String),
    Failed(String),
}
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub version: String,
    pub path: PathBuf,
    sha256: String,
}

/// Checks and downloads on its own thread, reporting through `post`.
pub fn check(post: Post) {
    std::thread::spawn(move || {
        post.send(Msg::Update(State::Checking));
        let s = run(&post).unwrap_or_else(|e| State::Failed(e.to_string()));
        post.send(Msg::Update(s));
    });
}

fn run(post: &Post) -> Result<State> {
    let url = std::env::var("NEXDRIVE_UPDATE_URL").unwrap_or_else(|_| MANIFEST.into());
    // `ours`: it describes the package for this system.
    let (raw, ours) = manifest(&url, MAX_MANIFEST)?;
    let m = verify(&raw, KEY)?;
    if parse(&m.version) <= parse(env!("CARGO_PKG_VERSION")) {
        return Ok(State::Latest);
    }
    if !ours && !published() {
        return Ok(State::Latest);
    }
    if !ours || !win::installed() {
        return Ok(State::Page(m.version));
    }
    let dir = root().join("update");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("NexDrive-Setup-{}.{PACKAGE}", m.version));
    let found = Found { version: m.version.clone(), path: path.clone(), sha256: m.sha256.to_lowercase() };
    if intact(&found) {
        return Ok(State::Ready(found));
    }
    if m.size > MAX_SETUP {
        bail!("size");
    }
    // Older installers are no longer needed.
    for f in std::fs::read_dir(&dir)?.flatten() {
        let _ = std::fs::remove_file(f.path());
    }
    let tmp = path.with_extension("tmp");
    let mut out = std::fs::File::create(&tmp)?;
    let (mut n, mut shown) = (0, 0);
    get(&m.url, m.size, |b, _| {
        out.write_all(b)?;
        n += b.len() as u64;
        if n - shown > 256 << 10 {
            shown = n;
            post.send(Msg::Update(State::Loading(m.version.clone(), n, m.size)));
        }
        Ok(())
    })?;
    drop(out);
    std::fs::rename(&tmp, &path)?;
    if !intact(&found) {
        let _ = std::fs::remove_file(&path);
        bail!("SHA-256");
    }
    Ok(State::Ready(found))
}

fn intact(f: &Found) -> bool {
    std::fs::read(&f.path).is_ok_and(|b| win::sha256(&b) == Some(f.sha256.clone()))
}

/// Starts the installer, which closes this app, replaces it and opens it again.
pub fn install(f: &Found) -> Result<()> {
    // Checked again: the file may have been sitting on disk for days.
    if !intact(f) {
        let _ = std::fs::remove_file(&f.path);
        bail!("SHA-256");
    }
    launch(&f.path)
}
