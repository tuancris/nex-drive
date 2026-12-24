//! HTTP server that only listens on 127.0.0.1, so a video player can read ranges without downloading the whole file.
use crate::engine::Inner;
use crate::model::*;
use anyhow::{Result, anyhow};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

pub(crate) async fn url(me: &Arc<Inner>, id: &str) -> Result<String> {
    let it = me.store.item(id)?.ok_or_else(|| anyhow!("id"))?;
    let (port, token) = me
        .stream
        .get_or_try_init(|| async {
            let l = TcpListener::bind("127.0.0.1:0").await?;
            let port = l.local_addr()?.port();
            let token = B64.encode(random::<24>());
            let (weak, tk) = (Arc::downgrade(me), token.clone());
            tokio::spawn(async move {
                while let Ok((s, _)) = l.accept().await {
                    let Some(me) = weak.upgrade() else { break };
                    let tk = tk.clone();
                    tokio::spawn(async move { serve(me, s, tk, port).await });
                }
            });
            anyhow::Ok((port, token))
        })
        .await?;
    let e = ext(&it.name);
    let e = if e.bytes().all(|b| b.is_ascii_alphanumeric()) { e } else { String::new() };
    Ok(format!("http://127.0.0.1:{port}/{token}/{id}/video.{e}"))
}

async fn serve(me: Arc<Inner>, s: TcpStream, token: String, port: u16) -> Result<()> {
    let (r, mut w) = s.into_split();
    let mut lines = BufReader::new(tokio::io::AsyncReadExt::take(r, 16 * 1024)).lines();
    let req = lines.next_line().await?.unwrap_or_default();
    let (mut range, mut host) = (None, String::new());
    while let Some(l) = lines.next_line().await? {
        if l.is_empty() {
            break;
        }
        if let Some((k, v)) = l.split_once(':') {
            match k.to_ascii_lowercase().as_str() {
                "range" => range = parse_range(v.trim()),
                "host" => host = v.trim().into(),
                _ => {}
            }
        }
    }
    let mut p = req.split(' ');
    let (method, path) = (p.next().unwrap_or(""), p.next().unwrap_or(""));
    let mut seg = path.split('/').skip(1);
    // The Host check blocks DNS rebinding; the token stops other websites from guessing the address.
    let ok = host == format!("127.0.0.1:{port}") && seg.next() == Some(&token) && matches!(method, "GET" | "HEAD");
    let info = seg.next().filter(|_| ok).and_then(|id| me.store.file(id).ok().flatten()).filter(|f| f.complete);
    let Some(f) = info else {
        w.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
        return Ok(());
    };
    let size = f.item.size;
    let (a, b) = match range {
        Some((Some(a), b)) => (a, b.unwrap_or(size - 1).min(size - 1)),
        Some((None, Some(n))) => (size.saturating_sub(n), size - 1),
        _ => (0, size - 1),
    };
    if a > b {
        w.write_all(format!("HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{size}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes())
            .await?;
        return Ok(());
    }
    let (code, cr) = if range.is_some() {
        ("206 Partial Content", format!("Content-Range: bytes {a}-{b}/{size}\r\n"))
    } else {
        ("200 OK", String::new())
    };
    // `mime` never returns HTML/SVG and `nosniff` forbids guessing, so channel content cannot run scripts.
    let head = format!(
        "HTTP/1.1 {code}\r\nContent-Type: {}\r\nContent-Length: {}\r\n{cr}Accept-Ranges: bytes\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        mime(&f.item.name),
        b - a + 1
    );
    w.write_all(head.as_bytes()).await?;
    if method == "HEAD" {
        return Ok(());
    }
    let c = plain_chunk(f.item.enc);
    let last = b / c;
    let f = Arc::new(f);
    let fetch = |i: u64| {
        let (me, f) = (me.clone(), f.clone());
        tokio::spawn(async move { me.read_chunk(&f, i, crate::engine::Kind::View).await })
    };
    // Read a few parts ahead for smooth playback.
    let mut q = std::collections::VecDeque::new();
    let mut next = a / c;
    let mut cur = next;
    while cur <= last {
        while next <= last && q.len() < 4 {
            q.push_back(fetch(next));
            next += 1;
        }
        let data = q.pop_front().unwrap().await??;
        let from = a.saturating_sub(cur * c) as usize;
        let to = ((b + 1 - cur * c).min(data.len() as u64)) as usize;
        w.write_all(data.get(from..to).ok_or_else(|| anyhow!("range"))?).await?;
        cur += 1;
    }
    Ok(())
}

fn parse_range(v: &str) -> Option<(Option<u64>, Option<u64>)> {
    let (a, b) = v.strip_prefix("bytes=")?.split_once('-')?;
    if b.contains(',') {
        return None;
    }
    let r = (a.parse().ok(), b.parse().ok());
    (r.0.is_some() || r.1.is_some()).then_some(r)
}
