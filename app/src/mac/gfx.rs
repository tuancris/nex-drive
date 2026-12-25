//! Thin layer over CoreGraphics and CoreText, with the interface of the Windows one. All coordinates are in points,
//! which are the DIPs of the shared code, from the top left corner.
use crate::doc::Run;
use crate::win::Win;
use objc2::rc::Retained;
use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{NSFont, NSFontManager, NSFontTraitMask, NSFontWeight, NSFontWeightBold, NSFontWeightRegular, NSFontWeightSemibold, NSGraphicsContext, NSImage};
use objc2_core_foundation::{CFAttributedString, CFData, CFRange, CFRetained, CGAffineTransform, CGPoint, CGRect, CGSize};
use objc2_core_graphics::*;
use objc2_core_text::{CTLine, CTLineTruncationType, CTTypesetter};
use objc2_foundation::{NSData, NSMutableAttributedString, NSRange, NSString};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

pub use nex_docs::{Al, Pixels, R, r};

#[derive(Debug)]
pub struct NoTarget;
impl std::fmt::Display for NoTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("nothing to draw on")
    }
}
pub type Made<T> = Result<T, NoTarget>;

/// A picture, with the scaled copies that were drawn last.
#[derive(Clone)]
pub struct Bmp(Rc<Picture>);
struct Picture {
    img: CFRetained<CGImage>,
    /// Width, height and corner radius in pixels, and the picture cut to that shape.
    covers: RefCell<Vec<((u32, u32, u32), CFRetained<CGImage>)>>,
    /// The whole picture at the size it is on screen.
    fit: RefCell<((u32, u32), Option<CFRetained<CGImage>>)>,
}
/// Width and height in pixels.
pub fn size_of_bmp(b: &Bmp) -> (f32, f32) {
    let i = Some(&*b.0.img);
    (CGImage::width(i) as f32, CGImage::height(i) as f32)
}

