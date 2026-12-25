//! Sharing between simulated accounts, end to end.
use nex_core::local::LocalRemote;
use nex_core::*;
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};
use tempfile::TempDir;

struct Acc {
    e: Engine,
    log: Arc<Mutex<Vec<Event>>>,
}
fn hooks(emit: impl Fn(Event) + Send + Sync + 'static) -> Hooks {
    let small = |p: &Path, kind: &[u8]| Some([kind, &blake3::hash(&std::fs::read(p).ok().filter(|b| b.starts_with(b"\xff\xd8"))?).as_bytes()[..]].concat());
    Hooks {
        emit: Box::new(emit),
        thumb: Box::new(move |p| small(p, b"small")),
        preview: Box::new(move |p| small(p, b"large")),
        protect: |b| Some(b.to_vec()),
        unprotect: |b| Some(b.to_vec()),
        os: Os { pack_every: Duration::from_millis(50), ..Default::default() },
    }
}
fn acc(d: &TempDir, name: &str, r: Arc<LocalRemote>) -> Acc {
    let log = Arc::new(Mutex::new(vec![]));
    let l = log.clone();
    let e = Engine::start(&tokio::runtime::Handle::current(), &d.path().join(name), r, hooks(move |e| l.lock().push(e))).unwrap();
    Acc { e, log }
}
impl Acc {
    fn saw(&self, f: impl Fn(&Event) -> bool) -> bool {
        self.log.lock().iter().any(f)
    }
    fn root(&self) -> Vec<Item> {
        self.e.inner.store.children("").unwrap()
    }
    /// So many uploads are finished and in the channel.
    fn done(&self, n: u32) -> bool {
        let t = self.e.inner.store.transfers().unwrap();
        assert_eq!(t.failed, 0, "{:?}", t.rows);
        t.done == n && self.e.inner.store.stats().unwrap().files >= n as u64
    }
}
async fn until(what: &str, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(30), "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}
fn noise(n: usize, seed: u8) -> Vec<u8> {
    let mut v = vec![0; n];
    blake3::Hasher::new().update(&[seed]).finalize_xof().fill(&mut v);
    v
}
fn many(d: &Path, n: usize) -> Vec<PathBuf> {
    let one = |i| {
        let p = d.join(format!("f{i}.bin"));
        std::fs::write(&p, noise(500 + i, i as u8)).unwrap();
        p
    };
    (0..n).map(one).collect()
}

const JPG: &[u8] = b"\xff\xd8 not a real picture";

struct Guest {
    main: Acc,
    share: Engine,
    log: Arc<Mutex<Vec<Event>>>,
}

fn shares(a: &Acc) -> Vec<nex_core::Share> {
    a.e.inner.store.shares().unwrap()
}
async fn ready(a: &Acc) -> nex_core::Share {
    let ok = || {
        let failed = a.log.lock().iter().find_map(|e| match e {
            Event::Toast { ok: false, text } => Some(text.clone()),
            Event::Shares(v) => v.iter().map(|s| s.error.clone()).find(|e| !e.is_empty()),
            _ => None,
        });
        assert_eq!(failed, None);
        shares(a).first().is_some_and(|s| s.ready)
    };
    until("the share to be posted", ok).await;
    shares(a).remove(0)
}
/// Opens a link in `main` and enters the share.
async fn enter(main: Acc, link: &str, pass: Option<&str>) -> Guest {
    main.e.send(Cmd::ShareOpen { link: link.into(), pass: pass.map(Into::into) });
    until("the link to open", || !shares(&main).is_empty()).await;
    let log = Arc::new(Mutex::new(vec![]));
    let l = log.clone();
    let share = main.e.guest(&shares(&main)[0].id, hooks(move |e| l.lock().push(e))).unwrap();
    Guest { main, share, log }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_shares_encrypted_files_without_uploading_them() {
    let d = TempDir::new().unwrap();
    let r = Arc::new(LocalRemote::open(d.path().join("a-channel"), 3).unwrap());
    let a = acc(&d, "a", r.clone());
    a.e.send(Cmd::SetKey("vault password".into()));
    until("the key", || a.e.inner.store.key_info().unwrap().is_some()).await;
    let src = d.path().join("Trip");
    std::fs::create_dir_all(src.join("Day 1")).unwrap();
    let big = noise(2_300_000, 3); // two volumes
    std::fs::write(src.join("movie.bin"), &big).unwrap();
    std::fs::write(src.join("Day 1").join("note.txt"), b"hello").unwrap();
    a.e.send(Cmd::Upload { paths: vec![src], parent: String::new() });
    until("the uploads", || a.e.inner.store.stats().unwrap().files == 2 && a.done(2)).await;
    let folder = a.root()[0].id.clone();
    let parts = r.parts_sent.load(Relaxed);

    let opts = ShareOpts { pass: "bí mật".into(), ..Default::default() };
    a.e.send(Cmd::Share { ids: vec![folder], name: "Trip".into(), opts });
    let s = ready(&a).await;
    assert_eq!((s.files, s.skipped, s.locked), (2, 0, true));
    // Only the list itself was uploaded.
    assert_eq!(r.parts_sent.load(Relaxed) - parts, 1);
    // Neither names nor the vault key are in the channel or the link.
    let all: String = r.share(s.chan).history(0, 0).await.unwrap().iter().map(|m| format!("{} {:?}", m.text, m.file)).collect();
    assert!(!all.contains("Trip") && !all.contains("movie") && !all.contains("note.txt"));

    let r2 = Arc::new(r.friend(d.path().join("b-channel")).unwrap());
    let b = acc(&d, "b", r2.clone());
    b.e.send(Cmd::ShareOpen { link: s.link.clone(), pass: None });
    until("the question", || b.saw(|e| matches!(e, Event::SharePass { wrong: false, .. }))).await;
    b.e.send(Cmd::ShareOpen { link: s.link.clone(), pass: Some("sai".into()) });
    until("the refusal", || b.saw(|e| matches!(e, Event::SharePass { wrong: true, .. }))).await;
    assert!(shares(&b).is_empty());
    let g = enter(b, &s.link, Some("bí mật")).await;
    assert_eq!((shares(&g.main)[0].name.as_str(), shares(&g.main)[0].files), ("Trip", 2));
    let store = &g.share.inner.store;
    until("the list", || store.stats().unwrap().files == 2).await;
    let top = store.children("").unwrap();
    assert_eq!(top.len(), 2, "the shared folder itself is not in the way");

    // Everything arrives intact, folders included.
    let out = d.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    g.share.send(Cmd::Download { ids: top.iter().map(|i| i.id.clone()).collect(), dir: out.clone() });
    until("the downloads", || out.join("movie.bin").exists() && out.join("Day 1").join("note.txt").exists()).await;
    assert_eq!(std::fs::read(out.join("movie.bin")).unwrap(), big);

    // It is read-only.
    g.share.send(Cmd::Do(vec![Op::Trash { ids: vec![top[0].id.clone()], ts: 5 }]));
    until("the refusal", || g.log.lock().iter().any(|e| matches!(e, Event::Toast { ok: false, .. }))).await;
    assert_eq!(store.children("").unwrap().len(), 2);

    // Saving it copies nothing over the network, and the copy outlives the share.
    let parts = r2.parts_sent.load(Relaxed);
    g.main.e.save_from(&g.share, top.iter().map(|i| i.id.clone()).collect(), "Trip".into());
    let mine = &g.main.e.inner.store;
    until("the copies", || mine.stats().unwrap().files == 2 && g.main.saw(|e| matches!(e, Event::Toast { ok: true, text } if text.contains('2')))).await;
    assert_eq!(r2.parts_sent.load(Relaxed), parts);
    a.e.send(Cmd::ShareStop(s.id.clone()));
    until("the end of the share", || shares(&a).is_empty()).await;
    assert!(r.share(s.chan).history(0, 0).await.unwrap().is_empty());
    assert_eq!(a.e.inner.store.stats().unwrap().files, 2, "the owner keeps the files");
    let out = d.path().join("out2");
    std::fs::create_dir_all(&out).unwrap();
    g.main.e.send(Cmd::Download { ids: g.main.root().iter().map(|i| i.id.clone()).collect(), dir: out.clone() });
    until("the saved copy", || out.join("Trip").join("movie.bin").exists()).await;
    assert_eq!(std::fs::read(out.join("Trip").join("movie.bin")).unwrap(), big);

    // A second device of the same person knows the shares and the keys.
    let c = acc(&d, "c", r2);
    until("the other device", || shares(&c).len() == 1 && c.e.inner.store.stats().unwrap().files == 2).await;
    let id = c.e.inner.store.list(&View::Recent, SortBy::Name, false).unwrap().iter().find(|i| i.name == "movie.bin").unwrap().id.clone();
    assert!(c.e.inner.store.file_key(&id).unwrap().is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plain_vault_is_encrypted_for_a_link() {
    let d = TempDir::new().unwrap();
    let r = Arc::new(LocalRemote::open(d.path().join("a-channel"), 3).unwrap());
    let a = acc(&d, "a", r.clone());
    let body = noise(1_800_000, 9);
    let p = d.path().join("plain.bin");
    std::fs::write(&p, &body).unwrap();
    a.e.send(Cmd::Upload { paths: vec![p.clone()], parent: String::new() });
    until("the upload", || a.done(1)).await;
    std::fs::remove_file(p).unwrap(); // from the channel, not from the disk
    let id = a.root()[0].id.clone();
    a.e.send(Cmd::Share { ids: vec![id], name: "x".into(), opts: Default::default() });
    let s = ready(&a).await;
    let there = r.share(s.chan);
    for m in there.history(0, 0).await.unwrap().iter().filter(|m| m.file.is_some()) {
        let b = there.read(m.id, 0).await.unwrap();
        assert!(!b.windows(64).any(|w| w == &body[..64]), "readable in the channel");
    }
    let b = acc(&d, "b", Arc::new(r.friend(d.path().join("b-channel")).unwrap()));
    let g = enter(b, &s.link, None).await;
    until("the list", || g.share.inner.store.stats().unwrap().files == 1).await;
    let it = g.share.inner.store.children("").unwrap().remove(0);
    g.share.send(Cmd::Download { ids: vec![it.id], dir: d.path().into() });
    until("the download", || d.path().join("plain.bin").exists()).await;
    assert_eq!(std::fs::read(d.path().join("plain.bin")).unwrap(), body);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_album_has_pictures_for_telegram_apps() {
    let d = TempDir::new().unwrap();
    let r = Arc::new(LocalRemote::open(d.path().join("a-channel"), 4000).unwrap());
    let a = acc(&d, "a", r.clone());
    a.e.send(Cmd::SetKey("vault password".into()));
    until("the key", || a.e.inner.store.key_info().unwrap().is_some()).await;
    let src = d.path().join("Wedding");
    std::fs::create_dir_all(src.join("Evening")).unwrap();
    for i in 0..23 {
        std::fs::write(src.join(format!("p{i}.jpg")), [JPG, &noise(1000 + i, i as u8)].concat()).unwrap();
    }
    let doc = noise(700_000, 5);
    std::fs::write(src.join("Evening").join("plan.pdf"), &doc).unwrap();
    a.e.send(Cmd::Upload { paths: vec![src], parent: String::new() });
    until("the uploads", || a.done(24)).await;
    let folder = a.root()[0].id.clone();
    // An interruption on the way must not lose or repeat anything.
    let there_fails = r.clone();
    there_fails.fail_next.store(3, Relaxed);
    a.e.send(Cmd::Share { ids: vec![folder], name: "Our wedding".into(), opts: ShareOpts { album: true, ..Default::default() } });
    let s = ready(&a).await;
    assert_eq!((s.files, s.skipped), (24, 0));
    assert!(!s.link.contains('#') && s.key.is_empty());
    let there = r.share(s.chan);
    let all = there.history(0, 0).await.unwrap();
    assert_eq!(all.iter().filter(|m| m.file.is_some()).count(), 24);
    assert_eq!(all.iter().filter(|m| m.text.contains("Evening")).count(), 1);
    let looks = there.looks.lock().clone();
    assert_eq!(looks.iter().filter(|l| **l == nex_core::remote::Look::Photo).count(), 23);
    assert_eq!(*there.groups.lock(), [10, 10, 3, 1]);
    // The document is readable by anybody in the channel.
    let m = all.iter().find(|m| m.file.as_ref().is_some_and(|f| f.0 == "plan.pdf")).unwrap();
    let got = [there.read(m.id, 0).await.unwrap(), there.read(m.id, 512 << 10).await.unwrap()].concat();
    assert_eq!(got, doc);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_share_continues_after_a_restart_and_waits_for_approval() {
    let d = TempDir::new().unwrap();
    let r = Arc::new(LocalRemote::open(d.path().join("a-channel"), 3).unwrap());
    let a = acc(&d, "a", r.clone());
    a.e.send(Cmd::SetKey("vault password".into()));
    until("the key", || a.e.inner.store.key_info().unwrap().is_some()).await;
    a.e.send(Cmd::Upload { paths: many(d.path(), 25), parent: String::new() });
    until("the uploads", || a.done(25)).await;
    let ids = a.root().into_iter().map(|i| i.id).collect();
    r.delay_ms.store(120, Relaxed);
    a.e.send(Cmd::Share { ids, name: "Many".into(), opts: ShareOpts { ask: true, ..Default::default() } });
    until("the first group", || shares(&a).first().is_some_and(|s| a.e.inner.store.share_progress(&s.id).unwrap().0 >= 10)).await;
    assert!(!shares(&a)[0].ready);
    drop(a);
    r.delay_ms.store(0, Relaxed);
    let a = acc(&d, "a", r.clone());
    let s = ready(&a).await;
    assert_eq!((s.files, s.skipped, s.ask), (25, 0, true));
    let there = r.share(s.chan);
    let mut n: Vec<String> = there.history(0, 0).await.unwrap().into_iter().filter(|m| m.text.starts_with("nx1p ")).map(|m| m.text).collect();
    n.sort();
    n.dedup();
    assert_eq!(n.len(), 25);
    let b = acc(&d, "b", Arc::new(r.friend(d.path().join("b-channel")).unwrap()));
    b.e.send(Cmd::ShareOpen { link: s.link.clone(), pass: None });
    until("the request", || b.saw(|e| matches!(e, Event::Toast { ok: true, .. }))).await;
    assert!(shares(&b).is_empty());
    there.closed.store(false, Relaxed);
    let g = enter(b, &s.link, None).await;
    until("the list", || g.share.inner.store.stats().unwrap().files == 25).await;
    // Leaving forgets it without touching the owner's channel.
    let id = shares(&g.main)[0].id.clone();
    drop(g.share);
    g.main.e.send(Cmd::ShareStop(id));
    until("the list to be empty", || shares(&g.main).is_empty()).await;
    assert!(!there.history(0, 0).await.unwrap().is_empty());
}
