//! Finds the picture size and length of an MP4 or MOV, so that Telegram apps show a shared video as one.
use crate::engine::{Inner, Kind};
use crate::model::*;
use crate::store::FileInfo;
use anyhow::Result;

/// Large enough for hours of video.
const MOOV_MAX: u64 = 12 << 20;

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}
fn be64(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// Header of the box at the start of `b`: (type, header length, whole length; 0 means up to the end).
fn head(b: &[u8]) -> Option<([u8; 4], u64, u64)> {
    let kind = b.get(4..8)?.try_into().ok()?;
    Some(match be32(b, 0)? {
        1 => (kind, 16, be64(b, 8)?),
        n => (kind, 8, n as u64),
    })
}

/// The contents of every box of one kind directly inside `b`.
fn boxes<'a>(mut b: &'a [u8], kind: &[u8; 4]) -> Vec<&'a [u8]> {
    let mut out = vec![];
    while let Some((k, h, n)) = head(b) {
        let n = if n == 0 { b.len() } else { (n as usize).min(b.len()) };
        if n < h as usize {
            break;
        }
        if &k == kind {
            out.push(&b[h as usize..n]);
        }
        b = &b[n..];
    }
    out
}

/// (width, height, seconds) from the contents of the `moov` box.
fn parse(moov: &[u8]) -> Option<(i32, i32, f64)> {
    let v = *boxes(moov, b"mvhd").first()?;
    let (scale, len) = if *v.first()? == 1 { (be32(v, 20)?, be64(v, 24)?) } else { (be32(v, 12)?, be32(v, 16)? as u64) };
    for t in boxes(moov, b"trak") {
        let Some(k) = boxes(t, b"tkhd").first().copied() else { continue };
        let m = if *k.first()? == 1 { 52 } else { 40 };
        let (w, h) = ((be32(k, m + 36)? >> 16) as i32, (be32(k, m + 40)? >> 16) as i32);
        if w > 0 && h > 0 {
            // Phones store portrait videos lying down, with a matrix that turns them.
            let turned = be32(k, m)? == 0 && be32(k, m + 4)? != 0;
            let (w, h) = if turned { (h, w) } else { (w, h) };
            return Some((w, h, len as f64 / scale.max(1) as f64));
        }
    }
    None
}

impl Inner {
    /// Any range of the decrypted file.
    async fn bytes(&self, f: &FileInfo, from: u64, len: u64, last: &mut Option<(u64, Vec<u8>)>) -> Result<Vec<u8>> {
        let chunk = plain_chunk(f.item.enc);
        let (mut at, end) = (from, (from + len).min(f.item.size));
        let mut out = vec![];
        while at < end {
            let i = at / chunk;
            if last.as_ref().is_none_or(|l| l.0 != i) {
                *last = Some((i, self.read_chunk(f, i, Kind::Down).await?));
            }
            let b = &last.as_ref().unwrap().1;
            let a = (at - i * chunk) as usize;
            let e = b.len().min((end - i * chunk) as usize);
            if e <= a {
                break;
            }
            out.extend_from_slice(&b[a..e]);
            at += (e - a) as u64;
        }
        Ok(out)
    }

    pub(crate) async fn probe_video(&self, f: &FileInfo) -> Result<Option<(i32, i32, f64)>> {
        let (mut at, mut last) = (0, None);
        for _ in 0..64 {
            if at >= f.item.size {
                break;
            }
            let b = self.bytes(f, at, 16, &mut last).await?;
            let Some((kind, h, n)) = head(&b) else { break };
            let n = if n == 0 { f.item.size - at } else { n };
            if n < h {
                break;
            }
            if &kind == b"moov" {
                if n > MOOV_MAX {
                    break;
                }
                return Ok(parse(&self.bytes(f, at + h, n - h, &mut last).await?));
            }
            at = at.saturating_add(n);
        }
        Ok(None)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat()
    }
    /// A file with only the boxes that matter.
    pub(crate) fn sample(w: u32, h: u32, secs: u32, turned: bool) -> Vec<u8> {
        let mut mvhd = vec![0u8; 100];
        mvhd[12..16].copy_from_slice(&1000u32.to_be_bytes());
        mvhd[16..20].copy_from_slice(&(secs * 1000).to_be_bytes());
        let mut tkhd = vec![0u8; 84];
        let one = 0x10000u32.to_be_bytes();
        let at = if turned { 44 } else { 40 };
        tkhd[at..at + 4].copy_from_slice(&one);
        tkhd[76..80].copy_from_slice(&(w << 16).to_be_bytes());
        tkhd[80..84].copy_from_slice(&(h << 16).to_be_bytes());
        let sound = bx(b"trak", &bx(b"tkhd", &[0; 84]));
        let moov = bx(b"moov", &[bx(b"mvhd", &mvhd), sound, bx(b"trak", &bx(b"tkhd", &tkhd))].concat());
        [bx(b"ftyp", b"isom"), bx(b"mdat", &vec![7; 700_000]), moov].concat()
    }

    #[test]
    fn size_and_length() {
        for (turned, want) in [(false, (1920, 1080, 12.0)), (true, (1080, 1920, 12.0))] {
            let f = sample(1920, 1080, 12, turned);
            assert_eq!(parse(boxes(&f, b"moov")[0]), Some(want));
        }
        assert_eq!(parse(b"garbage that is no box at all"), None);
        assert!(boxes(&[0, 0, 0, 3, 1, 1, 1, 1], b"moov").is_empty());
    }
}
