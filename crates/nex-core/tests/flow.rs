//! Runs the whole engine on a simulated channel: what users do, end to end.
use nex_core::local::LocalRemote;
use nex_core::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tempfile::TempDir;

const MB: usize = 1 << 20;

struct Dev {
    e: Engine,
    ev: std::sync::mpsc::Receiver<Event>,
}
fn dev(dir: &Path, r: &Arc<LocalRemote>) -> Dev {
    dev_on(dir, r, Os { inbox: Some(dir.join("inbox")), pack_every: Duration::from_millis(50), ..Default::default() })
}
fn small(p: &Path, kind: &str, n: usize) -> Option<Vec<u8>> {
    let b = std::fs::read(p).ok().filter(|b| b.starts_with(b"PIC"))?;
    let mut v = vec![0; n];
    blake3::Hasher::new().update(kind.as_bytes()).update(&b).finalize_xof().fill(&mut v);
    Some(v)
}
fn dev_on(dir: &Path, r: &Arc<LocalRemote>, os: Os) -> Dev {
    let (tx, ev) = std::sync::mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    let hooks = Hooks {
        emit: Box::new(move |e| {
            let _ = tx.lock().unwrap().send(e);
        }),
        // Stand-ins that depend on the contents. Only files made for these tests have small copies.
        thumb: Box::new(|p| small(p, "small", 9_000)),
        preview: Box::new(|p| small(p, "large", 90_000)),
        protect: |b| Some(b.to_vec()),
        unprotect: |b| Some(b.to_vec()),
        os,
    };
    let e = Engine::start(&tokio::runtime::Handle::current(), dir, r.clone(), hooks).unwrap();
    Dev { e, ev }
}
impl Dev {
    fn ls(&self, v: View) -> Vec<Item> {
        self.e.inner.store.list(&v, SortBy::Name, false).unwrap()
    }
    fn root(&self) -> Vec<String> {
        self.ls(View::Folder(String::new())).into_iter().map(|i| i.name).collect()
    }
    fn id(&self, name: &str) -> String {
        self.ls(View::Search(name.into())).into_iter().find(|i| i.name == name).unwrap().id
    }
    async fn until(&self, what: &str, f: impl Fn(&Dev) -> bool) {
        let t = Instant::now();
        while !f(self) {
            assert!(t.elapsed() < Duration::from_secs(20), "timed out: {what}; {:?}", self.e.inner.store.transfers());
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    }
    async fn idle(&self) {
        self.until("queue empty", |d| {
            let t = d.e.inner.store.transfers().unwrap();
            assert_eq!(t.failed, 0, "{:?}", t.rows);
            t.active + t.queued == 0
        })
        .await;
    }
    async fn synced(&self) {
        self.e.send(Cmd::Sync);
        self.until("synced", |d| d.e.inner.store.outbox_len().unwrap() == 0).await;
    }
    async fn event(&self, f: impl Fn(&Event) -> bool) -> Event {
        let t = Instant::now();
        loop {
            while let Ok(e) = self.ev.try_recv() {
                if f(&e) {
                    return e;
                }
            }
            assert!(t.elapsed() < Duration::from_secs(20), "event not seen");
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    }
}

fn data(n: usize, seed: u8) -> Vec<u8> {
    let mut v = vec![0; n];
    blake3::Hasher::new().update(&[seed]).finalize_xof().fill(&mut v);
    v
}
fn put(d: &Path, name: &str, b: &[u8]) -> PathBuf {
    let p = d.join(name);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, b).unwrap();
    p
}
fn kit(max_parts: u32) -> (TempDir, Arc<LocalRemote>) {
    let t = TempDir::new().unwrap();
    let r = Arc::new(LocalRemote::open(t.path().join("chan"), max_parts).unwrap());
    (t, r)
}
fn msgs(r: &LocalRemote) -> Vec<RemoteMsgLite> {
    futures_block(r)
}
type RemoteMsgLite = (i32, String, Option<u64>);
fn futures_block(r: &LocalRemote) -> Vec<RemoteMsgLite> {
    tokio::task::block_in_place(|| {
        tokio::runtime::Handle::current()
            .block_on(async { r.history(0, 0).await.unwrap().into_iter().map(|m| (m.id, m.text, m.file.map(|f| f.1))).collect() })
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn upload_split_download_rebuild() {
    let (t, r) = kit(3); // 1.5 MB per volume
    let src = t.path().join("Café photos");
    let big = data(4 * MB + 123, 1);
    put(&src, "to.bin", &big);
    put(&src, "extra/résumé.txt", b"hello");
    let a = dev(&t.path().join("a"), &r);
    a.e.send(Cmd::Upload { paths: vec![src.clone()], parent: String::new() });
    a.until("file present", |d| d.ls(View::Search("resume".into())).len() == 1 && d.ls(View::Search("to.bin".into())).len() == 1).await;
    a.idle().await;
    a.synced().await;
    assert_eq!(a.root(), ["Café photos"]);
    assert_eq!(a.e.inner.store.file(&a.id("to.bin")).unwrap().unwrap().vols.len(), 3);

    a.e.send(Cmd::Do(vec![Op::Rename { id: a.id("to.bin"), name: "Überblick.bin".into() }]));
    a.until("renamed", |d| !d.ls(View::Search("uber".into())).is_empty()).await;
    a.synced().await;

    // Second device with an empty DB: rebuilt entirely from the channel.
    let b = dev(&t.path().join("b"), &r);
    b.until("rebuilt", |d| d.ls(View::Search("uberblick.bin".into())).len() == 1).await;
    let out = t.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    b.e.send(Cmd::Download { ids: vec![b.id("Café photos")], dir: out.clone() });
    b.until("downloaded", |_| out.join("Café photos/Überblick.bin").exists() && out.join("Café photos/extra/résumé.txt").exists()).await;
    b.idle().await;
    assert!(std::fs::read(out.join("Café photos/Überblick.bin")).unwrap() == big);
    assert_eq!(std::fs::read(out.join("Café photos/extra/résumé.txt")).unwrap(), b"hello");
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_restart_resume_sends_only_missing_parts() {
    let (t, r) = kit(4000);
    let body = data(20 * MB, 2);
    let p = put(t.path(), "f.bin", &body);
    r.delay_ms.store(40, Ordering::Relaxed);
    let da = t.path().join("a");
    let a = dev(&da, &r);
    a.e.send(Cmd::Upload { paths: vec![p], parent: String::new() });
    a.until("running", |_| r.parts_sent.load(Ordering::Relaxed) >= 10).await;
    a.e.send(Cmd::Pause(None));
    a.until("paused", |d| d.e.inner.store.transfers().unwrap().paused == 1).await;
    drop(a);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(r.parts_sent.load(Ordering::Relaxed) < 40);
    r.fail_next.store(3, Ordering::SeqCst); // must recover from a few network drops on its own
    let a = dev(&da, &r);
    a.e.send(Cmd::Resume(None));
    a.until("finished", |d| d.root() == ["f.bin"]).await;
    let sent = r.parts_sent.load(Ordering::Relaxed);
    assert!((40..=40 + 8).contains(&sent), "resent too many parts: {sent}");
    a.e.send(Cmd::Fetch { id: a.id("f.bin"), purpose: Purpose::Open });
    let Event::Ready { path: Ok(p), .. } = a.event(|e| matches!(e, Event::Ready { .. })).await else { panic!() };
    assert!(std::fs::read(p).unwrap() == body);
}

#[tokio::test(flavor = "multi_thread")]
async fn encryption_hides_everything_and_unlocks_elsewhere() {
    let (t, r) = kit(3);
    let a = dev(&t.path().join("a"), &r);
    a.e.send(Cmd::SetKey("password".into()));
    a.event(|e| matches!(e, Event::KeyReady)).await;
    let body = data(2 * MB, 3);
    let p = put(t.path(), "secret plan.bin", &body);
    a.e.send(Cmd::Upload { paths: vec![p], parent: String::new() });
    a.until("file present", |d| d.root() == ["secret plan.bin"]).await;
    a.e.send(Cmd::Do(vec![Op::Mkdir { id: new_id(), name: "private stuff".into(), parent: String::new(), ts: 1 }]));
    a.until("mkdir", |d| d.root().len() == 2).await;
    a.synced().await;
    for (id, text, file) in msgs(&r) {
        assert!(!text.contains("private") && !text.contains("secret") || text.contains("\"key\""), "{text}");
        if file.is_some() {
            let raw = r.read(id, 0).await.unwrap();
            assert!(!body.windows(32).step_by(4096).any(|w| raw.windows(32).any(|x| x == w)));
        }
    }

    let b = dev(&t.path().join("b"), &r);
    b.event(|e| matches!(e, Event::NeedKey(false))).await;
    assert!(b.root().is_empty());
    b.e.send(Cmd::SetKey("wrong".into()));
    b.event(|e| matches!(e, Event::NeedKey(true))).await;
    b.e.send(Cmd::SetKey("password".into()));
    b.until("unlocked", |d| d.root().len() == 2).await;
    b.e.send(Cmd::Fetch { id: b.id("secret plan.bin"), purpose: Purpose::Open });
    let Event::Ready { path: Ok(p), .. } = b.event(|e| matches!(e, Event::Ready { .. })).await else { panic!() };
    assert!(std::fs::read(p).unwrap() == body);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_devices_converge_even_on_folder_cycles() {
    let (t, r) = kit(4000);
    let (a, b) = (dev(&t.path().join("a"), &r), dev(&t.path().join("b"), &r));
    let mk = |id: &str| Op::Mkdir { id: id.into(), name: id.into(), parent: String::new(), ts: 1 };
    a.e.send(Cmd::Do(vec![mk("x"), mk("y")]));
    a.until("a", |d| d.root().len() == 2).await;
    a.synced().await;
    b.e.send(Cmd::Sync);
    b.until("b", |d| d.root().len() == 2).await;
    // Two devices move x into y and y into x at the same time.
    a.e.inner.store.commit(vec![Op::Move { ids: vec!["x".into()], parent: "y".into() }]).unwrap();
    b.e.inner.store.commit(vec![Op::Move { ids: vec!["y".into()], parent: "x".into() }]).unwrap();
    for _ in 0..2 {
        a.synced().await;
        b.synced().await;
    }
    a.e.send(Cmd::Sync);
    b.e.send(Cmd::Sync);
    a.until("converged", |a| a.root().len() == 1 && a.root() == b.root()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn trash_purge_dedupe_and_phone_files() {
    let (t, r) = kit(4000);
    let a = dev(&t.path().join("a"), &r);
    let p = put(t.path(), "a.txt", b"one");
    a.e.send(Cmd::Upload { paths: vec![p.clone()], parent: String::new() });
    a.until("uploaded", |d| d.root() == ["a.txt"]).await;
    a.idle().await;
    // Same content: no second copy. Different content: renamed.
    a.e.send(Cmd::Upload { paths: vec![p.clone()], parent: String::new() });
    tokio::time::sleep(Duration::from_millis(200)).await;
    a.idle().await;
    assert_eq!(a.root(), ["a.txt"]);
    std::fs::write(&p, b"two two").unwrap();
    a.e.send(Cmd::Upload { paths: vec![p], parent: String::new() });
    a.until("second copy", |d| d.root() == ["a (2).txt", "a.txt"]).await;

    r.inject("from phone.jpg", b"jpg");
    a.e.send(Cmd::Sync);
    a.until("phone file", |d| d.root().len() == 3).await;

    let id = a.id("a.txt");
    a.e.send(Cmd::Do(vec![Op::Trash { ids: vec![id.clone()], ts: 5 }]));
    a.until("trashed", |d| d.ls(View::Trash).len() == 1 && d.root().len() == 2).await;
    a.e.send(Cmd::Do(vec![Op::Trash { ids: vec![id.clone()], ts: 0 }]));
    a.until("restored", |d| d.root().len() == 3).await;
    a.e.send(Cmd::Do(vec![Op::Trash { ids: vec![id], ts: 5 }]));
    a.e.send(Cmd::EmptyTrash);
    a.until("purged", |d| d.ls(View::Trash).is_empty() || { d.e.send(Cmd::EmptyTrash); false }).await;
    a.until("messages deleted", |_| msgs(&r).iter().filter(|m| m.2.is_some()).count() == 2).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn snapshot_bounds_rebuild() {
    let (t, r) = kit(4000);
    let a = dev(&t.path().join("a"), &r);
    for i in 0..510 {
        a.e.inner.store.commit(vec![Op::Mkdir { id: format!("d{i}"), name: format!("d{i}"), parent: String::new(), ts: 1 }]).unwrap();
    }
    a.synced().await;
    a.until("snapshot", |_| msgs(&r).iter().any(|m| m.1.starts_with("nx1s "))).await;
    let snap = msgs(&r).into_iter().find(|m| m.1.starts_with("nx1s ")).unwrap().0;
    // Delete the whole journal before the snapshot: if the rebuild still works, the snapshot was used.
    r.delete(&(1..snap).collect::<Vec<_>>()).await.unwrap();
    let b = dev(&t.path().join("b"), &r);
    b.until("rebuilt", |d| d.root().len() == 510).await;
    assert_eq!(a.root()[..3], ["d0", "d1", "d2"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn backup_uploads_changes_once() {
    let (t, r) = kit(4000);
    let src = t.path().join("Documents");
    let p = put(&src, "sub/a.txt", b"v1");
    let old = std::time::SystemTime::now() - Duration::from_secs(100);
    std::fs::File::options().write(true).open(&p).unwrap().set_modified(old).unwrap();
    let a = dev(&t.path().join("a"), &r);
    a.e.send(Cmd::BackupAdd(src));
    a.until("backed up", |d| d.ls(View::Search("a.txt".into())).len() == 1).await;
    a.idle().await;
    let n = r.parts_sent.load(Ordering::Relaxed);
    a.e.send(Cmd::BackupNow);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(r.parts_sent.load(Ordering::Relaxed), n);
    std::fs::write(&p, b"v2 new").unwrap();
    std::fs::File::options().write(true).open(&p).unwrap().set_modified(old + Duration::from_secs(9)).unwrap();
    a.e.send(Cmd::BackupNow);
    a.until("old copy trashed", |d| d.ls(View::Trash).len() == 1 && d.ls(View::Search("a.txt".into())).len() == 1).await;
}

/// Watched folders on Android are not paths: files have addresses, and the system lists them.
#[tokio::test(flavor = "multi_thread")]
async fn backup_of_documents_uploads_changes_once() {
    static DISK: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    fn real(p: &Path) -> PathBuf {
        match p.to_str().unwrap().strip_prefix("content://cam/tree/dcim/document/") {
            Some(n) => DISK.get().unwrap().join(n),
            None => p.into(),
        }
    }
    fn stat(p: &Path) -> std::io::Result<(u64, i64)> {
        let m = std::fs::metadata(real(p))?;
        Ok((m.len(), m.modified()?.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64))
    }
    fn tree(p: &Path) -> Option<Vec<(DocIn, i64)>> {
        (p == Path::new("content://cam/tree/dcim")).then(|| {
            let doc = |n: &str, dirs: Vec<String>| {
                let path = format!("content://cam/tree/dcim/document/{n}");
                let (size, at) = stat(Path::new(&path)).unwrap();
                // This provider rounds times, so they never match those of the file.
                (DocIn { path, name: n.into(), dirs, size }, at - 1)
            };
            vec![doc("a.jpg", vec![]), doc("b.jpg", vec!["Trip".into()])]
        })
    }
    let (t, r) = kit(4000);
    let disk = DISK.get_or_init(|| t.path().join("disk"));
    let old = std::time::SystemTime::now() - Duration::from_secs(100);
    let write = |n: &str, b: &[u8], at| {
        std::fs::File::options().write(true).open(put(disk, n, b)).unwrap().set_modified(at).unwrap();
    };
    write("a.jpg", b"first", old);
    write("b.jpg", b"second", old);
    let os = Os { open: |p| std::fs::File::open(real(p)), stat, tree, ..Default::default() };
    let a = dev_on(&t.path().join("a"), &r, os);
    let root = PathBuf::from("content://cam/tree/dcim");
    a.e.send(Cmd::BackupAs { path: root, name: "Camera (Phone)".into() });
    a.until("backed up", |d| d.ls(View::Photos).len() == 2).await;
    a.idle().await;
    let trip = a.ls(View::Search("trip".into()));
    assert_eq!(a.ls(View::Folder(trip[0].id.clone()))[0].name, "b.jpg");
    let n = r.parts_sent.load(Ordering::Relaxed);
    a.e.send(Cmd::BackupNow);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(r.parts_sent.load(Ordering::Relaxed), n);
    write("a.jpg", b"edited", old + Duration::from_secs(9));
    a.e.send(Cmd::BackupNow);
    a.until("old copy trashed", |d| d.ls(View::Trash).len() == 1 && d.ls(View::Photos).len() == 2).await;
}

/// The viewer and the clipboard may want the same file at the same time.
#[tokio::test(flavor = "multi_thread")]
async fn one_download_answers_everyone() {
    let (t, r) = kit(4000);
    let a = dev(&t.path().join("a"), &r);
    a.e.send(Cmd::Upload { paths: vec![put(t.path(), "p.jpg", &data(3 * MB, 5))], parent: String::new() });
    a.until("uploaded", |d| d.root().len() == 1).await;
    a.idle().await;
    let id = a.id("p.jpg");
    r.delay_ms.store(150, Ordering::Relaxed);
    a.e.send(Cmd::Fetch { id: id.clone(), purpose: Purpose::Preview });
    tokio::time::sleep(Duration::from_millis(40)).await;
    a.e.send(Cmd::Fetch { id, purpose: Purpose::Copy });
    let (mut preview, mut copy) = (false, false);
    while !(preview && copy) {
        let Event::Ready { purpose, path, .. } = a.event(|e| matches!(e, Event::Ready { .. })).await else { panic!() };
        assert_eq!(path.unwrap().file_name().unwrap(), "p.jpg");
        preview |= purpose == Purpose::Preview;
        copy |= purpose == Purpose::Copy;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn newest_first_and_transfer_times() {
    let (t, r) = kit(4000);
    let a = dev(&t.path().join("a"), &r);
    for n in ["z.txt", "a.txt"] {
        a.e.send(Cmd::Upload { paths: vec![put(t.path(), n, n.as_bytes())], parent: String::new() });
        a.until("uploaded", |d| d.root().contains(&n.to_string())).await;
        a.idle().await;
        tokio::time::sleep(Duration::from_millis(1100)).await;
    }
    let v = a.e.inner.store.list(&View::Folder(String::new()), SortBy::Date, true).unwrap();
    assert_eq!(v.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["a.txt", "z.txt"]);
    let l = a.e.inner.store.transfers().unwrap();
    assert_eq!(l.rows[0].name, "a.txt");
    assert!(l.rows[0].at > l.rows[1].at && now() - l.rows[1].at < 30);
}

#[tokio::test(flavor = "multi_thread")]
async fn stream_serves_ranges_only_with_token() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (t, r) = kit(3);
    let body = data(3 * MB, 7);
    let p = put(t.path(), "movie.mp4", &body);
    let a = dev(&t.path().join("a"), &r);
    a.e.send(Cmd::Upload { paths: vec![p], parent: String::new() });
    a.until("uploaded", |d| d.root().len() == 1).await;
    a.e.send(Cmd::Stream(a.id("movie.mp4")));
    let Event::StreamUrl(u) = a.event(|e| matches!(e, Event::StreamUrl(_))).await else { panic!() };
    let rest = u.strip_prefix("http://").unwrap().to_string();
    let (host, path) = rest.split_once('/').unwrap();
    let get = async |path: &str, host: &str, at: &str| {
        let mut s = tokio::net::TcpStream::connect(at).await.unwrap();
        s.write_all(format!("GET /{path} HTTP/1.1\r\nHost: {host}\r\nRange: bytes=1000000-2000000\r\n\r\n").as_bytes()).await.unwrap();
        let mut v = vec![];
        s.read_to_end(&mut v).await.unwrap();
        v
    };
    let v = get(path, host, host).await;
    assert!(v.starts_with(b"HTTP/1.1 206"));
    assert!(v.ends_with(&body[1_000_000..=2_000_000]));
    assert!(get("wrong/x/video.mp4", host, host).await.starts_with(b"HTTP/1.1 404"));
    assert!(get(path, "evil.example", host).await.starts_with(b"HTTP/1.1 404"));
}

#[test]
fn names() {
    assert_eq!(fold("Café Überblick"), "cafe uberblick");
    assert_eq!(fold("\u{110}"), "d"); // D with stroke has no Unicode decomposition
    assert!(natural_cmp("photo 2", "photo 10").is_lt());
    for (a, b) in [("../../x", ".._.._x"), ("con.txt", "_con.txt"), ("a. ", "a"), ("..", "_"), ("ok.jpg", "ok.jpg")] {
        assert_eq!(safe_name(a), b);
    }
}

/// What Explorer does with a file dragged out of the app: sequential reads, seeks, folders with relative paths.
#[tokio::test(flavor = "multi_thread")]
async fn reader_streams_split_and_encrypted_files() {
    let (t, r) = kit(3);
    let body = data(5 * MB + 77, 9);
    let a = dev(&t.path().join("a"), &r);
    a.synced().await;
    a.e.send(Cmd::SetKey("a long password".into()));
    a.event(|e| matches!(e, Event::KeyReady)).await;
    let src = t.path().join("Trip");
    put(&src, "clip.bin", &body);
    put(&src, "day 1/note.txt", b"hello");
    a.e.send(Cmd::Upload { paths: vec![src], parent: String::new() });
    a.until("present", |d| d.ls(View::Search("clip".into())).len() == 1 && d.ls(View::Search("note".into())).len() == 1).await;
    a.idle().await;

    let tree = a.e.tree(&[a.id("Trip")]).unwrap();
    let mut names: Vec<&str> = tree.iter().map(|x| x.0.as_str()).collect();
    assert_eq!(names[0], "Trip", "a folder comes before its contents");
    names.sort();
    assert_eq!(names, ["Trip", "Trip\\clip.bin", "Trip\\day 1", "Trip\\day 1\\note.txt"]);

    let mut rd = a.e.reader(&a.id("clip.bin")).unwrap();
    tokio::task::spawn_blocking(move || {
        assert_eq!(rd.size(), body.len() as u64);
        let mut out = vec![];
        let mut buf = vec![0; 70_001];
        loop {
            let n = rd.read(out.len() as u64, &mut buf).unwrap();
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n]);
        }
        assert!(out == body);
        // Jump back, then across a volume boundary.
        for pos in [10usize, 3 * MB / 2 - 5, 5 * MB + 70] {
            let n = rd.read(pos as u64, &mut buf[..100]).unwrap();
            assert_eq!(&buf[..n], &body[pos..(pos + 100).min(body.len())]);
        }
    })
    .await
    .unwrap();
}

fn many(dir: &Path, n: usize) -> Vec<PathBuf> {
    (0..n).map(|i| put(dir, &format!("f{i:02}.txt"), format!("file {i}").as_bytes())).collect()
}
fn files_on(r: &LocalRemote) -> usize {
    msgs(r).iter().filter(|m| m.2.is_some()).count()
}

#[tokio::test(flavor = "multi_thread")]
async fn uploads_continue_while_posting_must_wait() {
    let (t, r) = kit(4000);
    let a = dev(&t.path().join("a"), &r);
    a.synced().await;
    r.flood_secs.store(3, Ordering::Relaxed);
    r.flood_sends.store(1, Ordering::SeqCst);
    let mut paths = many(t.path(), 25);
    paths.push(put(t.path(), "movie.bin", &data(12 * MB, 5)));
    a.e.send(Cmd::Upload { paths, parent: String::new() });
    // 25 small files and 24 parts of the large one all arrive before anything can be posted.
    a.until("everything uploaded", |_| r.parts_sent.load(Ordering::Relaxed) == 25 + 24).await;
    assert_eq!(files_on(&r), 0, "posted during the flood wait");
    a.until("posted", |d| d.root().len() == 26).await;
    a.idle().await;
    assert_eq!(files_on(&r), 26);
    assert_eq!(r.parts_sent.load(Ordering::Relaxed), 25 + 24, "nothing is uploaded twice");
    assert_eq!(*r.groups.lock(), [10, 10, 6]);
    // Every file keeps its own name and content.
    a.e.send(Cmd::Fetch { id: a.id("f17.txt"), purpose: Purpose::Open });
    let Event::Ready { path: Ok(p), .. } = a.event(|e| matches!(e, Event::Ready { .. })).await else { panic!() };
    assert_eq!(std::fs::read(p).unwrap(), b"file 17");
}

#[tokio::test(flavor = "multi_thread")]
async fn rejected_group_falls_back_to_single_posts() {
    let (t, r) = kit(4000);
    let a = dev(&t.path().join("a"), &r);
    a.synced().await;
    r.reject_groups.store(true, Ordering::Relaxed);
    r.delay_ms.store(5, Ordering::Relaxed);
    a.e.send(Cmd::Upload { paths: many(t.path(), 15), parent: String::new() });
    a.until("posted", |d| d.root().len() == 15).await;
    a.idle().await;
    assert_eq!(files_on(&r), 15);
    assert!(r.groups.lock().iter().all(|n| *n == 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_and_cancel_while_waiting_to_post() {
    let (t, r) = kit(4000);
    let a = dev(&t.path().join("a"), &r);
    a.synced().await;
    r.flood_secs.store(2, Ordering::Relaxed);
    r.flood_sends.store(1, Ordering::SeqCst);
    a.e.send(Cmd::Upload { paths: many(t.path(), 12), parent: String::new() });
    a.until("uploaded", |_| r.parts_sent.load(Ordering::Relaxed) == 12).await;
    a.until("flood seen", |_| r.flood_sends.load(Ordering::SeqCst) == 0).await;
    a.e.send(Cmd::Pause(None));
    a.until("paused", |d| d.e.inner.store.transfers().unwrap().paused == 12).await;
    let id = a.e.inner.store.transfers().unwrap().rows.iter().find(|x| x.name == "f03.txt").unwrap().id;
    a.e.send(Cmd::Cancel(id));
    tokio::time::sleep(Duration::from_millis(3500)).await;
    assert_eq!(files_on(&r), 0, "paused files must not be posted");
    a.e.send(Cmd::Resume(None));
    a.until("posted", |d| d.root().len() == 11).await;
    a.idle().await;
    assert_eq!(files_on(&r), 11);
    assert!(!a.root().contains(&"f03.txt".to_string()));
}

#[tokio::test(flavor = "multi_thread")]
async fn same_name_from_two_folders_gets_a_free_name() {
    let (t, r) = kit(4000);
    let a = dev(&t.path().join("a"), &r);
    r.delay_ms.store(20, Ordering::Relaxed);
    let paths = (0..4).map(|i| put(t.path(), &format!("d{i}/a.txt"), format!("content {i}").as_bytes())).collect();
    a.e.send(Cmd::Upload { paths, parent: String::new() });
    a.until("posted", |d| d.root().len() == 4).await;
    a.idle().await;
    assert_eq!(a.root(), ["a (2).txt", "a (3).txt", "a (4).txt", "a.txt"]);
}

fn picture(dir: &Path, name: &str, n: usize, seed: u8) -> PathBuf {
    let mut b = data(n, seed);
    b[..3].copy_from_slice(b"PIC");
    put(dir, name, &b)
}

#[tokio::test(flavor = "multi_thread")]
async fn small_copies_travel_in_encrypted_packs() {
    let (t, r) = kit(4000);
    let a = dev(&t.path().join("a"), &r);
    a.synced().await;
    a.e.send(Cmd::SetKey("a long password".into()));
    a.event(|e| matches!(e, Event::KeyReady)).await;
    let src = t.path().join("Wedding");
    for i in 0..40 {
        picture(&src, &format!("p{i:02}.jpg"), 600 << 10, i);
    }
    put(&src, "note.txt", b"no copies of this");
    a.e.send(Cmd::Upload { paths: vec![src.clone()], parent: String::new() });
    a.until("uploaded", |d| d.ls(View::Photos).len() == 40).await;
    a.idle().await;
    let store = |d: &Dev, n: &str| d.e.inner.store.preview(&d.id(n)).unwrap();
    a.until("packed", |d| (0..40).all(|i| store(d, &format!("p{i:02}.jpg")).is_some())).await;
    a.synced().await;
    assert_eq!(a.root(), ["Wedding"], "packs are not files");
    let packs: Vec<_> = msgs(&r).into_iter().filter(|m| m.1.contains("\"pack\"")).collect();
    assert!((2..=6).contains(&packs.len()), "{} packs", packs.len());
    let one = small(&src.join("p07.jpg"), "small", 9_000).unwrap();
    for p in &packs {
        let raw = r.read(p.0, 0).await.unwrap();
        assert!(!raw.windows(32).any(|w| w == &one[..32]), "a small copy is readable on the channel");
    }

    // Another device gets every thumbnail from a few small reads and no originals.
    let b = dev(&t.path().join("b"), &r);
    b.event(|e| matches!(e, Event::NeedKey(false))).await;
    b.e.send(Cmd::SetKey("a long password".into()));
    b.until("unlocked", |d| d.ls(View::Photos).len() == 40).await;
    b.synced().await;
    r.reads.store(0, Ordering::SeqCst);
    r.ranges.store(0, Ordering::SeqCst);
    for i in 0..40 {
        b.e.send(Cmd::Thumb(b.id(&format!("p{i:02}.jpg"))));
    }
    for _ in 0..40 {
        let Event::Thumb { path: Some(p), .. } = b.event(|e| matches!(e, Event::Thumb { .. })).await else { panic!("no thumbnail") };
        assert_eq!(std::fs::read(p).unwrap().len(), 9_000);
    }
    let id = b.id("p07.jpg");
    assert_eq!(std::fs::read(t.path().join(format!("b/thumbs/{id}.jpg"))).unwrap(), one);
    assert_eq!(r.reads.load(Ordering::SeqCst), 0);
    assert!(r.ranges.load(Ordering::SeqCst) <= 2 * packs.len() as u32, "{:?}", r.ranges);

    // The viewer: a smaller copy is enough at first, the original comes on request.
    b.e.send(Cmd::View { id: id.clone(), full: false });
    let Event::Medium { path, .. } = b.event(|e| matches!(e, Event::Medium { .. } | Event::Ready { .. })).await else { panic!() };
    assert_eq!(std::fs::read(path).unwrap(), small(&src.join("p07.jpg"), "large", 90_000).unwrap());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(r.reads.load(Ordering::SeqCst), 0, "the original was not asked for");
    b.e.send(Cmd::View { id, full: true });
    let Event::Ready { path, .. } = b.event(|e| matches!(e, Event::Ready { .. })).await else { panic!() };
    assert!(std::fs::read(path.unwrap()).unwrap() == std::fs::read(src.join("p07.jpg")).unwrap());

    // Rebuilding keeps the copies, and packs disappear together with their files.
    b.e.send(Cmd::Rebuild);
    b.until("rebuilt", |d| d.ls(View::Photos).len() == 40 && d.ls(View::Search("p31.jpg".into())).first().is_some_and(|i| d.e.inner.store.preview(&i.id).unwrap().is_some())).await;
    b.synced().await;
    a.e.send(Cmd::Do(vec![Op::Purge { ids: vec![a.id("Wedding")] }]));
    a.until("packs deleted", |_| !msgs(&r).iter().any(|m| m.1.contains("\"pack\""))).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picture_the_user_left_continues_later() {
    let (t, r) = kit(4000);
    let a = dev(&t.path().join("a"), &r);
    let p = put(t.path(), "big.jpg", &data(16 * MB, 3));
    a.e.send(Cmd::Upload { paths: vec![p.clone()], parent: String::new() });
    a.until("uploaded", |d| d.root().len() == 1).await;
    a.idle().await;
    a.synced().await;
    // Still here unchanged: shown from the disk.
    let id = a.id("big.jpg");
    a.e.send(Cmd::View { id: id.clone(), full: true });
    let Event::Ready { path, .. } = a.event(|e| matches!(e, Event::Ready { .. })).await else { panic!() };
    assert_eq!(path.unwrap(), p);
    assert_eq!(r.reads.load(Ordering::SeqCst), 0);
    // Another program gets a copy, never the user's own file.
    a.e.send(Cmd::Fetch { id: id.clone(), purpose: Purpose::Open });
    let Event::Ready { path, .. } = a.event(|e| matches!(e, Event::Ready { .. })).await else { panic!() };
    assert_ne!(path.unwrap(), p);

    let b = dev(&t.path().join("b"), &r);
    b.until("b has it", |d| d.root().len() == 1).await;
    r.reads.store(0, Ordering::SeqCst);
    r.delay_ms.store(120, Ordering::Relaxed);
    b.e.send(Cmd::View { id: id.clone(), full: true });
    b.until("some parts", |_| r.reads.load(Ordering::SeqCst) >= 12).await;
    b.e.send(Cmd::Unview(id.clone()));
    tokio::time::sleep(Duration::from_millis(400)).await;
    let n = r.reads.load(Ordering::SeqCst);
    assert!(n < 30, "the download went on: {n}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(r.reads.load(Ordering::SeqCst), n);
    b.e.send(Cmd::View { id, full: true });
    let Event::Ready { path, .. } = b.event(|e| matches!(e, Event::Ready { .. })).await else { panic!() };
    assert!(std::fs::read(path.unwrap()).unwrap() == data(16 * MB, 3));
    let all = r.reads.load(Ordering::SeqCst);
    assert!(all <= 32 + 9, "parts were loaded twice: {all}");
}

#[tokio::test(flavor = "multi_thread")]
async fn check_finds_what_is_missing_and_completes_it() {
    let (t, r) = kit(4000);
    let a = dev(&t.path().join("a"), &r);
    let src = t.path().join("Album");
    for i in 0..6 {
        put(&src, &format!("day {}/f{i}.bin", i % 2), &data(100_000 + i, i as u8));
    }
    a.e.send(Cmd::Upload { paths: vec![src.clone()], parent: String::new() });
    a.until("uploaded", |d| d.ls(View::Recent).len() == 6).await;
    a.idle().await;
    a.synced().await;
    let folder = a.id("Album");
    let check = async || {
        a.e.send(Cmd::Check { folder: folder.clone(), path: src.clone() });
        let Event::Check(c) = a.event(|e| matches!(e, Event::Check(c) if c.finished)).await else { panic!() };
        c
    };
    let c = check().await;
    assert!(c.all_there(), "{c:?}");
    assert_eq!((c.ok, c.done), (6, c.total));

    put(&src, "day 0/new.bin", b"new");
    put(&src, "day 1/empty.txt", b"");
    put(&src, "day 0/f0.bin", b"edited");
    let gone = a.e.inner.store.file(&a.id("f1.bin")).unwrap().unwrap().vols[0].msg;
    r.delete(&[gone]).await.unwrap();
    let c = check().await;
    assert!(!c.all_there());
    assert_eq!((c.ok, c.empty), (4, 1), "{c:?}");
    assert_eq!((&c.missing[..], &c.differ[..], &c.gone[..]), (&["day 0/new.bin".into()][..], &["day 0/f0.bin".into()][..], &["day 1/f1.bin".into()][..]));

    a.e.send(Cmd::Complete(Box::new(c)));
    a.until("completed", |d| d.ls(View::Recent).len() == 8).await;
    a.idle().await;
    a.synced().await;
    let c = check().await;
    assert!(c.all_there(), "{c:?}");
    assert_eq!(c.ok, 7);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_wait_survives_a_restart() {
    let (t, r) = kit(4000);
    let da = t.path().join("a");
    let a = dev(&da, &r);
    a.synced().await;
    r.flood_secs.store(1200, Ordering::Relaxed);
    r.flood_sends.store(1, Ordering::SeqCst);
    a.e.send(Cmd::Upload { paths: many(t.path(), 1), parent: String::new() });
    let long = |e: &Event| matches!(e, Event::Transfers(l) if l.flood_secs > 1100);
    a.event(long).await;
    drop(a);
    let a = dev(&da, &r);
    a.event(long).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(files_on(&r), 0, "asked again before the time was up");
}

#[test]
fn older_versions_skip_new_operations() {
    let j: Journal = serde_json::from_str(r#"{"j":"x","ops":[{"o":"future","msg":1,"items":[["a",1,2,3,4]]},{"o":"st","ids":["a"],"on":true}]}"#).unwrap();
    assert_eq!(j.ops[0], Op::Unknown);
    let p = Op::Previews { msg: 7, enc: true, items: vec![Prev("abc".into(), 1, 2, 3, 4)] };
    let s = serde_json::to_string(&p).unwrap();
    assert_eq!(s, r#"{"o":"pv","msg":7,"enc":true,"items":[["abc",1,2,3,4]]}"#);
    assert_eq!(serde_json::from_str::<Op>(&s).unwrap(), p);
}

/// Finder's own files stay on the Mac, and names look the same everywhere however the disk spells them.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread")]
async fn names_from_a_mac() {
    let tmp = TempDir::new().unwrap();
    let r = Arc::new(LocalRemote::open(tmp.path().join("chan"), 4000).unwrap());
    let a = dev(&tmp.path().join("a"), &r);
    let src = tmp.path().join("A\u{309}nh");
    put(&src, "tie\u{302}\u{301}ng.txt", b"one");
    put(&src, ".DS_Store", b"view settings");
    put(&src, "._x.txt", b"attributes");
    a.e.send(Cmd::Upload { paths: vec![src.clone()], parent: String::new() });
    a.until("uploaded", |d| d.ls(View::Search("tieng".into())).len() == 1).await;
    a.idle().await;
    assert_eq!(a.root(), ["\u{1EA2}nh"]);
    let id = a.id("\u{1EA2}nh");
    let names: Vec<_> = a.ls(View::Folder(id.clone())).into_iter().map(|i| i.name).collect();
    assert_eq!(names, ["ti\u{1EBF}ng.txt"]);
    a.e.send(Cmd::Check { folder: id, path: src });
    let Event::Check(c) = a.event(|e| matches!(e, Event::Check(c) if c.finished)).await else { panic!() };
    assert!(c.all_there(), "{c:?}");
}
