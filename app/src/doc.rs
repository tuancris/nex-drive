//! Documents shown inside the app: what a preview is made of, plus the text, CSV and PDF readers. Office files are in
//! [`crate::office`]. Files are untrusted, so sizes are capped and a parser failure only ends the preview.
use crate::gfx::{Al, Pixels, R};
use crate::media;
use nex_core::lang::t;
use nex_core::model::{Cat, Item, ext};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Storage::Streams::{IRandomAccessStream, InMemoryRandomAccessStream};
use windows::Win32::System::Com::{IStream, STREAM_SEEK_SET};
use windows::Win32::System::WinRT::{CreateRandomAccessStreamOnFile, CreateStreamOverRandomAccessStream};
use windows::core::{HSTRING, Interface};

/// Only the beginning of a longer text file is shown.
const TEXT_MAX: usize = 4 << 20;
pub const ROWS_MAX: u32 = 20_000;
pub const COLS_MAX: u32 = 256;

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Run {
    pub text: String,
    /// In DIPs.
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub under: bool,
    pub strike: bool,
    pub color: Option<u32>,
    pub font: Option<String>,
}
#[derive(Clone, Debug)]
pub struct Para {
    pub runs: Vec<Run>,
    pub al: Al,
    pub left: f32,
    pub right: f32,
    /// Extra indent of the first line; negative when it hangs to the left.
    pub first: f32,
    pub bullet: String,
    pub before: f32,
    pub after: f32,
    /// Multiple of the natural line height.
    pub line: f32,
}
impl Default for Para {
    fn default() -> Self {
        Para { runs: vec![], al: Al::L, left: 0.0, right: 0.0, first: 0.0, bullet: String::new(), before: 0.0, after: 0.0, line: 1.0 }
    }
}
#[derive(Clone, Debug, Default)]
pub struct TCell {
    pub span: usize,
    pub fill: Option<u32>,
    pub blocks: Vec<Block>,
    /// Continues the cell above.
    pub joined: bool,
}
#[derive(Clone, Debug, Default)]
pub struct Table {
    pub cols: Vec<f32>,
    pub rows: Vec<Vec<TCell>>,
    pub heights: Vec<f32>,
    pub border: bool,
}
#[derive(Clone, Debug)]
pub enum Block {
    Para(Para),
    Table(Table),
    /// Index into the picture list, width, height.
    Image(usize, f32, f32, Al),
    PageBreak,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Form {
    Rect,
    Round,
    Ellipse,
    Line,
}
#[derive(Clone, Debug)]
pub struct Shape {
    pub q: R,
    pub form: Form,
    pub flip: bool,
    pub fill: Option<u32>,
    pub line: Option<(u32, f32)>,
    pub image: Option<usize>,
    /// Part of the picture that is cut off: left, top, right, bottom.
    pub crop: [f32; 4],
    pub paras: Vec<Para>,
    pub table: Option<Table>,
    /// 0 top, 1 middle, 2 bottom.
    pub anchor: u8,
    pub inset: [f32; 4],
}
#[derive(Clone, Debug)]
pub struct Slide {
    pub bg: u32,
    pub shapes: Vec<Shape>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cell {
    pub text: String,
    pub al: Option<Al>,
    pub bold: bool,
    pub italic: bool,
    pub wrap: bool,
    pub size: f32,
    pub color: Option<u32>,
    pub fill: Option<u32>,
    pub border: bool,
}
#[derive(Clone, Debug, Default)]
pub struct Sheet {
    pub name: String,
    /// Left edge of every column, plus the right edge of the last one.
    pub xs: Vec<f32>,
    pub ys: Vec<f32>,
    pub cells: BTreeMap<(u32, u32), Cell>,
    /// First row, first column, last row, last column.
    pub merges: Vec<(u32, u32, u32, u32)>,
    pub cut: bool,
}
impl Sheet {
    /// `widths` and `heights` hold sizes stored in the file; other columns are sized to their text.
    pub fn finish(&mut self, widths: &BTreeMap<u32, f32>, heights: &BTreeMap<u32, f32>, auto: bool) {
        let rows = self.cells.keys().map(|k| k.0 + 1).max().unwrap_or(0).max(30);
        let cols = self.cells.keys().map(|k| k.1 + 1).max().unwrap_or(0).max(12);
        let mut fit = vec![if auto { 56.0f32 } else { 64.0 }; cols as usize];
        if auto {
            for ((_, c), x) in &self.cells {
                let n = x.text.lines().map(|l| l.chars().count()).max().unwrap_or(0) as f32;
                fit[*c as usize] = fit[*c as usize].max((n * 7.2 + 14.0).min(340.0));
            }
        }
        let sum = |n: u32, f: &dyn Fn(u32) -> f32| {
            let mut v = vec![0.0f32];
            for i in 0..n {
                v.push(v[i as usize] + f(i));
            }
            v
        };
        self.xs = sum(cols, &|i| widths.get(&i).copied().unwrap_or(fit[i as usize]));
        self.ys = sum(rows, &|i| heights.get(&i).copied().unwrap_or(20.0));
    }
}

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

/// Can this file be shown inside the app?
pub fn supported(it: &Item) -> bool {
    let e = ext(&it.name);
    let max = match (it.cat, e.as_str()) {
        (Cat::Image, _) | (_, "pdf") => return true,
        (_, "docx" | "docm" | "xlsx" | "xlsm" | "xls" | "xlsb" | "ods" | "pptx" | "pptm" | "ppsx") => 200 << 20,
        (Cat::Code, _) | (_, "txt" | "md" | "csv" | "tsv" | "log" | "ini" | "cfg" | "conf" | "srt" | "vtt" | "bat" | "cmd") => 32 << 20,
        _ => return false,
    };
    it.size <= max
}

/// `page` receives rendered PDF pages.
pub fn load(p: &Path, page: impl Fn(usize, u32, Option<Pixels>) + Send + 'static) -> Result<Doc, String> {
    let name = p.file_name().unwrap_or_default().to_string_lossy();
    let e = ext(&name);
    let r = match e.as_str() {
        "pdf" => return pdf(p, page),
        "docx" | "docm" => crate::office::docx(p),
        "pptx" | "pptm" | "ppsx" => crate::office::pptx(p),
        "xlsx" | "xlsm" => crate::office::xlsx(p).or_else(|_| crate::office::workbook(p)),
        "xls" | "xlsb" | "ods" => crate::office::workbook(p),
        _ if Cat::of(&name) == Cat::Image => {
            return media::decode(p, 4096)
                .map(Doc::Image)
                .ok_or_else(|| t("Windows không đọc được định dạng này", "Windows cannot decode this format").into());
        }
        _ => text(p, &e),
    };
    r.map_err(|e| {
        #[cfg(debug_assertions)]
        eprintln!("preview: {e:#}");
        let _ = e;
        t("Không đọc được file này. File có thể bị hỏng hoặc có mật khẩu.", "This file cannot be read. It may be damaged or password protected.").into()
    })
}

fn text(p: &Path, e: &str) -> anyhow::Result<Doc> {
    use std::io::Read;
    let mut b = vec![];
    std::fs::File::open(p)?.take(TEXT_MAX as u64 + 1).read_to_end(&mut b)?;
    let cut = b.len() > TEXT_MAX;
    b.truncate(TEXT_MAX);
    let s = to_text(&b, cut);
    if matches!(e, "csv" | "tsv") {
        return Ok(Doc::Sheets(vec![csv(&s, e == "tsv", cut)]));
    }
    let lines = s.lines().map(|l| l.replace('\t', "    ").replace(|c: char| c.is_control(), "\u{FFFD}")).collect();
    Ok(Doc::Text { lines, cut })
}

pub fn to_text(b: &[u8], cut: bool) -> String {
    let wide = |b: &[u8], f: fn([u8; 2]) -> u16| {
        String::from_utf16_lossy(&b.chunks_exact(2).map(|c| f([c[0], c[1]])).collect::<Vec<_>>())
    };
    match b {
        [0xFF, 0xFE, r @ ..] => return wide(r, u16::from_le_bytes),
        [0xFE, 0xFF, r @ ..] => return wide(r, u16::from_be_bytes),
        _ => {}
    }
    let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b);
    match std::str::from_utf8(b) {
        Ok(s) => s.into(),
        // Cut in the middle of a character.
        Err(e) if cut && e.valid_up_to() + 4 > b.len() => String::from_utf8_lossy(&b[..e.valid_up_to()]).into(),
        Err(_) => unsafe {
            use windows::Win32::Globalization::*;
            let n = MultiByteToWideChar(CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), b, None);
            let mut w = vec![0u16; n.max(0) as usize];
            MultiByteToWideChar(CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), b, Some(&mut w));
            String::from_utf16_lossy(&w)
        },
    }
}

