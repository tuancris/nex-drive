//! Real MTProto handshake with Telegram; no api_id or account needed. Run: cargo test -p nex-telegram -- --ignored
use nex_telegram::{Protect, Tg};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs network access"]
async fn handshake_and_reuse_key() {
    let f = std::env::temp_dir().join(format!("nexdrive-ping-{}.session", std::process::id()));
    let p = Protect { seal: |b| Some(b.to_vec()), open: |b| Some(b.to_vec()) };
    let (tg, _u) = Tg::open(&f, 1, "", p).unwrap();
    tg.ping().await.unwrap();
    drop(tg);
    let first = std::fs::read(&f).unwrap();
    assert!(String::from_utf8_lossy(&first).contains("auth_key"));
    let (tg, _u) = Tg::open(&f, 1, "", p).unwrap();
    tg.ping().await.unwrap();
    assert_eq!(std::fs::read(&f).unwrap(), first, "must reuse the existing key");
    std::fs::remove_file(f).unwrap();
}
