//! Pictures through ImageIO, thumbnails of everything else through Quick Look, and key wrapping.
use crate::account::root;
use crate::gfx::{Pixels, canvas, image_of};
use nex_core::model::{Cat, ext};
use objc2::AnyThread;
use objc2_core_foundation::*;
use objc2_core_graphics::*;
use objc2_foundation::{NSError, NSString, NSURL};
use objc2_image_io::*;
use objc2_quick_look_thumbnailing::*;
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

/// JPEG with a long side of at most 320px, or `None` if macOS cannot preview this file type.
pub fn thumbnail(p: &Path) -> Option<Vec<u8>> {
    if let Some(px) = decode(p, 320) {
        return jpeg(&*image_of(&px)?, 0.85);
    }
    // A page of small print, or a few words on white, says less than the app's own icon.
    let name = p.file_name()?.to_string_lossy();
    if matches!(Cat::of(&name), Cat::Doc | Cat::Code) && ext(&name) != "pdf" {
        return None;
    }
    let i = quick_look(p)?;
    let k = (320.0 / CGImage::width(Some(&i)).max(CGImage::height(Some(&i))).max(1) as f64).min(1.0);
    let (w, h) = ((CGImage::width(Some(&i)) as f64 * k).max(1.0) as usize, (CGImage::height(Some(&i)) as f64 * k).max(1.0) as usize);
    jpeg(&*flat(&i, w, h)?, 0.85)
}
fn quick_look(p: &Path) -> Option<CFRetained<CGImage>> {
    struct Sent(CFRetained<CGImage>);
    // A finished picture is only read from here on.
    unsafe impl Send for Sent {}
    let (tx, rx) = std::sync::mpsc::channel();
    unsafe {
        let url = NSURL::fileURLWithPath(&NSString::from_str(p.to_str()?));
        let q = QLThumbnailGenerationRequest::initWithFileAtURL_size_scale_representationTypes(
            QLThumbnailGenerationRequest::alloc(),
            &url,
            CGSize { width: 320.0, height: 320.0 },
            1.0,
            // Without a real thumbnail the app draws an icon of its own.
            QLThumbnailGenerationRequestRepresentationTypes::Thumbnail,
        );
        let done = block2::RcBlock::new(move |r: *mut QLThumbnailRepresentation, _: *mut NSError| {
            let _ = tx.send(r.as_ref().map(|r| Sent(r.CGImage().into())));
        });
        QLThumbnailGenerator::sharedGenerator().generateBestRepresentationForRequest_completionHandler(&q, &done);
    }
    rx.recv_timeout(Duration::from_secs(30)).ok()?.map(|i| i.0)
}

/// JPEG of a picture that fills a screen: upright, long side of at most 1600px.
pub fn preview(p: &Path) -> Option<Vec<u8>> {
    jpeg(&*image_of(&decode(p, 1600)?)?, 0.8)
}

fn whole(w: usize, h: usize) -> CGRect {
    CGRect { origin: CGPoint { x: 0.0, y: 0.0 }, size: CGSize { width: w as f64, height: h as f64 } }
}
/// JPEG has no transparency, so what shows through becomes white.
fn flat(i: &CGImage, w: usize, h: usize) -> Option<CFRetained<CGImage>> {
    let c = canvas(w, h)?;
    CGContext::set_rgb_fill_color(Some(&c), 1.0, 1.0, 1.0, 1.0);
    CGContext::fill_rect(Some(&c), whole(w, h));
    CGContext::set_interpolation_quality(Some(&c), CGInterpolationQuality::High);
    CGContext::draw_image(Some(&c), whole(w, h), Some(i));
    CGBitmapContextCreateImage(Some(&c))
}
fn jpeg(i: &CGImage, quality: f64) -> Option<Vec<u8>> {
    let i = flat(i, CGImage::width(Some(i)), CGImage::height(Some(i)))?;
    let out = CFMutableData::new(None, 0)?;
    unsafe {
        let d = CGImageDestination::with_data(&out, &CFString::from_static_str("public.jpeg"), 1, None)?;
        let q = CFNumber::new_f64(quality);
        let o = CFDictionary::from_slices(&[kCGImageDestinationLossyCompressionQuality], &[&*q]);
        d.add_image(&i, Some(o.as_opaque()));
        d.finalize().then(|| out.to_vec())
    }
}