/// 0xRRGGBB plus opacity.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct C(pub u32, pub f32);
impl C {
    pub fn a(self, a: f32) -> C {
        C(self.0, self.1 * a)
    }
    fn parts(self) -> [f64; 4] {
        let f = |s: u32| ((self.0 >> s) & 255) as f64 / 255.0;
        [f(16), f(8), f(0), self.1 as f64]
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Wt {
    Normal,
    Semi,
    Bold,
    #[allow(dead_code)] // only the Windows window buttons ask for it
    Icon,
    Mono,
}

#[derive(PartialEq, Eq, Hash)]
struct Key {
    text: String,
    size: u32,
    wt: Wt,
    /// Width to wrap or truncate at.
    w: u32,
    /// Rows, for wrapped text.
    rows: u32,
}
#[derive(Clone)]
struct Line {
    l: CFRetained<CTLine>,
    w: f32,
    asc: f32,
    desc: f32,
}
/// Wrapped lines, and how many rows the whole text needs.
type Lines = Rc<(Vec<Line>, usize)>;

/// Text in several styles, wrapped.
#[derive(Clone)]
pub struct TextLayout(Rc<Rich>);
struct Rich {
    /// With position of the start of the baseline.
    lines: Vec<(CFRetained<CTLine>, f64, f64)>,
    /// Start, end, height, thickness.
    strikes: Vec<(f32, f32, f32, f32, Option<u32>)>,
}

/// Icon code for uploads.
pub const UPLOAD: char = '\u{E898}';
/// Distance between lines of a paragraph, in font sizes: the same as Segoe UI, so that layouts match Windows.
const LEADING: f32 = 1.33;

/// San Francisco is larger than Segoe UI at the same size. This gives lowercase letters the same height, and lines the
/// same width, as on Windows.
const SMALLER: f32 = 0.96;

pub struct Gfx {
    win: Win,
    /// What to draw on, during a frame.
    pub ctx: Option<CFRetained<CGContext>>,
    space: CFRetained<CGColorSpace>,
    fonts: HashMap<(u32, Wt), Retained<NSFont>>,
    lines: HashMap<Key, Line>,
    paras: HashMap<Key, Lines>,
    /// By icon, color, opacity and size in pixels.
    icons: HashMap<(char, u32, u32, u32), CFRetained<CGImage>>,
    /// The current transform, see [`Gfx::xf`], and the ones to go back to when a clip ends.
    now: Cell<(f32, f32, f32)>,
    saved: RefCell<Vec<(f32, f32, f32)>>,
    pub dpi: f32,
    /// Pictures stay usable for as long as the app runs, so this never changes.
    pub epoch: u32,
}

fn rect(q: R) -> CGRect {
    CGRect { origin: CGPoint { x: q.x as f64, y: q.y as f64 }, size: CGSize { width: q.w.max(0.0) as f64, height: q.h.max(0.0) as f64 } }
}
fn plain(k: f64, x: f64, y: f64) -> CGAffineTransform {
    CGAffineTransform { a: k, b: 0.0, c: 0.0, d: k, tx: x, ty: y }
}
/// Rounded rectangle; CoreGraphics aborts when the corners do not fit.
fn outline(q: R, rad: f32) -> CFRetained<CGPath> {
    let rad = rad.min(q.w / 2.0).min(q.h / 2.0).max(0.0) as f64;
    unsafe { CGPath::with_rounded_rect(rect(q), rad, rad, std::ptr::null()) }
}
pub fn srgb() -> CFRetained<CGColorSpace> {
    CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).expect("sRGB")
}
/// A picture in memory to draw on: premultiplied BGRA.
pub fn canvas(w: usize, h: usize) -> Option<CFRetained<CGContext>> {
    let info = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
    unsafe { CGBitmapContextCreate(std::ptr::null_mut(), w, h, 8, w * 4, Some(&srgb()), info) }
}
/// Pictures are stored upside down for a context whose origin is at the top.
fn blit(c: &CGContext, img: &CGImage, q: R) {
    let c = Some(c);
    CGContext::save_g_state(c);
    CGContext::translate_ctm(c, q.x as f64, q.bottom() as f64);
    CGContext::scale_ctm(c, 1.0, -1.0);
    CGContext::draw_image(c, rect(r(0.0, 0.0, q.w, q.h)), Some(img));
    CGContext::restore_g_state(c);
}
pub fn image_of(p: &Pixels) -> Option<CFRetained<CGImage>> {
    if p.w == 0 || p.h == 0 || p.data.len() < p.w as usize * p.h as usize * 4 {
        return None;
    }
    let data = CFData::from_bytes(&p.data);
    let from = CGDataProvider::with_cf_data(Some(&data))?;
    let info = CGBitmapInfo(CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0);
    unsafe {
        CGImage::new(p.w as usize, p.h as usize, 8, 32, p.w as usize * 4, Some(&srgb()), info, Some(&from), std::ptr::null(), true, CGColorRenderingIntent::RenderingIntentDefault)
    }
}

/// Fonts that documents ask for and macOS does not have: the nearest one, and how much smaller to set it.
fn stand_in(name: &str) -> Option<(&'static str, f32)> {
    Some(match name.to_lowercase().as_str() {
        "calibri" | "calibri light" | "carlito" | "candara" | "corbel" => ("Helvetica Neue", 0.93),
        "cambria" | "cambria math" | "constantia" | "times" | "liberation serif" => ("Times New Roman", 1.0),
        "consolas" | "lucida console" | "cascadia mono" | "cascadia code" => ("Menlo", 0.92),
        "arial narrow" => ("Arial Narrow", 1.0),
        "liberation sans" => ("Arial", 1.0),
        "wingdings" | "symbol" => ("Arial", 1.0),
        _ => return None,
    })
}

impl Gfx {
    pub fn new(win: Win, dpi: f32) -> Made<Self> {
        Ok(Gfx {
            win,
            ctx: None,
            space: srgb(),
            fonts: HashMap::new(),
            lines: HashMap::new(),
            paras: HashMap::new(),
            icons: HashMap::new(),
            now: Cell::new((1.0, 0.0, 0.0)),
            saved: RefCell::new(vec![]),
            dpi,
            epoch: 0,
        })
    }
    pub fn size(&self) -> (f32, f32) {
        crate::win::size(self.win)
    }
    /// Pixels per point.
    fn k(&self) -> f32 {
        self.dpi / 96.0
    }
    pub fn set_dpi(&mut self, dpi: f32) {
        if self.dpi != dpi {
            self.dpi = dpi;
            self.icons.clear();
        }
    }
    /// Frees what the next frame can make again.
    pub fn release(&mut self) {
        self.icons.clear();
        self.lines.clear();
        self.paras.clear();
    }

