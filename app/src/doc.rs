//! Previews inside the app: Office files and text through [`nex_docs`], pictures and PDF through the system.
use crate::gfx::Pixels;
use crate::media;
use crate::own;
use nex_core::lang::t;
use nex_core::model::{Cat, ext};
pub use nex_docs::*;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};

#[cfg_attr(windows, path = "pdf_win.rs")]
#[cfg_attr(target_os = "macos", path = "mac/pdf.rs")]
mod pages;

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
            .ok_or_else(|| t(own("Windows không đọc được định dạng này", "macOS không đọc được định dạng này"), own("Windows cannot decode this format", "macOS cannot decode this format")).into());
    }
    nex_docs::load(p, |b| media::decode_bytes(b, 1600)).map(Into::into).map_err(|e| {
        #[cfg(debug_assertions)]
        eprintln!("preview: {e:#}");
        let _ = e;
        t("Không đọc được file này. File có thể bị hỏng hoặc có mật khẩu.", "This file cannot be read. It may be damaged or password protected.").into()
    })
}

// ---- PDF, drawn by the system ----

fn pdf(p: &Path, page: impl Fn(usize, u32, Option<Pixels>) + Send + 'static) -> Result<Doc, String> {
    // PDF objects stay on one thread, which ends when the viewer drops `ask`.
    let (ask, rx) = channel();
    let (tell, told) = channel();
    let p = p.to_path_buf();
    std::thread::spawn(move || {
        match pages::open(&p) {
            Ok((d, sizes)) => {
                if tell.send(Ok(sizes)).is_ok() {
                    serve(&d, rx, page)
                }
            }
            Err(locked) => {
                let s = if locked {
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

fn serve(d: &pages::Pdf, rx: Receiver<Vec<(usize, u32)>>, page: impl Fn(usize, u32, Option<Pixels>)) {
    while let Ok(mut want) = rx.recv() {
        let mut i = 0;
        loop {
            // Scrolled on in the meantime: only the newest request matters.
            while let Ok(w) = rx.try_recv() {
                (want, i) = (w, 0);
            }
            let Some(&(n, w)) = want.get(i) else { break };
            page(n, w, pages::render(d, n, w));
            i += 1;
        }
    }
}
