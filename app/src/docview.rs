//! Lays out and draws a [`Doc`]. Positions are in document units; one transform turns them into the zoomed view.
use crate::doc::*;
use crate::gfx::{Al, C, Gfx, Pixels, R, Wt, r};
use std::collections::HashMap;
use std::time::Instant;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::Graphics::DirectWrite::IDWriteTextLayout;

enum Op {
    Text(IDWriteTextLayout, f32, f32, u32),
    Fill(R, u32, Form),
    Stroke(R, u32, f32, Form),
    Line(f32, f32, f32, f32, u32, f32),
    Img(R, usize, [f32; 4]),
}
impl Op {
    fn shift(mut self, dx: f32, dy: f32) -> Op {
        match &mut self {
            Op::Text(_, x, y, _) => (*x, *y) = (*x + dx, *y + dy),
            Op::Fill(q, ..) | Op::Stroke(q, ..) | Op::Img(q, ..) => (q.x, q.y) = (q.x + dx, q.y + dy),
            Op::Line(a, b, c, d, ..) => (*a, *b, *c, *d) = (*a + dx, *b + dy, *c + dx, *d + dy),
        }
        self
    }
}

const INK: u32 = 0x1B1F27;
const GRID: u32 = 0xDADFE6;
const GAP: f32 = 16.0;
/// Row header width and column header height of a sheet.
const HEAD: (f32, f32) = (46.0, 24.0);
const LINE: f32 = 19.0;

pub struct DocView {
    pub doc: Doc,
    pub zoom: f32,
    /// Scroll position in DIPs.
    pub x: f32,
    pub y: f32,
    pub sheet: usize,
    area: R,
    scale: f32,
    /// Size of the whole content in DIPs.
    size: (f32, f32),
    /// Top of each block or page, plus the end.
    tops: Vec<f32>,
    ops: Vec<Vec<Op>>,
    slides: HashMap<usize, Vec<Op>>,
    bmps: HashMap<usize, Option<ID2D1Bitmap>>,
    pages: HashMap<usize, (u32, Option<ID2D1Bitmap>)>,
    asked: Vec<(usize, u32)>,
    /// Characters per row, then (line, first character, end) of each row.
    wrap: (usize, Vec<(usize, usize, usize)>),
}

impl DocView {
    pub fn new(doc: Doc) -> Self {
        let mut tops = vec![0.0];
        match &doc {
            Doc::Flow { margin, .. } => tops = vec![margin[1]],
            Doc::Slides { h, slides, .. } => tops.extend((1..=slides.len()).map(|i| i as f32 * (h + GAP))),
            Doc::Pdf { pages, .. } => {
                for p in pages {
                    tops.push(tops[tops.len() - 1] + p.1 + GAP)
                }
            }
            _ => {}
        }
        DocView {
            doc,
            zoom: 1.0,
            x: 0.0,
            y: 0.0,
            sheet: 0,
            area: R::default(),
            scale: 1.0,
            size: (0.0, 0.0),
            tops,
            ops: vec![],
            slides: HashMap::new(),
            bmps: HashMap::new(),
            pages: HashMap::new(),
            asked: vec![],
            wrap: (0, vec![]),
        }
    }
    pub fn page(&mut self, g: &Gfx, n: usize, w: u32, px: Option<Pixels>) {
        let b = px.and_then(|p| g.bitmap(&p));
        self.pages.insert(n, (w, b));
    }
    pub fn zoom_by(&mut self, k: f32) {
        let old = self.zoom;
        self.zoom = (old * k).clamp(0.4, 6.0);
        // Keep the middle of the view in place.
        let k = self.zoom / old;
        self.x = (self.x + self.area.w / 2.0) * k - self.area.w / 2.0;
        self.y = (self.y + self.area.h / 2.0) * k - self.area.h / 2.0;
    }
    pub fn set_sheet(&mut self, i: usize) {
        (self.sheet, self.x, self.y) = (i, 0.0, 0.0);
    }
    pub fn sheets(&self) -> Vec<String> {
        if let Doc::Sheets(v) = &self.doc { v.iter().map(|s| s.name.clone()).collect() } else { vec![] }
    }
    pub fn view_h(&self) -> f32 {
        self.area.h
    }
    /// Track, thumb top and thumb height, if the content is taller than the view.
    pub fn bar(&self) -> Option<(R, f32, f32)> {
        let a = self.area;
        if self.size.1 <= a.h + 1.0 {
            return None;
        }
        let h = (a.h * a.h / self.size.1).max(36.0);
        Some((r(a.right() - 14.0, a.y, 14.0, a.h), a.y + (a.h - h) * self.y / (self.size.1 - a.h), h))
    }
    /// Moves the thumb to `y` on screen.
    pub fn drag_bar(&mut self, y: f32) {
        if let Some((t, _, h)) = self.bar() {
            self.y = (y - t.y) / (t.h - h).max(1.0) * (self.size.1 - t.h);
        }
    }
    /// Page or slide in view and how many there are, or a note that the file is only shown in part.
    pub fn status(&self) -> String {
        use nex_core::lang::t;
        let cut = t("chỉ hiện phần đầu", "showing the beginning only");
        match &self.doc {
            Doc::Slides { .. } | Doc::Pdf { .. } => {
                let mid = (self.y + self.area.h * 0.4) / self.scale;
                let n = self.tops.partition_point(|t| *t <= mid).clamp(1, self.tops.len() - 1);
                format!("{} {n}/{}", t("trang", "page"), self.tops.len() - 1)
            }
            Doc::Text { cut: true, .. } => cut.into(),
            Doc::Sheets(v) if v.get(self.sheet).is_some_and(|s| s.cut) => cut.into(),
            _ => String::new(),
        }
    }