    pub fn begin(&mut self, bg: C) -> Made<()> {
        let c = self.ctx.clone().ok_or(NoTarget)?;
        let g = Some(&*c);
        self.now.set((1.0, 0.0, 0.0));
        self.saved.borrow_mut().clear();
        CGContext::set_fill_color_space(g, Some(&self.space));
        CGContext::set_stroke_color_space(g, Some(&self.space));
        CGContext::set_text_matrix(g, CGAffineTransform { a: 1.0, b: 0.0, c: 0.0, d: -1.0, tx: 0.0, ty: 0.0 });
        CGContext::set_interpolation_quality(g, CGInterpolationQuality::Medium);
        // Windows draws text in shades of gray; the thicker strokes of font smoothing would look bolder than there.
        CGContext::set_should_smooth_fonts(g, false);
        let (w, h) = self.size();
        self.fill(r(0.0, 0.0, w, h), bg);
        Ok(())
    }
    pub fn end(&mut self) -> bool {
        if self.lines.len() > 3000 {
            self.lines.clear();
        }
        if self.paras.len() > 500 {
            self.paras.clear();
        }
        if self.icons.len() > 600 {
            self.icons.clear();
        }
        true
    }

    fn c(&self) -> Option<&CGContext> {
        self.ctx.as_deref()
    }
    fn ink(&self, c: C) -> Option<&CGContext> {
        let g = self.c();
        unsafe { CGContext::set_fill_color(g, c.parts().as_ptr()) }
        g
    }
    fn pen(&self, c: C, w: f32) -> Option<&CGContext> {
        let g = self.c();
        unsafe { CGContext::set_stroke_color(g, c.parts().as_ptr()) }
        CGContext::set_line_width(g, w as f64);
        g
    }
    /// To whole pixels, unless the content is scaled.
    fn snap(&self, v: f32) -> f32 {
        if self.now.get().0 == 1.0 { (v * self.k()).round() / self.k() } else { v }
    }

    pub fn fill(&self, q: R, c: C) {
        CGContext::fill_rect(self.ink(c), rect(q))
    }
    pub fn round(&self, q: R, rad: f32, c: C) {
        if q.w <= 0.0 || q.h <= 0.0 {
            return;
        }
        let g = self.ink(c);
        CGContext::add_path(g, Some(&outline(q, rad)));
        CGContext::fill_path(g);
    }
    pub fn stroke(&self, q: R, rad: f32, c: C, w: f32) {
        let q = q.inset(w / 2.0);
        if q.w <= 0.0 || q.h <= 0.0 {
            return;
        }
        let g = self.pen(c, w);
        CGContext::add_path(g, Some(&outline(q, rad)));
        CGContext::stroke_path(g);
    }
    pub fn line(&self, x1: f32, y1: f32, x2: f32, y2: f32, c: C, w: f32) {
        let p = [CGPoint { x: x1 as f64, y: y1 as f64 }, CGPoint { x: x2 as f64, y: y2 as f64 }];
        unsafe { CGContext::stroke_line_segments(self.pen(c, w), p.as_ptr(), 2) }
    }
    pub fn circle(&self, x: f32, y: f32, rad: f32, c: C) {
        CGContext::fill_ellipse_in_rect(self.ink(c), rect(r(x - rad, y - rad, rad * 2.0, rad * 2.0)))
    }
    pub fn shadow(&self, q: R, rad: f32, depth: f32, alpha: f32) {
        for i in (1..=10).rev() {
            let d = depth * i as f32 / 10.0;
            let s = r(q.x - d, q.y - d + depth * 0.35, q.w + 2.0 * d, q.h + 2.0 * d);
            self.round(s, rad + d, C(0, alpha / 26.0));
        }
    }
    pub fn gradient(&self, q: R, rad: f32, a: C, b: C) {
        let parts = [a.parts(), b.parts()].concat();
        let g = unsafe { CGGradient::with_color_components(Some(&self.space), parts.as_ptr(), [0.0, 1.0].as_ptr(), 2) };
        let (Some(g), c) = (g, self.c()) else { return };
        CGContext::save_g_state(c);
        CGContext::add_path(c, Some(&outline(q, rad)));
        CGContext::clip(c);
        let (from, to) = (CGPoint { x: q.x as f64, y: q.y as f64 }, CGPoint { x: q.right() as f64, y: q.bottom() as f64 });
        CGContext::draw_linear_gradient(c, Some(&g), from, to, CGGradientDrawingOptions(3));
        CGContext::restore_g_state(c);
    }
    pub fn clip(&self, q: R) {
        self.saved.borrow_mut().push(self.now.get());
        CGContext::save_g_state(self.c());
        let (x, y) = (self.snap(q.x), self.snap(q.y));
        CGContext::clip_to_rect(self.c(), rect(r(x, y, self.snap(q.right()) - x, self.snap(q.bottom()) - y)))
    }
    pub fn unclip(&self) {
        if let Some(t) = self.saved.borrow_mut().pop() {
            CGContext::restore_g_state(self.c());
            self.now.set(t);
        }
    }
    /// Scales and moves everything drawn from here on. Not nested: `xf(1.0, 0.0, 0.0)` ends it.
    pub fn xf(&self, k: f32, x: f32, y: f32) {
        let (k0, x0, y0) = self.now.replace((k, x, y));
        let (a, b) = (1.0 / k0 as f64, (x - x0) as f64 / k0 as f64);
        CGContext::concat_ctm(self.c(), plain(k as f64 * a, b, (y - y0) as f64 / k0 as f64));
    }

