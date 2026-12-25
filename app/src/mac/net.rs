//! The macOS end of [`crate::update`]: requests through the system's curl, and putting a new app in place.
use anyhow::{Result, bail};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const MANIFEST: &str = "https://github.com/tuancris/nex-drive/releases/latest/download/update-macos.json";
pub const PACKAGE: &str = "dmg";
/// Releases without a manifest of their own for macOS still have this one, which names the version.
const OTHER: &str = "https://github.com/tuancris/nex-drive/releases/latest/download/update.json";
const DMG: &str = "https://github.com/tuancris/nex-drive/releases/latest/download/NexDrive.dmg";

fn curl(url: &str) -> Result<Command> {
    let proto = if url.starts_with("https://") {
        "=https"
    } else if url.starts_with("http://127.0.0.1") {
        "=http"
    } else {
        bail!("url")
    };
    let mut c = Command::new("/usr/bin/curl");
    // -q: the user's own curl settings have no say here.
    c.args(["-q", "-sSfL", "--proto", proto, "--connect-timeout", "15", "--speed-time", "30", "--speed-limit", "1", "-A"]);
    c.arg(concat!("NexDrive/", env!("CARGO_PKG_VERSION"))).stdin(Stdio::null()).stderr(Stdio::piped());
    Ok(c)
}

pub fn get(url: &str, max: u64, mut sink: impl FnMut(&[u8], u64) -> Result<()>) -> Result<()> {
    let mut p = curl(url)?.arg("--").arg(url).stdout(Stdio::piped()).spawn()?;
    let mut out = p.stdout.take().expect("piped");
    let mut buf = vec![0u8; 64 << 10];
    let mut total = 0u64;
    let mut read = || loop {
        let n = out.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        total += n as u64;
        if total > max {
            bail!("size");
        }
        sink(&buf[..n], total)?;
    };
    if let Err(e) = read() {
        let _ = p.kill();
        let _ = p.wait();
        return Err(e);
    }
    let r = p.wait_with_output()?;
    if !r.status.success() {
        let s = String::from_utf8_lossy(&r.stderr);
        bail!("{}", s.lines().last().unwrap_or("curl").trim_start_matches("curl: "));
    }
    Ok(())
}

/// The newest manifest, and whether it is the one for macOS.
pub fn manifest(url: &str, max: u64) -> Result<(Vec<u8>, bool)> {
    let read = |url: &str| {
        let mut raw = vec![];
        get(url, max, |b, _| Ok(raw.extend_from_slice(b))).map(|_| raw)
    };
    match read(url) {
        Ok(v) => Ok((v, true)),
        Err(e) if url != MANIFEST || !e.to_string().contains("404") => Err(e),
        Err(_) => Ok((read(OTHER)?, false)),
    }
}
/// Whether the newest release has an app for macOS.
pub fn published() -> bool {
    curl(DMG).and_then(|mut c| Ok(c.args(["-I", "-o", "/dev/null", "--", DMG]).status()?)).is_ok_and(|s| s.success())
}

/// The bundle this process runs from.
pub fn bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let app = exe.ancestors().nth(3)?;
    (app.extension()? == "app").then(|| app.to_path_buf())
}