    /// Returns whether another frame is needed to finish the layout.
    pub fn draw(&mut self, g: &mut Gfx, area: R) -> bool {
        self.area = area;
        g.clip(area);
        let more = match &self.doc {
            Doc::Image(_) => false,
            Doc::Text { .. } => self.text(g),
            Doc::Flow { .. } => self.flow(g),
            Doc::Slides { .. } => self.deck(g),
            Doc::Pdf { .. } => self.pdf(g),
            Doc::Sheets(_) => self.grid(g),
        };
        g.unclip();
        if let Some((t, y, h)) = self.bar() {
            g.round(r(t.right() - 9.0, y + 2.0, 6.0, h - 4.0), 3.0, C(0x8A93A3, 0.8));
        }
        more
    }
    /// Sets scale and content size, keeps the scroll position inside, returns the left edge of the content.
    fn fit(&mut self, scale: f32, w: f32, h: f32) -> f32 {
        let a = self.area;
        self.scale = scale;
        self.size = (w * scale, h * scale);
        self.x = self.x.clamp(0.0, (self.size.0 - a.w).max(0.0));
        self.y = self.y.clamp(0.0, (self.size.1 - a.h).max(0.0));
        a.x + ((a.w - self.size.0) / 2.0).max(0.0) - self.x
    }
    /// Blocks or pages in view.
    fn seen(&self, slack: f32) -> std::ops::Range<usize> {
        let (a, b) = ((self.y - slack) / self.scale, (self.y + self.area.h + slack) / self.scale);
        let n = self.tops.len() - 1;
        let from = self.tops.partition_point(|t| *t <= a).saturating_sub(1).min(n);
        from..self.tops.partition_point(|t| *t < b).clamp(from, n)
    }

    fn flow(&mut self, g: &mut Gfx) -> bool {
        let Doc::Flow { w, margin, blocks, images } = &self.doc else { return false };
        let (w, m) = (*w, *margin);
        let start = Instant::now();
        while self.ops.len() < blocks.len() && start.elapsed().as_millis() < 8 {
            let (h, ops) = lay(g, &blocks[self.ops.len()], w - m[0] - m[2]);
            self.tops.push(self.tops[self.tops.len() - 1] + h);
            self.ops.push(ops);
        }
        for i in 0..images.len() {
            self.bmps.entry(i).or_insert_with(|| images[i].as_ref().and_then(|p| g.bitmap(p)));
        }
        let more = self.ops.len() < blocks.len();
        let end = self.tops[self.tops.len() - 1] + m[3];
        let k = (self.area.w / w).min(1.15) * self.zoom;
        let x = self.fit(k, w, end.max(w * 1.2));
        let y = self.area.y - self.y;
        g.fill(r(x, y, self.size.0, self.size.1), C(0xFFFFFF, 1.0));
        g.xf(k, x, y);
        for i in self.seen(0.0) {
            paint(g, &self.ops[i], m[0], self.tops[i], &self.bmps);
        }
        g.xf(1.0, 0.0, 0.0);
        more
    }

