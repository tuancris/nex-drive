//! Previews inside the app: Office files and text through [`nex_docs`], pictures and PDF through Windows.
use crate::gfx::Pixels;
use crate::media;
use nex_core::lang::t;
use nex_core::model::{Cat, ext};
pub use nex_docs::*;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Storage::Streams::{IRandomAccessStream, InMemoryRandomAccessStream};
use windows::Win32::System::Com::{IStream, STREAM_SEEK_SET};
use windows::Win32::System::WinRT::{CreateRandomAccessStreamOnFile, CreateStreamOverRandomAccessStream};
use windows::core::{HSTRING, Interface};

pub enum Doc {
    Image(Pixels),
    Text { lines: Vec<String>, cut: bool },
    /// A Word document: page width and margins, then blocks from top to bottom.
    Flow { w: f32, margin: [f32; 4], blocks: Vec<Block>, images: Vec<Option<Pixels>> },
    Slides { w: f32, h: f32, slides: Vec<Slide>, images: Vec<Option<Pixels>> },
    Sheets(Vec<Sheet>),
    /// Page sizes, and where to ask for pages: (page, width in pixels), the newest list replaces older ones.
    Pdf { pages: Vec<(f32, f32)>, ask: Sender<Vec<(usize, u32)>> },
}
impl From<nex_docs::Doc> for Doc {
    fn from(d: nex_docs::Doc) -> Doc {
        use nex_docs::Doc as D;
        match d {
            D::Text { lines, cut } => Doc::Text { lines, cut },
            D::Flow { w, margin, blocks, images } => Doc::Flow { w, margin, blocks, images },
            D::Slides { w, h, slides, images } => Doc::Slides { w, h, slides, images },
            D::Sheets(v) => Doc::Sheets(v),
        }
    }
}

/// `page` receives rendered PDF pages.
pub fn load(p: &Path, page: impl Fn(usize, u32, Option<Pixels>) + Send + 'static) -> Result<Doc, String> {
    let name = p.file_name().unwrap_or_default().to_string_lossy();
    if ext(&name) == "pdf" {
        return pdf(p, page);
    }
    if Cat::of(&name) == Cat::Image {
        return media::decode(p, 4096)
            .map(Doc::Image)
            .ok_or_else(|| t("Windows không đọc được định dạng này", "Windows cannot decode this format").into());
    }
    nex_docs::load(p, |b| media::decode_bytes(b, 1600)).map(Into::into).map_err(|e| {
        #[cfg(debug_assertions)]
        eprintln!("preview: {e:#}");
        let _ = e;
        t("Không đọc được file này. File có thể bị hỏng hoặc có mật khẩu.", "This file cannot be read. It may be damaged or password protected.").into()
    })
}

// ---- PDF, drawn by Windows ----

fn pdf(p: &Path, page: impl Fn(usize, u32, Option<Pixels>) + Send + 'static) -> Result<Doc, String> {
    // Windows PDF objects stay on one thread, which ends when the viewer drops `ask`.
    let (ask, rx) = channel();
    let (tell, told) = channel();
    let p = p.to_path_buf();
    std::thread::spawn(move || {
        media::com();
        match open_pdf(&p) {
            Ok((d, pages)) => {
                if tell.send(Ok(pages)).is_ok() {
                    serve(&d, rx, page)
                }
            }
            Err(e) => {
                // ERROR_WRONG_PASSWORD
                let s = if e.code().0 as u32 == 0x8007_052B {
                    t("File PDF này có mật khẩu. Hãy mở bằng app khác.", "This PDF is password protected. Open it with another app.")
                } else {
                    t("Không đọc được file PDF này.", "This PDF cannot be read.")
                };
                let _ = tell.send(Err(s.to_string()));
            }
        }
    });
    let pages = told.recv().map_err(|e| e.to_string())??;
    Ok(Doc::Pdf { pages, ask })
}

fn open_pdf(p: &Path) -> windows::core::Result<(PdfDocument, Vec<(f32, f32)>)> {
    let s: IRandomAccessStream = unsafe { CreateRandomAccessStreamOnFile(&HSTRING::from(p), 0)? };
    let d = PdfDocument::LoadFromStreamAsync(&s)?.join()?;
    let mut v = vec![];
    for i in 0..d.PageCount()? {
        let z = d.GetPage(i).and_then(|p| p.Size());
        v.push(z.map_or((816.0, 1056.0), |z| (z.Width.max(1.0), z.Height.max(1.0))));
    }
    Ok((d, v))
}

fn serve(d: &PdfDocument, rx: Receiver<Vec<(usize, u32)>>, page: impl Fn(usize, u32, Option<Pixels>)) {
    while let Ok(mut want) = rx.recv() {
        let mut i = 0;
        loop {
            // Scrolled on in the meantime: only the newest request matters.
            while let Ok(w) = rx.try_recv() {
                (want, i) = (w, 0);
            }
            let Some(&(n, w)) = want.get(i) else { break };
            page(n, w, render(d, n as u32, w).ok());
            i += 1;
        }
    }
}

fn render(d: &PdfDocument, n: u32, w: u32) -> windows::core::Result<Pixels> {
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