/// Waits for the app to close, swaps the bundle for the one in the disk image and opens it again. If anything goes
/// wrong the old one stays, or comes back.
const SWAP: &str = r#"
dmg="$1"; app="$2"; pid="$3"; open="$4"
new="$app.new"; old="$app.old"
mnt=$(mktemp -d /tmp/nexdrive-update.XXXXXX) || exit 1
for i in $(seq 150); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
swap() {
    hdiutil attach -quiet -nobrowse -readonly -mountpoint "$mnt" "$dmg" || return 1
    [ "$(defaults read "$mnt/NexDrive.app/Contents/Info" CFBundleIdentifier)" = io.github.tuancris.nexdrive ] || return 1
    rm -rf "$new" "$old"
    ditto "$mnt/NexDrive.app" "$new" && codesign --verify --deep "$new" || return 1
    mv "$app" "$old" || return 1
    mv "$new" "$app" || { mv "$old" "$app"; return 1; }
    rm -rf "$old"
}
swap; result=$?
rm -rf "$new"
hdiutil detach -quiet "$mnt" 2>/dev/null || hdiutil detach -quiet -force "$mnt" 2>/dev/null
rmdir "$mnt" 2>/dev/null
[ "$open" = 1 ] && open "$app"
exit $result
"#;
fn swap(dmg: &Path, app: &Path, pid: u32, open: bool) -> Command {
    let mut c = Command::new("/bin/sh");
    c.args(["-c", SWAP, "nexdrive-update"]).arg(dmg).arg(app).arg(pid.to_string()).arg(if open { "1" } else { "0" });
    c.env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin").current_dir("/").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    c
}
pub fn launch(p: &Path) -> Result<()> {
    use std::os::unix::process::CommandExt as _;
    let Some(app) = bundle() else { bail!("not installed") };
    // In a group of its own, so that it outlives this process.
    swap(p, &app, std::process::id(), true).process_group(0).spawn()?;
    crate::win::quit();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    #[test]
    fn downloads_report_errors() {
        let s = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", s.local_addr().unwrap());
        std::thread::spawn(move || {
            for c in s.incoming().flatten() {
                let mut c = c;
                let mut b = [0u8; 2048];
                let n = c.read(&mut b).unwrap_or(0);
                let ok = String::from_utf8_lossy(&b[..n]).starts_with("GET /ok ");
                let r = if ok { "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello" } else { "HTTP/1.1 404 No\r\nContent-Length: 0\r\n\r\n" };
                let _ = c.write_all(r.as_bytes());
            }
        });
        let mut got = vec![];
        get(&format!("{base}/ok"), 10, |b, _| Ok(got.extend_from_slice(b))).unwrap();
        assert_eq!(got, b"hello");
        assert_eq!(get(&format!("{base}/ok"), 3, |_, _| Ok(())).unwrap_err().to_string(), "size");
        assert!(get(&format!("{base}/no"), 9, |_, _| Ok(())).unwrap_err().to_string().contains("404"));
        assert!(get("http://example.com/x", 9, |_, _| Ok(())).is_err(), "only https");
        assert!(get("file:///etc/hosts", 9, |_, _| Ok(())).is_err());
    }

    /// Replaces a pretend app with the one from a real disk image, and leaves it alone when the image is no good.
    #[test]
    fn swaps_the_app() {
        let t = std::env::temp_dir().join(format!("nexdrive-swap-{}", std::process::id()));
        let make = |dir: &Path, id: &str, v: &str| {
            let c = dir.join("NexDrive.app/Contents");
            std::fs::create_dir_all(c.join("MacOS")).unwrap();
            std::fs::copy("/usr/bin/true", c.join("MacOS/NexDrive")).unwrap();
            let p = format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{id}</string><key>CFBundleExecutable</key><string>NexDrive</string><key>V</key><string>{v}</string></dict></plist>");
            std::fs::write(c.join("Info.plist"), p).unwrap();
            let app = dir.join("NexDrive.app");
            assert!(Command::new("codesign").args(["-s", "-", "-f"]).arg(&app).stderr(Stdio::null()).status().unwrap().success());
            app
        };
        let image = |id: &str, v: &str| {
            let dir = t.join(format!("src-{v}"));
            make(&dir, id, v);
            let dmg = t.join(format!("{v}.dmg"));
            let ok = Command::new("hdiutil").args(["create", "-quiet", "-srcfolder"]).arg(&dir).arg(&dmg).status().unwrap();
            assert!(ok.success());
            dmg
        };
        let app = make(&t.join("Applications"), "io.github.tuancris.nexdrive", "old");
        let version = || std::fs::read_to_string(app.join("Contents/Info.plist")).unwrap();
        let bad = image("com.example.other", "bad");
        assert!(!swap(&bad, &app, u32::MAX >> 1, false).status().unwrap().success());
        assert!(version().contains("old"));
        let good = image("io.github.tuancris.nexdrive", "fresh");
        assert!(swap(&good, &app, u32::MAX >> 1, false).status().unwrap().success());
        assert!(version().contains("fresh"));
        assert_eq!(std::fs::read_dir(t.join("Applications")).unwrap().count(), 1, "nothing is left behind");
        std::fs::remove_dir_all(t).unwrap();
    }
}