    // ---- text ----

    fn font(&mut self, size: f32, wt: Wt) -> Retained<NSFont> {
        self.fonts
            .entry((size.to_bits(), wt))
            .or_insert_with(|| unsafe {
                let size = size * SMALLER;
                let of = |w: NSFontWeight| NSFont::systemFontOfSize_weight(size as f64, w);
                match wt {
                    Wt::Normal | Wt::Icon => of(NSFontWeightRegular),
                    Wt::Semi => of(NSFontWeightSemibold),
                    Wt::Bold => of(NSFontWeightBold),
                    Wt::Mono => NSFont::monospacedSystemFontOfSize_weight(size as f64, NSFontWeightRegular),
                }
            })
            .clone()
    }
    /// Text whose color is the one the context has when it is drawn.
    fn styled(&mut self, s: &str, size: f32, wt: Wt) -> CFRetained<CFAttributedString> {
        let f = self.font(size, wt);
        cf(&attributed(&[(s, f)]))
    }
    /// `w`: truncated with an ellipsis if it is wider.
    fn one(&mut self, s: &str, size: f32, wt: Wt, w: f32) -> Line {
        let k = Key { text: s.into(), size: size.to_bits(), wt, w: w.to_bits(), rows: 0 };
        if let Some(l) = self.lines.get(&k) {
            return l.clone();
        }
        // File names can contain line breaks.
        let flat = if s.contains(['\n', '\r', '\t']) { s.replace(['\n', '\r', '\t'], " ") } else { s.to_string() };
        let a = self.styled(&flat, size, wt);
        let mut l = measure(unsafe { CTLine::with_attributed_string(&a) });
        // Widths come from `width`, so they are often exactly the size of the text.
        if l.w > w + 0.1 {
            // Digits are wider than on Windows. Where only a little is missing, letters move closer together.
            let n = flat.chars().count() as f32;
            let tight = (l.w < w * 1.09 && n > 8.0).then(|| self.tightened(&flat, size, wt, (l.w - w) / n));
            l = match tight {
                Some(t) if t.w <= w + 0.5 => t,
                _ => self.shorten(&l, size, wt, w),
            };
        }
        self.lines.insert(k, l.clone());
        l
    }
    fn tightened(&mut self, s: &str, size: f32, wt: Wt, by: f32) -> Line {
        let a = attributed(&[(s, self.font(size, wt))]);
        let all = NSRange::new(0, s.encode_utf16().count());
        let kern = objc2_foundation::NSNumber::new_f64(-by as f64);
        unsafe {
            a.addAttribute_value_range(key(objc2_core_text::kCTKernAttributeName), &kern, all);
            measure(CTLine::with_attributed_string(&cf(&a)))
        }
    }
    fn shorten(&mut self, l: &Line, size: f32, wt: Wt, w: f32) -> Line {
        let dots = self.styled("…", size, wt);
        unsafe {
            let dots = CTLine::with_attributed_string(&dots);
            l.l.truncated_line(w as f64, CTLineTruncationType::End, Some(&dots)).map_or_else(|| l.clone(), measure)
        }
    }
    fn draw(&self, l: &CTLine, x: f32, y: f32) {
        let Some(c) = self.c() else { return };
        CGContext::set_text_position(Some(c), x as f64, y as f64);
        unsafe { l.draw(c) }
    }