    fn deck(&mut self, g: &mut Gfx) -> bool {
        let Doc::Slides { w, h, slides, images } = &self.doc else { return false };
        let (w, h) = (*w, *h);
        let k = (self.area.w / w).min((self.area.h - 24.0) / h).max(0.05) * self.zoom;
        let total = self.tops[slides.len()] - GAP;
        for i in 0..images.len() {
            self.bmps.entry(i).or_insert_with(|| images[i].as_ref().and_then(|p| g.bitmap(p)));
        }
        let x = self.fit(k, w, total);
        let Doc::Slides { slides, .. } = &self.doc else { return false };
        let y = self.area.y - self.y;
        for i in self.seen(0.0) {
            let ops = self.slides.entry(i).or_insert_with(|| slides[i].shapes.iter().flat_map(|s| shape(g, s)).collect());
            let q = r(x, y + self.tops[i] * k, w * k, h * k);
            g.fill(q, C(slides[i].bg, 1.0));
            g.clip(q);
            g.xf(k, x, y);
            paint(g, ops, 0.0, self.tops[i], &self.bmps);
            g.xf(1.0, 0.0, 0.0);
            g.unclip();
        }
        false
    }

    fn pdf(&mut self, g: &mut Gfx) -> bool {
        let Doc::Pdf { pages, .. } = &self.doc else { return false };
        let w = pages.iter().map(|p| p.0).fold(1.0, f32::max);
        let k = (self.area.w / w).min(1.15) * self.zoom;
        let total = self.tops[pages.len()] - GAP;
        let x = self.fit(k, w, total);
        let Doc::Pdf { pages, ask } = &self.doc else { return false };
        let y = self.area.y - self.y;
        let mut want = vec![];
        for i in self.seen(0.0) {
            let p = pages[i];
            let q = r(x + (w - p.0) / 2.0 * k, y + self.tops[i] * k, p.0 * k, p.1 * k);
            g.fill(q, C(0xFFFFFF, 1.0));
            // Rounded up so that small zoom steps reuse the same picture.
            let px = (((q.w * g.dpi / 96.0) as u32).div_ceil(256) * 256).min(4096);
            match self.pages.get(&i) {
                Some((have, b)) => {
                    if let Some(b) = b {
                        g.image(b, q, 1.0);
                    }
                    if *have < px && b.is_some() {
                        want.push((i, px));
                    }
                }
                None => want.push((i, px)),
            }
        }
        let near = self.seen(self.area.h * 2.0);
        self.pages.retain(|i, _| near.contains(i));
        if want != self.asked {
            if !want.is_empty() {
                let _ = ask.send(want.clone());
            }
            self.asked = want;
        }
        false
    }

