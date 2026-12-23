//! Automatic updates from GitHub Releases. Nothing is trusted except the Ed25519 signature on the manifest:
//! the manifest names the version and the SHA-256 of the installer, and both are checked before anything runs.
use crate::account::{Msg, Post, root};
use crate::win;
use anyhow::{Context as _, Result, anyhow, bail};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use serde::{Deserialize, Serialize};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR, w};

/// Public half of the release key. The private half never leaves the release machine (see tools/release.ps1).
const KEY: &str = include_str!("../../assets/update.pub");
const MANIFEST: &str = "https://github.com/tuancris/nex-drive/releases/latest/download/update.json";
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

#[derive(Serialize, Deserialize)]
struct Signed {
    /// JSON text of [`Manifest`], signed byte for byte.
    payload: String,
    sig: String,
}
#[derive(Serialize, Deserialize, Clone)]
struct Manifest {
    version: String,
    url: String,
    sha256: String,
    size: u64,
}

fn parse(v: &str) -> Option<[u32; 3]> {
    let mut p = v.split('.').map(|x| x.parse().ok());
    let r = [p.next()??, p.next()??, p.next()??];
    p.next().is_none().then_some(r)
}

fn verify(raw: &[u8], key: &str) -> Result<Manifest> {
    let s: Signed = serde_json::from_slice(raw)?;
    let key: [u8; 32] = B64.decode(key.trim())?.try_into().map_err(|_| anyhow!("public key"))?;
    let sig: [u8; 64] = B64.decode(&s.sig)?.try_into().map_err(|_| anyhow!("signature"))?;
    ed25519_dalek::VerifyingKey::from_bytes(&key)?
        .verify_strict(s.payload.as_bytes(), &ed25519_dalek::Signature::from_bytes(&sig))
        .context("the update is not signed by the NexDrive release key")?;
    let m: Manifest = serde_json::from_str(&s.payload)?;
    // The version becomes part of a file name.
    parse(&m.version).ok_or_else(|| anyhow!("version"))?;
    Ok(m)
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
    let mut raw = vec![];
    get(&url, MAX_MANIFEST, |b, _| Ok(raw.extend_from_slice(b)))?;
    let m = verify(&raw, KEY)?;
    if parse(&m.version) <= parse(env!("CARGO_PKG_VERSION")) {
        return Ok(State::Latest);
    }
    if !win::installed() {
        return Ok(State::Page(m.version));
    }
    let dir = root().join("update");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("NexDrive-Setup-{}.exe", m.version));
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
fn launch(p: &Path) -> Result<()> {
    std::process::Command::new(p).args(["/S", "/UPDATE"]).spawn()?;
    Ok(())
}

struct H(*mut std::ffi::c_void);
impl H {
    fn new(p: *mut std::ffi::c_void) -> Result<H> {
        if p.is_null() { Err(windows::core::Error::from_thread().into()) } else { Ok(H(p)) }
    }
}
impl Drop for H {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn get(url: &str, max: u64, mut sink: impl FnMut(&[u8], u64) -> Result<()>) -> Result<()> {
    let rest = url.strip_prefix("https://").map(|r| (r, true)).or(url.strip_prefix("http://127.0.0.1").map(|_| (&url[7..], false)));
    let (rest, tls) = rest.ok_or_else(|| anyhow!("url"))?;
    let (host, path) = rest.split_once('/').ok_or_else(|| anyhow!("url"))?;
    let (host, port) = match host.split_once(':') {
        Some((h, p)) => (h, p.parse()?),
        None => (host, if tls { 443 } else { 80 }),
    };
    unsafe {
        let agent = HSTRING::from(concat!("NexDrive/", env!("CARGO_PKG_VERSION")));
        let s = H::new(WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(s.0, 15_000, 15_000, 30_000, 30_000)?;
        let c = H::new(WinHttpConnect(s.0, &HSTRING::from(host), port, 0))?;
        let flags = if tls { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let path = HSTRING::from(format!("/{path}"));
        let q = H::new(WinHttpOpenRequest(c.0, w!("GET"), &path, PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags))?;
        WinHttpSendRequest(q.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(q.0, std::ptr::null_mut())?;
        let (mut code, mut n) = (0u32, 4u32);
        WinHttpQueryHeaders(
            q.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut code as *mut u32 as _),
            &mut n,
            std::ptr::null_mut(),
        )?;
        if code != 200 {
            bail!("HTTP {code}");
        }
        let mut buf = vec![0u8; 64 << 10];
        let mut total = 0u64;
        loop {
            let mut n = 0;
            WinHttpReadData(q.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut n)?;
            if n == 0 {
                return Ok(());
            }
            total += n as u64;
            if total > max {
                bail!("size");
            }
            sink(&buf[..n as usize], total)?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn signed(k: &SigningKey, version: &str) -> Vec<u8> {
        let m = Manifest { version: version.into(), url: "https://x/y".into(), sha256: "00".into(), size: 1 };
        let payload = serde_json::to_string(&m).unwrap();
        let sig = B64.encode(k.sign(payload.as_bytes()).to_bytes());
        serde_json::to_vec(&Signed { payload, sig }).unwrap()
    }

    #[test]
    fn only_the_release_key_is_accepted() {
        let (k, other) = (SigningKey::from_bytes(&[7; 32]), SigningKey::from_bytes(&[8; 32]));
        let public = B64.encode(k.verifying_key().to_bytes());
        assert_eq!(verify(&signed(&k, "1.2.3"), &public).unwrap().version, "1.2.3");
        assert!(verify(&signed(&other, "1.2.3"), &public).is_err());
        let changed = String::from_utf8(signed(&k, "1.2.3")).unwrap().replace("1.2.3", "9.9.9");
        assert!(verify(changed.as_bytes(), &public).is_err());
        assert!(verify(&signed(&k, "1.2.3/../x"), &public).is_err(), "the version is used in a file name");
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(parse("0.10.0") > parse("0.9.9"));
        assert!(parse("0.2.0") <= parse("0.2.0"));
        assert_eq!(parse("1.2"), None);
    }

    #[test]
    fn release_key_is_valid() {
        let k: [u8; 32] = B64.decode(KEY.trim()).unwrap().try_into().unwrap();
        ed25519_dalek::VerifyingKey::from_bytes(&k).unwrap();
    }
}