/// Decodes an image, applies EXIF rotation and scales the long side down to `max`.
pub fn decode(p: &Path, max: u32) -> Option<Pixels> {
    let url = CFURL::from_file_path(p)?;
    pixels(&*unsafe { CGImageSource::with_url(&url, None) }?, max)
}
pub fn decode_bytes(b: &[u8], max: u32) -> Option<Pixels> {
    pixels(&*unsafe { CGImageSource::with_data(&CFData::from_bytes(b), None) }?, max)
}
fn pixels(s: &CGImageSource, max: u32) -> Option<Pixels> {
    let i = unsafe {
        let yes = CFBoolean::new(true);
        let max = CFNumber::new_i32(max as i32);
        let o = CFDictionary::<CFString, CFType>::from_slices(
            &[
                kCGImageSourceCreateThumbnailFromImageAlways,
                kCGImageSourceCreateThumbnailWithTransform,
                kCGImageSourceShouldCacheImmediately,
                kCGImageSourceThumbnailMaxPixelSize,
            ],
            &[yes.as_ref(), yes.as_ref(), yes.as_ref(), max.as_ref()],
        );
        s.thumbnail_at_index(0, Some(o.as_opaque()))?
    };
    let (w, h) = (CGImage::width(Some(&i)), CGImage::height(Some(&i)));
    let c = canvas(w, h)?;
    CGContext::draw_image(Some(&c), whole(w, h), Some(&i));
    Some(taken(&c, w, h))
}
/// The contents of a [`canvas`].
pub fn taken(c: &CGContext, w: usize, h: usize) -> Pixels {
    CGContext::flush(Some(c));
    let data = unsafe { std::slice::from_raw_parts(CGBitmapContextGetData(Some(c)) as *const u8, w * h * 4) }.to_vec();
    Pixels { w: w as u32, h: h as u32, data }
}

// ---- keys on disk ----

/// Keys are sealed with one that only this user on this Mac can put together: a random file that nobody else may
/// read, and the hardware ID. The keychain would ask for permission again after every update, because the app is
/// not signed with a certificate from Apple.
fn local_key() -> Option<[u8; 32]> {
    let dir = if cfg!(test) { std::env::temp_dir().join("nexdrive-key-test") } else { root() };
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join("device.key");
    if !path.exists() {
        let mut k = [0u8; 32];
        getrandom::fill(&mut k).ok()?;
        // Written aside first: a second thread sees either no file or all of it, and never replaces one.
        let mut name = [0u8; 8];
        getrandom::fill(&mut name).ok()?;
        let tmp = dir.join(format!("device-{:x}.tmp", u64::from_le_bytes(name)));
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp).ok()?;
        let done = f.write_all(&k).and_then(|_| f.sync_all());
        if done.is_ok() {
            let _ = std::fs::hard_link(&tmp, &path);
        }
        let _ = std::fs::remove_file(&tmp);
    }
    let mut all = std::fs::read(&path).ok().filter(|k| k.len() == 32)?;
    let mut id = [0u8; 16];
    let wait = libc::timespec { tv_sec: 1, tv_nsec: 0 };
    unsafe { libc::gethostuuid(id.as_mut_ptr(), &wait) };
    all.extend(id);
    Some(crate::win::digest(&all))
}
pub fn protect(d: &[u8]) -> Option<Vec<u8>> {
    Some(nex_core::crypto::seal(&local_key()?, d))
}
pub fn unprotect(d: &[u8]) -> Option<Vec<u8>> {
    nex_core::crypto::open(&local_key()?, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_roundtrip() {
        let s = protect(b"khoa").unwrap();
        assert!(!s.windows(4).any(|w| w == b"khoa"));
        assert_eq!(unprotect(&s).unwrap(), b"khoa");
        assert!(unprotect(b"rac").is_none());
        let mut bad = s.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(unprotect(&bad).is_none());
    }

    #[test]
    fn makes_and_reads_thumbnails() {
        let dir = std::env::temp_dir().join(format!("nexdrive-thumb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("café.png");
        std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../assets/nexdrive.png"), &src).unwrap();
        let jpg = thumbnail(&src).expect("thumbnail");
        assert!(jpg.starts_with(&[0xFF, 0xD8]));
        let out = dir.join("t.jpg");
        std::fs::write(&out, jpg).unwrap();
        let p = decode(&out, 100).expect("decode");
        assert_eq!(p.w.max(p.h), 100);
        let big = preview(&src).expect("preview");
        assert!(big.starts_with(&[0xFF, 0xD8]));
        assert!(decode_bytes(&big, 4096).is_some());
        assert!(preview(&dir.join("missing.png")).is_none());
        std::fs::write(dir.join("x.unknown"), b"??").unwrap();
        assert!(thumbnail(&dir.join("x.unknown")).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pixels_are_premultiplied_bgra() {
        let px = Pixels { w: 2, h: 1, data: vec![0, 0, 255, 255, 255, 0, 0, 255] };
        let p = decode_bytes(&jpeg(&*image_of(&px).unwrap(), 1.0).unwrap(), 10).unwrap();
        assert_eq!((p.w, p.h, p.data.len()), (2, 1, 8));
        assert!(p.data[3] == 255 && p.data[7] == 255);
    }
}
