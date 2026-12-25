//! The Windows end of [`crate::update`]: WinHTTP, and starting the installer.
use anyhow::{Result, anyhow, bail};
use std::path::Path;
use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR, w};

pub const MANIFEST: &str = "https://github.com/tuancris/nex-drive/releases/latest/download/update.json";
pub const PACKAGE: &str = "exe";

/// The manifest, and whether it is the one for Windows, which it always is.
pub fn manifest(url: &str, max: u64) -> Result<(Vec<u8>, bool)> {
    let mut raw = vec![];
    get(url, max, |b, _| Ok(raw.extend_from_slice(b)))?;
    Ok((raw, true))
}
pub fn published() -> bool {
    true
}

pub fn launch(p: &Path) -> Result<()> {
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

pub fn get(url: &str, max: u64, mut sink: impl FnMut(&[u8], u64) -> Result<()>) -> Result<()> {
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