fn csv(s: &str, tab: bool, cut: bool) -> Sheet {
    let head = s.lines().next().unwrap_or("");
    let count = |c: char| head.matches(c).count();
    let sep = if tab { '\t' } else { [',', ';', '\t', '|'].into_iter().rev().max_by_key(|c| count(*c)).unwrap() };
    let mut sh = Sheet { name: "CSV".into(), cut, ..Default::default() };
    let (mut r, mut c, mut cur, mut quoted) = (0u32, 0u32, String::new(), false);
    let mut put = |r: u32, c: u32, s: &mut String| {
        let text = std::mem::take(s);
        if !text.is_empty() && c < COLS_MAX {
            let num = text.len() < 20 && text.replace(',', "").parse::<f64>().is_ok();
            sh.cells.insert((r, c), Cell { text, al: num.then_some(Al::R), size: 13.0, bold: r == 0, ..Default::default() });
        }
    };
    let mut it = s.chars().peekable();
    while let Some(ch) = it.next() {
        match ch {
            '"' if quoted && it.peek() == Some(&'"') => {
                it.next();
                cur.push('"');
            }
            '"' if quoted || cur.is_empty() => quoted = !quoted,
            _ if quoted => cur.push(ch),
            '\r' => {}
            '\n' => {
                put(r, c, &mut cur);
                (r, c) = (r + 1, 0);
                if r >= ROWS_MAX {
                    break;
                }
            }
            _ if ch == sep => {
                put(r, c, &mut cur);
                c += 1;
            }
            _ => cur.push(ch),
        }
    }
    put(r, c, &mut cur);
    sh.cut |= r >= ROWS_MAX;
    sh.finish(&BTreeMap::new(), &BTreeMap::new(), true);
    sh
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_csv() {
        let s = csv("name;qty\n\"a;\"\"b\"\"\";1,5\nx;2", false, false);
        assert_eq!(s.cells[&(1, 0)].text, "a;\"b\"");
        assert_eq!(s.cells[&(2, 1)].al, Some(Al::R));
    }
    #[test]
    fn decodes_text() {
        assert_eq!(to_text(b"\xEF\xBB\xBFab", false), "ab");
        assert_eq!(to_text(b"\xFF\xFEa\0", false), "a");
        assert_eq!(to_text(&"ế".as_bytes()[..2], true), "");
    }
    #[test]
    fn what_can_be_shown() {
        let it = |n: &str| Item {
            id: String::new(),
            parent: String::new(),
            cat: Cat::of(n),
            name: n.into(),
            size: 10,
            mtime: 0,
            created: 0,
            starred: false,
            trashed: 0,
            enc: false,
        };
        for n in ["a.pdf", "a.DOCX", "a.xlsx", "a.xls", "a.pptx", "a.txt", "a.rs", "a.png", "a.log"] {
            assert!(supported(&it(n)), "{n}");
        }
        for n in ["a.exe", "a.rar", "a.doc", "a"] {
            assert!(!supported(&it(n)), "{n}");
        }
    }
}