    /// One line, vertically centered, truncated with an ellipsis.
    pub fn text(&mut self, s: &str, q: R, size: f32, wt: Wt, al: Al, c: C) {
        if s.is_empty() || q.w <= 0.0 {
            return;
        }
        let l = self.one(s, size, wt, q.w);
        let y = self.snap(q.y + (q.h + l.asc - l.desc) / 2.0);
        self.ink(c);
        self.draw(&l.l, aligned(&q, l.w, al), y);
    }
    /// Multiple lines, aligned to the top. Returns the actual height.
    pub fn para(&mut self, s: &str, q: R, size: f32, wt: Wt, al: Al, c: C) -> f32 {
        let lead = size * LEADING;
        let rows = ((q.h + 2.0) / lead).floor().max(1.0) as usize;
        let k = Key { text: s.into(), size: size.to_bits(), wt, w: q.w.to_bits(), rows: rows as u32 };
        let lines = match self.paras.get(&k) {
            Some(l) => l.clone(),
            None => {
                let l = Rc::new(self.wrap(s, size, wt, q.w, rows));
                self.paras.insert(k, l.clone());
                l
            }
        };
        self.ink(c);
        for (i, l) in lines.0.iter().enumerate() {
            let y = self.snap(q.y + i as f32 * lead + (lead + l.asc - l.desc) / 2.0);
            self.draw(&l.l, aligned(&q, l.w, al), y);
        }
        lines.1 as f32 * lead
    }
    fn wrap(&mut self, s: &str, size: f32, wt: Wt, w: f32, rows: usize) -> (Vec<Line>, usize) {
        let a = self.styled(s, size, wt);
        let n = s.encode_utf16().count() as isize;
        let (mut out, mut at, mut all) = (vec![], 0, 0);
        unsafe {
            let t = CTTypesetter::with_attributed_string(&a);
            while at < n {
                let len = t.suggest_line_break(at, w.max(1.0) as f64).max(1);
                if all + 1 == rows && at + len < n {
                    // The last one that fits says that there is more.
                    let rest = measure(t.line(CFRange { location: at, length: n - at }));
                    out.push(self.shorten(&rest, size, wt, w));
                } else if all < rows {
                    out.push(measure(t.line(CFRange { location: at, length: len })));
                }
                all += 1;
                at += len;
            }
        }
        (out, all.max(1))
    }
    pub fn width(&mut self, s: &str, size: f32, wt: Wt) -> f32 {
        if s.is_empty() { 0.0 } else { self.one(s, size, wt, 4096.0).w }
    }

    /// Wrapped text in several styles: layout, width, height.
    pub fn rich(&self, runs: &[Run], w: f32, al: Al, line: f32) -> Option<(TextLayout, f32, f32)> {
        runs.first()?;
        let mut parts = vec![];
        for x in runs {
            parts.push((x.text.as_str(), document_font(x)?));
        }
        let a = attributed(&parts);
        let mut at = 0;
        let mut spans = vec![];
        for x in runs {
            let range = NSRange::new(at, x.text.encode_utf16().count());
            at += range.length;
            if range.length == 0 {
                continue;
            }
            if x.under {
                unsafe { a.addAttribute_value_range(key(objc2_core_text::kCTUnderlineStyleAttributeName), &objc2_foundation::NSNumber::new_i32(1), range) }
            }
            if let Some(c) = x.color {
                let c = unsafe { CGColor::new(Some(&self.space), C(c, 1.0).parts().as_ptr()) }?;
                unsafe {
                    a.removeAttribute_range(key(objc2_core_text::kCTForegroundColorFromContextAttributeName), range);
                    a.addAttribute_value_range(key(objc2_core_text::kCTForegroundColorAttributeName), (&*c as &objc2_core_foundation::CFType).as_ref(), range);
                }
            }
            if x.strike {
                spans.push((range.location as isize, at as isize, x.size.max(8.0), x.color));
            }
        }
        let tabs = objc2_app_kit::NSMutableParagraphStyle::new();
        tabs.setTabStops(Some(&objc2_foundation::NSArray::new()));
        tabs.setDefaultTabInterval(48.0);
        unsafe { a.addAttribute_value_range(key(objc2_core_text::kCTParagraphStyleAttributeName), &tabs, NSRange::new(0, at)) }
        let a = cf(&a);
        let n = at as isize;
        let mut out = Rich { lines: vec![], strikes: vec![] };
        let (mut y, mut widest, mut from) = (0.0f64, 0.0f64, 0);
        unsafe {
            if n == 0 {
                let f = document_font(&runs[0])?;
                return Some((TextLayout(Rc::new(out)), 0.0, (f.ascender() - f.descender() + f.leading()) as f32 * line));
            }
            let t = CTTypesetter::with_attributed_string(&a);
            while from < n {
                let len = t.suggest_line_break(from, w.max(1.0) as f64).max(1);
                let l = t.line(CFRange { location: from, length: len });
                let (mut asc, mut desc, mut lead) = (0.0, 0.0, 0.0);
                let lw = l.typographic_bounds(&mut asc, &mut desc, &mut lead);
                let seen = lw - l.trailing_whitespace_width();
                let x = match al {
                    Al::L => 0.0,
                    Al::C => (w as f64 - seen) / 2.0,
                    Al::R => w as f64 - seen,
                };
                let base = y + (asc + lead / 2.0) * line as f64;
                for (a, b, size, c) in &spans {
                    let (a, b) = ((*a).max(from), (*b).min(from + len));
                    if a < b {
                        let p = |i| (x + l.offset_for_string_index(i, std::ptr::null_mut())) as f32;
                        out.strikes.push((p(a), p(b), base as f32 - size * 0.27, size * 0.07, *c));
                    }
                }
                out.lines.push((l, x, base));
                widest = widest.max(lw);
                y += (asc + desc + lead) * line as f64;
                from += len;
            }
        }
        Some((TextLayout(Rc::new(out)), widest as f32, y as f32))
    }
    pub fn put(&self, l: &TextLayout, x: f32, y: f32, c: C) {
        self.ink(c);
        for (l, dx, dy) in &l.0.lines {
            self.draw(l, x + *dx as f32, y + *dy as f32);
        }
        for (a, b, h, w, own) in &l.0.strikes {
            self.fill(r(x + a, y + h, b - a, *w), own.map_or(c, |v| C(v, c.1)));
        }
    }