    fn text(&mut self, g: &mut Gfx) -> bool {
        let Doc::Text { lines, .. } = &self.doc else { return false };
        let cw = g.width("0000000000", 13.0, Wt::Mono) / 10.0;
        let left = 62.0;
        let w = (self.area.w / self.zoom).max(200.0);
        let cols = ((w - left - 24.0) / cw).max(10.0) as usize;
        if self.wrap.0 != cols {
            // Stay on the same line when the width changes.
            let top = (self.y / (LINE * self.scale)) as usize;
            let line = self.wrap.1.get(top).map(|r| r.0);
            self.wrap = (cols, wrap(lines, cols));
            if let Some(l) = line {
                self.y = self.wrap.1.partition_point(|r| r.0 < l) as f32 * LINE * self.zoom;
            }
        }
        let n = self.wrap.1.len();
        let x = self.fit(self.zoom, w, n as f32 * LINE + 32.0);
        let Doc::Text { lines, .. } = &self.doc else { return false };
        g.xf(self.zoom, x, self.area.y - self.y);
        let from = ((self.y / self.zoom - 16.0) / LINE).max(0.0) as usize;
        let to = (from + (self.area.h / self.zoom / LINE) as usize + 3).min(n);
        for i in from.min(n)..to {
            let (l, a, b) = self.wrap.1[i];
            let y = 16.0 + i as f32 * LINE;
            if a == 0 {
                g.text(&(l + 1).to_string(), r(0.0, y, left - 18.0, LINE), 11.5, Wt::Mono, Al::R, C(0x6B7588, 1.0));
            }
            g.text(&lines[l][a..b], r(left, y, w - left, LINE), 13.0, Wt::Mono, Al::L, C(0xDCE1EA, 1.0));
        }
        g.xf(1.0, 0.0, 0.0);
        false
    }

