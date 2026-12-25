//! PDF pages, drawn by Windows.
use crate::gfx::Pixels;
use crate::media;
use std::path::Path;
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Storage::Streams::{IRandomAccessStream, InMemoryRandomAccessStream};
use windows::Win32::System::Com::{IStream, STREAM_SEEK_SET};
use windows::Win32::System::WinRT::{CreateRandomAccessStreamOnFile, CreateStreamOverRandomAccessStream};
use windows::core::{HSTRING, Interface, Result};

pub type Pdf = PdfDocument;

/// The document and its page sizes. `Err(true)`: it needs a password.
pub fn open(p: &Path) -> std::result::Result<(Pdf, Vec<(f32, f32)>), bool> {
    media::com();
    // ERROR_WRONG_PASSWORD
    open_pdf(p).map_err(|e| e.code().0 as u32 == 0x8007_052B)
}
fn open_pdf(p: &Path) -> Result<(PdfDocument, Vec<(f32, f32)>)> {
    let s: IRandomAccessStream = unsafe { CreateRandomAccessStreamOnFile(&HSTRING::from(p), 0)? };
    let d = PdfDocument::LoadFromStreamAsync(&s)?.join()?;
    let mut v = vec![];
    for i in 0..d.PageCount()? {
        let z = d.GetPage(i).and_then(|p| p.Size());
        v.push(z.map_or((816.0, 1056.0), |z| (z.Width.max(1.0), z.Height.max(1.0))));
    }
    Ok((d, v))
}

/// Page `n`, `w` pixels wide.
pub fn render(d: &Pdf, n: usize, w: u32) -> Option<Pixels> {
    draw(d, n as u32, w).ok()
}
fn draw(d: &PdfDocument, n: u32, w: u32) -> Result<Pixels> {
    let p = d.GetPage(n)?;
    let o = PdfPageRenderOptions::new()?;
    o.SetDestinationWidth(w)?;
    let mem = InMemoryRandomAccessStream::new()?;
    p.RenderWithOptionsToStreamAsync(&mem, &o)?.join()?;
    p.Close()?;
    let s: IStream = unsafe { CreateStreamOverRandomAccessStream(&mem.cast::<IRandomAccessStream>()?)? };
    unsafe { s.Seek(0, STREAM_SEEK_SET, None)? };
    media::decode_stream(&s, 8192)
}