    // ---- icons and pictures ----

    /// Icons are 24 x 24 SVG drawings.
    pub fn icon(&mut self, g: char, q: R, size: f32, c: C) {
        let size = size * 1.25;
        let px = (size * self.k()).round().max(1.0) as u32;
        let k = (g, c.0, c.1.to_bits(), px);
        if !self.icons.contains_key(&k) {
            let Some(i) = crate::icons::svg(g).and_then(|s| drawing(s, c, px)) else { return };
            self.icons.insert(k, i);
        }
        let size = px as f32 / self.k();
        let q = r(self.snap(q.x + (q.w - size) / 2.0), self.snap(q.y + (q.h - size) / 2.0), size, size);
        if let Some(c) = self.c() {
            blit(c, &self.icons[&k], q);
        }
    }
    /// Filled, or outlined when `w` is set.
    pub fn ellipse(&self, q: R, c: C, w: Option<f32>) {
        match w {
            Some(w) => CGContext::stroke_ellipse_in_rect(self.pen(c, w), rect(q)),
            None => CGContext::fill_ellipse_in_rect(self.ink(c), rect(q)),
        }
    }
    /// `crop`: fractions cut off at the left, top, right and bottom.
    pub fn image_part(&self, b: &Bmp, q: R, crop: [f32; 4]) {
        let (w, h) = (1.0 - crop[0] - crop[2], 1.0 - crop[1] - crop[3]);
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let all = r(q.x - q.w * crop[0] / w, q.y - q.h * crop[1] / h, q.w / w, q.h / h);
        self.clip(q);
        self.image(b, all, 1.0);
        self.unclip();
    }
    pub fn bitmap(&self, p: &Pixels) -> Option<Bmp> {
        Some(Bmp(Rc::new(Picture { img: image_of(p)?, covers: RefCell::default(), fit: RefCell::new(((0, 0), None)) })))
    }
    pub fn image(&self, b: &Bmp, q: R, alpha: f32) {
        let Some(c) = self.c() else { return };
        let k = self.k() * self.now.get().0;
        let to = ((q.w * k).round() as u32, (q.h * k).round() as u32);
        let (sw, sh) = size_of_bmp(b);
        CGContext::set_alpha(Some(c), alpha as f64);
        let mut fit = b.0.fit.borrow_mut();
        // Scaling a photo takes a while. Once it stays at one size, keep that copy: moving it around is then free.
        if (to.0 as f32) < sw && (to.1 as f32) < sh && to.0 > 0 && to.1 > 0 {
            if fit.0 != to {
                *fit = (to, None);
            } else if fit.1.is_none() {
                fit.1 = scaled(&b.0.img, to.0, to.1);
            }
        }
        blit(c, fit.1.as_deref().filter(|_| fit.0 == to).unwrap_or(&b.0.img), q);
        CGContext::set_alpha(Some(c), 1.0);
    }
    /// Image that fills a rounded frame, cropping the excess.
    pub fn cover(&self, b: &Bmp, q: R, rad: f32) {
        let Some(c) = self.c() else { return };
        let k = self.k();
        let (x, y) = (self.snap(q.x), self.snap(q.y));
        let key = ((q.w * k).round().max(1.0) as u32, (q.h * k).round().max(1.0) as u32, (rad * k) as u32);
        let mut all = b.0.covers.borrow_mut();
        let i = match all.iter().position(|v| v.0 == key) {
            Some(i) => i,
            None => {
                let Some(i) = covering(b, key, rad * k) else { return };
                if all.len() > 1 {
                    all.remove(0);
                }
                all.push((key, i));
                all.len() - 1
            }
        };
        blit(c, &all[i].1, r(x, y, key.0 as f32 / k, key.1 as f32 / k));
    }
}

fn aligned(q: &R, w: f32, al: Al) -> f32 {
    match al {
        Al::L => q.x,
        Al::C => q.x + (q.w - w) / 2.0,
        Al::R => q.right() - w,
    }
}
fn measure(l: CFRetained<CTLine>) -> Line {
    let (mut asc, mut desc) = (0.0, 0.0);
    let w = unsafe { l.typographic_bounds(&mut asc, &mut desc, std::ptr::null_mut()) };
    Line { l, w: w as f32, asc: asc as f32, desc: desc as f32 }
}
fn key(k: &objc2_core_foundation::CFString) -> &NSString {
    k.as_ref()
}
fn cf(a: &NSMutableAttributedString) -> CFRetained<CFAttributedString> {
    // Toll-free bridged.
    unsafe { CFRetained::retain(std::ptr::NonNull::from(a).cast()) }
}
fn attributed(parts: &[(&str, Retained<NSFont>)]) -> Retained<NSMutableAttributedString> {
    let all: String = parts.iter().map(|p| p.0).collect();
    let a = NSMutableAttributedString::from_nsstring(&NSString::from_str(&all));
    let mut at = 0;
    unsafe {
        for (s, f) in parts {
            let n = s.encode_utf16().count();
            a.addAttribute_value_range(key(objc2_core_text::kCTFontAttributeName), f, NSRange::new(at, n));
            at += n;
        }
        let yes = objc2_foundation::NSNumber::new_bool(true);
        a.addAttribute_value_range(key(objc2_core_text::kCTForegroundColorFromContextAttributeName), &yes, NSRange::new(0, at));
    }
    a
}
fn document_font(x: &Run) -> Option<Retained<NSFont>> {
    thread_local!(static FONTS: RefCell<HashMap<(String, u32, bool, bool), Retained<NSFont>>> = RefCell::default());
    let size = if x.size > 0.0 { x.size } else { 14.0 };
    let k = (x.font.clone().unwrap_or_default(), size.to_bits(), x.bold, x.italic);
    if let Some(f) = FONTS.with(|f| f.borrow().get(&k).cloned()) {
        return Some(f);
    }
    // Tests have threads of their own.
    let main = if cfg!(test) { unsafe { MainThreadMarker::new_unchecked() } } else { MainThreadMarker::new()? };
    let m = NSFontManager::sharedFontManager(main);
    let mut traits = NSFontTraitMask::empty();
    traits.set(NSFontTraitMask::BoldFontMask, x.bold);
    traits.set(NSFontTraitMask::ItalicFontMask, x.italic);
    let weight = if x.bold { 9 } else { 5 };
    let find = |name: &str, size: f32| {
        let name = NSString::from_str(name);
        // A family may lack the slanted cut.
        m.fontWithFamily_traits_weight_size(&name, traits, weight, size as f64)
            .or_else(|| m.fontWithFamily_traits_weight_size(&name, NSFontTraitMask::empty(), weight, size as f64))
    };
    let f = x.font.as_deref().and_then(|n| find(n, size).or_else(|| stand_in(n).and_then(|(n, k)| find(n, size * k))));
    let f = f.unwrap_or_else(|| {
        let f = NSFont::systemFontOfSize_weight(size as f64, unsafe { if x.bold { NSFontWeightBold } else { NSFontWeightRegular } });
        if x.italic { m.convertFont_toHaveTrait(&f, NSFontTraitMask::ItalicFontMask) } else { f }
    });
    FONTS.with(|c| c.borrow_mut().insert(k, f.clone()));
    Some(f)
}

/// An SVG drawing, `px` pixels wide.
fn drawing(s: &str, c: C, px: u32) -> Option<CFRetained<CGImage>> {
    // Drawings with colors of their own say `fill="none"`; the others inherit this one.
    let own = s.split('>').next().is_some_and(|h| h.contains("fill="));
    let s = if own { s.to_string() } else { s.replacen("<svg ", &format!("<svg fill=\"#{:06x}\" fill-opacity=\"{}\" ", c.0, c.1), 1) };
    let i = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(s.as_bytes()))?;
    let ctx = canvas(px as usize, px as usize)?;
    let old = NSGraphicsContext::currentContext();
    NSGraphicsContext::setCurrentContext(Some(&NSGraphicsContext::graphicsContextWithCGContext_flipped(&ctx, false)));
    i.drawInRect(rect(r(0.0, 0.0, px as f32, px as f32)));
    NSGraphicsContext::setCurrentContext(old.as_deref());
    CGBitmapContextCreateImage(Some(&ctx))
}
fn scaled(i: &CGImage, w: u32, h: u32) -> Option<CFRetained<CGImage>> {
    let c = canvas(w as usize, h as usize)?;
    CGContext::set_interpolation_quality(Some(&c), CGInterpolationQuality::High);
    CGContext::draw_image(Some(&c), rect(r(0.0, 0.0, w as f32, h as f32)), Some(i));
    CGBitmapContextCreateImage(Some(&c))
}
fn covering(b: &Bmp, (w, h, _): (u32, u32, u32), rad: f32) -> Option<CFRetained<CGImage>> {
    let c = canvas(w as usize, h as usize)?;
    let (w, h, (sw, sh)) = (w as f32, h as f32, size_of_bmp(b));
    CGContext::set_interpolation_quality(Some(&c), CGInterpolationQuality::High);
    CGContext::add_path(Some(&c), Some(&outline(r(0.0, 0.0, w, h), rad)));
    CGContext::clip(Some(&c));
    let k = (w / sw).max(h / sh);
    CGContext::draw_image(Some(&c), rect(r((w - sw * k) / 2.0, (h - sh * k) / 2.0, sw * k, sh * k)), Some(&b.0.img));
    CGBitmapContextCreateImage(Some(&c))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gfx() -> Gfx {
        Gfx::new(Win, 192.0).unwrap()
    }

    #[test]
    fn long_text_is_cut_and_wrapped() {
        let mut g = gfx();
        let s = "Ảnh chụp ở Đà Nẵng tháng 12 năm 2026";
        let w = g.width(s, 14.0, Wt::Normal);
        assert!(w > 100.0);
        assert!((g.one(s, 14.0, Wt::Normal, w).w - w).abs() < 0.01, "text that just fits stays whole");
        assert!(g.one(s, 14.0, Wt::Normal, 80.0).w <= 80.1);
        assert!(g.one(s, 14.0, Wt::Normal, w * 0.95).w <= w * 0.95 + 0.5);
        let (lines, all) = g.wrap(s, 14.0, Wt::Normal, 80.0, 2);
        assert_eq!(lines.len(), 2);
        assert!(all > 2 && lines.iter().all(|l| l.w < 90.0));
        assert_eq!(g.wrap("một\nhai", 14.0, Wt::Normal, 500.0, 9).1, 2);
    }

    #[test]
    fn every_icon_can_be_drawn() {
        for g in ('\u{E700}'..='\u{F8FF}').filter(|c| crate::icons::svg(*c).is_some()) {
            let i = drawing(crate::icons::svg(g).unwrap(), C(0xFF8800, 1.0), 48).unwrap_or_else(|| panic!("{g:?}"));
            let from = CGImage::data_provider(Some(&i)).unwrap();
            let bytes = CGDataProvider::data(Some(&from)).unwrap().to_vec();
            assert!(bytes.chunks(4).filter(|p| p[3] > 200).count() > 60, "{g:?} is empty");
        }
    }

    #[test]
    fn documents_keep_their_styles() {
        let g = gfx();
        let run = |s: &str| Run { text: s.into(), size: 16.0, font: Some("Calibri".into()), ..Default::default() };
        let (one, w, h) = g.rich(&[run("xin chào "), Run { strike: true, bold: true, ..run("các bạn") }], 1000.0, Al::L, 1.0).unwrap();
        assert_eq!((one.0.lines.len(), one.0.strikes.len()), (1, 1));
        assert!(w > 60.0 && h > 14.0);
        let (two, _, h2) = g.rich(&[run("xin chào các bạn, lâu rồi không gặp")], 80.0, Al::R, 1.5).unwrap();
        assert!(two.0.lines.len() > 2 && h2 > h * 2.0);
        assert!(g.rich(&[run("")], 80.0, Al::L, 1.0).unwrap().2 > 10.0, "an empty paragraph has a height");
    }
}