    fn grid(&mut self, g: &mut Gfx) -> bool {
        let k = self.zoom;
        let a = self.area;
        let Doc::Sheets(v) = &self.doc else { return false };
        let Some(s) = v.get(self.sheet) else { return false };
        let (w, h) = (s.xs[s.xs.len() - 1] + HEAD.0 + 40.0, s.ys[s.ys.len() - 1] + HEAD.1 + 40.0);
        self.fit(k, w, h);
        let Doc::Sheets(v) = &self.doc else { return false };
        let s = &v[self.sheet];
        // Cells start after the headers, which do not scroll.
        let (ox, oy) = (a.x + HEAD.0 * k - self.x, a.y + HEAD.1 * k - self.y);
        let body = r(a.x + HEAD.0 * k, a.y + HEAD.1 * k, a.w - HEAD.0 * k, a.h - HEAD.1 * k);
        let span = |v: &[f32], from: f32, len: f32| {
            let n = v.len() - 1;
            let i = v.partition_point(|x| *x <= from).saturating_sub(1).min(n);
            (i as u32, v.partition_point(|x| *x < from + len).min(n) as u32)
        };
        let (c0, c1) = span(&s.xs, self.x / k, body.w / k);
        let (r0, r1) = span(&s.ys, self.y / k, body.h / k);
        g.fill(a, C(0xFFFFFF, 1.0));
        g.clip(body);
        g.xf(k, ox, oy);
        let (right, bottom) = (s.xs[c1 as usize], s.ys[r1 as usize]);
        for c in c0..=c1 {
            g.line(s.xs[c as usize], s.ys[r0 as usize], s.xs[c as usize], bottom, C(GRID, 1.0), 1.0);
        }
        for i in r0..=r1 {
            g.line(s.xs[c0 as usize], s.ys[i as usize], right, s.ys[i as usize], C(GRID, 1.0), 1.0);
        }
        let rect = |a: (u32, u32), b: (u32, u32)| {
            let at = |v: &[f32], i: u32| v[(i as usize).min(v.len() - 1)];
            r(at(&s.xs, a.1), at(&s.ys, a.0), at(&s.xs, b.1 + 1) - at(&s.xs, a.1), at(&s.ys, b.0 + 1) - at(&s.ys, a.0))
        };
        let merges: Vec<_> = s.merges.iter().filter(|m| m.0 < r1 && m.2 >= r0 && m.1 < c1 && m.3 >= c0).collect();
        let inside = |k: (u32, u32)| merges.iter().any(|m| (m.0..=m.2).contains(&k.0) && (m.1..=m.3).contains(&k.1));
        let mut list: Vec<(R, &Cell, u32, u32)> = vec![];
        for m in &merges {
            let q = rect((m.0, m.1), (m.2, m.3));
            g.fill(q, C(0xFFFFFF, 1.0));
            g.stroke(q, 0.0, C(GRID, 1.0), 1.0);
            list.extend(s.cells.get(&(m.0, m.1)).map(|c| (q, c, m.0, m.3)));
        }
        for i in r0..r1 {
            for (key, c) in s.cells.range((i, c0.saturating_sub(8))..(i, c1)) {
                if merges.is_empty() || !inside(*key) {
                    list.push((rect(*key, *key), c, key.0, key.1));
                }
            }
        }
        for (q, c, ..) in &list {
            if q.w <= 0.0 || q.h <= 0.0 {
                continue;
            }
            if let Some(f) = c.fill {
                g.fill(*q, C(f, 1.0));
            }
            if c.border {
                g.stroke(r(q.x - 0.5, q.y - 0.5, q.w + 1.0, q.h + 1.0), 0.0, C(0x7D8694, 1.0), 1.0);
            }
        }
        for (q, c, row, col) in list {
            if c.text.is_empty() || q.w <= 0.0 || q.h <= 0.0 {
                continue;
            }
            let (al, wt) = (c.al.unwrap_or(Al::L), if c.bold { Wt::Bold } else { Wt::Normal });
            let ink = C(c.color.unwrap_or(INK), 1.0);
            // Cell text uses a slightly larger face than Excel's Calibri, so make it a little smaller.
            let size = c.size * 0.9;
            let mut t = r(q.x + 4.0, q.y, (q.w - 8.0).max(1.0), q.h);
            if c.wrap || c.text.contains('\n') {
                g.clip(q);
                g.para(&c.text, r(t.x, t.y + 1.0, t.w, t.h), size, wt, al, ink);
                g.unclip();
                continue;
            }
            if al == Al::L {
                // Long text runs over the empty cells to its right.
                let mut n = col + 1;
                while n < col + 12 && (n as usize) < s.xs.len() - 1 && s.cells.get(&(row, n)).is_none_or(|c| c.text.is_empty()) && !inside((row, n)) {
                    t.w += s.xs[n as usize + 1] - s.xs[n as usize];
                    n += 1;
                }
            }
            g.text(&c.text, t, size, wt, al, ink);
        }
        g.xf(1.0, 0.0, 0.0);
        g.unclip();
        // Headers.
        let (bg, line, ink) = (C(0xEEF1F5, 1.0), C(0xC3CAD4, 1.0), C(0x596375, 1.0));
        g.fill(r(a.x, a.y, a.w, HEAD.1 * k), bg);
        g.fill(r(a.x, a.y, HEAD.0 * k, a.h), bg);
        g.clip(r(body.x, a.y, body.w, HEAD.1 * k));
        g.xf(k, ox, a.y);
        for c in c0..c1 {
            let q = r(s.xs[c as usize], 0.0, s.xs[c as usize + 1] - s.xs[c as usize], HEAD.1);
            g.text(&column(c), q, 11.5, Wt::Normal, Al::C, ink);
            g.line(q.right(), 0.0, q.right(), HEAD.1, line, 1.0);
        }
        g.xf(1.0, 0.0, 0.0);
        g.unclip();
        g.clip(r(a.x, body.y, HEAD.0 * k, body.h));
        g.xf(k, a.x, oy);
        for i in r0..r1 {
            let q = r(0.0, s.ys[i as usize], HEAD.0, s.ys[i as usize + 1] - s.ys[i as usize]);
            if q.h > 0.0 {
                g.text(&(i + 1).to_string(), q, 11.5, Wt::Normal, Al::C, ink);
                g.line(0.0, q.bottom(), HEAD.0, q.bottom(), line, 1.0);
            }
        }
        g.xf(1.0, 0.0, 0.0);
        g.unclip();
        g.line(body.x, a.y, body.x, a.bottom(), line, 1.0);
        g.line(a.x, body.y, a.right(), body.y, line, 1.0);
        false
    }
}

fn column(mut c: u32) -> String {
    let mut s = vec![];
    loop {
        s.insert(0, b'A' + (c % 26) as u8);
        if c < 26 {
            return String::from_utf8(s).unwrap_or_default();
        }
        c = c / 26 - 1;
    }
}

