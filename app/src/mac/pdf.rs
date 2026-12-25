//! PDF pages, drawn by CoreGraphics.
use crate::gfx::{Pixels, canvas};
use crate::media::taken;
use objc2_core_foundation::*;
use objc2_core_graphics::*;
use std::path::Path;

pub type Pdf = CFRetained<CGPDFDocument>;

/// Width and height in points, turned the way the page is shown.
fn size(p: &CGPDFPage) -> (f64, f64) {
    let b = CGPDFPage::box_rect(Some(p), CGPDFBox::CropBox).size;
    if CGPDFPage::rotation_angle(Some(p)).rem_euclid(180) == 90 { (b.height, b.width) } else { (b.width, b.height) }
}

/// The document and its page sizes. `Err(true)`: it needs a password.
pub fn open(p: &Path) -> Result<(Pdf, Vec<(f32, f32)>), bool> {
    let d = CFURL::from_file_path(p).and_then(|u| CGPDFDocument::with_url(Some(&u))).ok_or(false)?;
    if !CGPDFDocument::is_unlocked(Some(&d)) && !unsafe { CGPDFDocument::unlock_with_password(Some(&d), std::ptr::NonNull::from(c"").cast()) } {
        return Err(true);
    }
    let n = CGPDFDocument::number_of_pages(Some(&d));
    let v: Vec<_> = (1..=n)
        .map(|i| {
            let s = CGPDFDocument::page(Some(&d), i).map(|p| size(&p)).filter(|s| s.0 > 0.0 && s.1 > 0.0);
            s.map_or((816.0, 1056.0), |(w, h)| ((w * 96.0 / 72.0) as f32, (h * 96.0 / 72.0) as f32))
        })
        .collect();
    if v.is_empty() { Err(false) } else { Ok((d, v)) }
}

/// Page `n`, `w` pixels wide.
pub fn render(d: &Pdf, n: usize, w: u32) -> Option<Pixels> {
    let p = CGPDFDocument::page(Some(d), n + 1)?;
    let (pw, ph) = size(&p);
    let mut k = w as f64 / pw;
    // Very long pages.
    k = k.min(16384.0 / ph);
    let (w, h) = ((pw * k).round().max(1.0), (ph * k).round().max(1.0));
    let c = canvas(w as usize, h as usize)?;
    let g = Some(&*c);
    CGContext::set_rgb_fill_color(g, 1.0, 1.0, 1.0, 1.0);
    let page = |w, h| CGRect { origin: CGPoint { x: 0.0, y: 0.0 }, size: CGSize { width: w, height: h } };
    CGContext::fill_rect(g, page(w, h));
    CGContext::scale_ctm(g, w / pw, h / ph);
    CGContext::concat_ctm(g, CGPDFPage::drawing_transform(Some(&p), CGPDFBox::CropBox, page(pw, ph), 0, true));
    CGContext::draw_pdf_page(g, Some(&p));
    Some(taken(&c, w as usize, h as usize))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One page of 200 x 100 points with a black left half, shown turned by 90 degrees.
    fn sample(turn: u32) -> Vec<u8> {
        let ink = "0 0 100 100 re f";
        let parts = [
            "<</Type/Catalog/Pages 2 0 R>>".to_string(),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_string(),
            format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/Rotate {turn}/Contents 4 0 R>>"),
            format!("<</Length {}>>stream\n{ink}\nendstream", ink.len()),
        ];
        let mut out = "%PDF-1.4\n".to_string();
        let mut at = vec![];
        for (i, p) in parts.iter().enumerate() {
            at.push(out.len());
            out += &format!("{} 0 obj\n{p}\nendobj\n", i + 1);
        }
        let x = out.len();
        out += "xref\n0 5\n0000000000 65535 f \n";
        at.iter().for_each(|a| out += &format!("{a:010} 00000 n \n"));
        out += &format!("trailer<</Size 5/Root 1 0 R>>\nstartxref\n{x}\n%%EOF");
        out.into_bytes()
    }

    #[test]
    fn draws_pages_upright() {
        let f = std::env::temp_dir().join(format!("nexdrive-pdf-{}.pdf", std::process::id()));
        std::fs::write(&f, sample(0)).unwrap();
        let (d, v) = open(&f).unwrap();
        assert_eq!((v[0].0.round(), v[0].1.round()), (267.0, 133.0));
        let p = render(&d, 0, 400).unwrap();
        assert_eq!((p.w, p.h), (400, 200));
        let at = |p: &Pixels, x: u32, y: u32| p.data[((y * p.w + x) * 4) as usize];
        assert_eq!((at(&p, 50, 100), at(&p, 350, 100)), (0, 255));
        // Turned clockwise, the left half is at the top.
        std::fs::write(&f, sample(90)).unwrap();
        let (d, _) = open(&f).unwrap();
        let p = render(&d, 0, 100).unwrap();
        assert_eq!((p.w, p.h), (100, 200));
        assert_eq!((at(&p, 50, 20), at(&p, 50, 180)), (0, 255));
        std::fs::write(&f, b"not a pdf").unwrap();
        assert!(matches!(open(&f), Err(false)));
        std::fs::remove_file(f).unwrap();
    }
}