/// Splits lines into rows of at most `cols` characters, at spaces where possible.
fn wrap(lines: &[String], cols: usize) -> Vec<(usize, usize, usize)> {
    let mut v = vec![];
    for (i, l) in lines.iter().enumerate() {
        let mut a = 0;
        while let Some((n, _)) = l[a..].char_indices().nth(cols) {
            let cut = l[a..a + n].rfind(' ').filter(|p| *p > n / 2).map_or(n, |p| p + 1);
            v.push((i, a, a + cut));
            a += cut;
        }
        v.push((i, a, l.len()));
    }
    v
}

fn paint(g: &mut Gfx, ops: &[Op], x: f32, y: f32, bmps: &HashMap<usize, Option<ID2D1Bitmap>>) {
    let at = |q: &R| r(q.x + x, q.y + y, q.w, q.h);
    let rad = |q: &R| q.w.min(q.h) * 0.14;
    for o in ops {
        match o {
            Op::Text(l, tx, ty, c) => g.put(l, x + tx, y + ty, C(*c, 1.0)),
            Op::Fill(q, c, Form::Ellipse) => g.ellipse(at(q), C(*c, 1.0), None),
            Op::Fill(q, c, Form::Round) => g.round(at(q), rad(q), C(*c, 1.0)),
            Op::Fill(q, c, _) => g.fill(at(q), C(*c, 1.0)),
            Op::Stroke(q, c, w, Form::Ellipse) => g.ellipse(at(q), C(*c, 1.0), Some(*w)),
            Op::Stroke(q, c, w, f) => g.stroke(at(q), if *f == Form::Round { rad(q) } else { 0.0 }, C(*c, 1.0), *w),
            Op::Line(a, b, c, d, col, w) => g.line(a + x, b + y, c + x, d + y, C(*col, 1.0), *w),
            Op::Img(q, i, crop) => match bmps.get(i) {
                Some(Some(b)) => g.image_part(b, at(q), *crop),
                _ => g.fill(at(q), C(0xE4E8EE, 1.0)),
            },
        }
    }
}

fn lay(g: &mut Gfx, b: &Block, w: f32) -> (f32, Vec<Op>) {
    match b {
        Block::Para(p) => para(g, p, w),
        Block::Table(t) => table(g, t, w, 6.0),
        Block::Image(i, iw, ih, al) => {
            let k = (w / iw).min(1.0);
            let x = match al {
                Al::L => 0.0,
                Al::C => (w - iw * k) / 2.0,
                Al::R => w - iw * k,
            };
            (ih * k + 6.0, vec![Op::Img(r(x, 0.0, iw * k, ih * k), *i, [0.0; 4])])
        }
        Block::PageBreak => (48.0, vec![Op::Line(-60.0, 24.0, w + 60.0, 24.0, 0xD5DAE2, 1.0)]),
    }
}
fn stack(g: &mut Gfx, v: &[Block], w: f32) -> (f32, Vec<Op>) {
    let (mut y, mut ops) = (0.0, vec![]);
    for b in v {
        let (h, o) = lay(g, b, w);
        ops.extend(o.into_iter().map(|o| o.shift(0.0, y)));
        y += h;
    }
    (y, ops)
}

fn para(g: &mut Gfx, p: &Para, w: f32) -> (f32, Vec<Op>) {
    let mut ops = vec![];
    let head = p.runs.first().cloned().unwrap_or_default();
    let mut runs = std::borrow::Cow::Borrowed(&p.runs);
    let mut x = p.left;
    if !p.bullet.is_empty() {
        let b = Run { text: p.bullet.clone(), under: false, ..head.clone() };
        let at = (p.left + p.first).max(0.0);
        if let Some((l, bw, _)) = g.rich(&[b], 1000.0, Al::L, p.line) {
            ops.push(Op::Text(l, at, p.before, head.color.unwrap_or(INK)));
            x = p.left.max(at + bw + 5.0);
        }
    } else if p.first < 0.0 {
        x = (p.left + p.first).max(0.0);
    } else if p.first > 0.0 && head.size > 0.0 {
        // DirectWrite has no first line indent; em spaces come close.
        let n = (p.first / head.size).round() as usize;
        runs.to_mut().insert(0, Run { text: "\u{2003}".repeat(n.min(40)), under: false, strike: false, ..head });
    }
    let Some((l, _, h)) = g.rich(&runs, (w - x - p.right).max(20.0), p.al, p.line) else { return (0.0, ops) };
    ops.push(Op::Text(l, x, p.before, INK));
    (p.before + h + p.after, ops)
}

fn table(g: &mut Gfx, t: &Table, w: f32, pad: f32) -> (f32, Vec<Op>) {
    let sum: f32 = t.cols.iter().sum();
    let k = if sum > w * 1.02 && sum > 0.0 { w / sum } else { 1.0 };
    let (mut y, mut ops) = (0.0, vec![]);
    let mut lines = vec![];
    for (i, row) in t.rows.iter().enumerate() {
        let (mut x, mut col, mut h) = (0.0, 0, t.heights.get(i).copied().unwrap_or(0.0));
        let mut done = vec![];
        for c in row {
            let cw = t.cols.iter().skip(col).take(c.span).sum::<f32>() * k;
            if !c.joined {
                let (ch, o) = stack(g, &c.blocks, (cw - 2.0 * pad).max(12.0));
                h = h.max(ch + 4.0);
                done.push((x, o));
            }
            col += c.span;
            x += cw;
        }
        let h = h.max(8.0);
        let mut x = 0.0;
        let mut col = 0;
        for c in row {
            let cw = t.cols.iter().skip(col).take(c.span).sum::<f32>() * k;
            if let Some(f) = c.fill {
                ops.push(Op::Fill(r(x, y, cw, h), f, Form::Rect));
            }
            if t.border {
                let mut l = |a, b, c, d| lines.push(Op::Line(a, b, c, d, 0x8D96A5, 1.0));
                if !c.joined {
                    l(x, y, x + cw, y);
                }
                l(x, y, x, y + h);
                l(x + cw, y, x + cw, y + h);
                if i + 1 == t.rows.len() {
                    l(x, y + h, x + cw, y + h);
                }
            }
            col += c.span;
            x += cw;
        }
        for (x, o) in done {
            ops.extend(o.into_iter().map(|o| o.shift(x + pad, y + 2.0)));
        }
        y += h;
    }
    ops.extend(lines);
    (y, ops)
}

fn shape(g: &mut Gfx, s: &Shape) -> Vec<Op> {
    let (q, mut ops) = (s.q, vec![]);
    if s.form == Form::Line {
        let (a, b) = if s.flip { (q.bottom(), q.y) } else { (q.y, q.bottom()) };
        let (c, w) = s.line.unwrap_or((INK, 1.0));
        return vec![Op::Line(q.x, a, q.right(), b, c, w)];
    }
    ops.extend(s.fill.map(|f| Op::Fill(q, f, s.form)));
    ops.extend(s.image.map(|i| Op::Img(q, i, s.crop)));
    ops.extend(s.line.map(|(c, w)| Op::Stroke(q, c, w, s.form)));
    if let Some(t) = &s.table {
        ops.extend(table(g, t, q.w, 9.0).1.into_iter().map(|o| o.shift(q.x, q.y)));
    }
    if s.paras.iter().any(|p| p.runs.iter().any(|r| !r.text.is_empty())) {
        let (mut h, mut body) = (0.0, vec![]);
        for p in &s.paras {
            let (ph, o) = para(g, p, (q.w - s.inset[0] - s.inset[2]).max(20.0));
            body.extend(o.into_iter().map(|o| o.shift(0.0, h)));
            h += ph;
        }
        let y = match s.anchor {
            0 => q.y + s.inset[1],
            1 => q.y + (q.h - h) / 2.0,
            _ => q.bottom() - s.inset[3] - h,
        };
        ops.extend(body.into_iter().map(|o| o.shift(q.x + s.inset[0], y)));
    }
    ops
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wraps_and_names() {
        let v = wrap(&["một hai ba".into(), String::new()], 6);
        assert_eq!(v.len(), 3);
        assert_eq!(v[2], (1, 0, 0));
        assert_eq!((column(0), column(25), column(26), column(701), column(702)), ("A".into(), "Z".into(), "AA".into(), "ZZ".into(), "AAA".into()));
    }
}
