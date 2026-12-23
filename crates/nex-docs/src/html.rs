//! A document as one self-contained web page, for platforms that show previews in a web view.
//! Everything from the file is escaped, and the page has no scripts and no outside references.
use crate::*;
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use std::fmt::Write as _;

/// A phone cannot scroll through as many rows as a PC.
const ROWS: u32 = 3000;
const LINES: usize = 20_000;

fn esc(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\u{B}' | '\u{C}' => out.push('\n'),
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
}
fn al(a: Al) -> &'static str {
    match a {
        Al::L => "left",
        Al::C => "center",
        Al::R => "right",
    }
}

struct Page<'a> {
    o: String,
    images: &'a [Option<Pixels>],
    /// Pictures already written as a style rule, so that repeated ones are stored once.
    css: String,
    seen: Vec<bool>,
}

impl Page<'_> {
    fn image(&mut self, i: usize) -> Option<usize> {
        let px = self.images.get(i)?.as_ref()?;
        if !std::mem::replace(&mut self.seen[i], true) {
            let kind = match px.data.as_slice() {
                [0xFF, 0xD8, ..] => "jpeg",
                [0x89, b'P', ..] => "png",
                [b'G', b'I', b'F', ..] => "gif",
                [b'R', b'I', b'F', b'F', ..] => "webp",
                _ => "bmp",
            };
            let _ = writeln!(self.css, ".i{i}{{background-image:url(data:image/{kind};base64,{})}}", B64.encode(&px.data));
        }
        Some(i)
    }

    fn para(&mut self, p: &Para) {
        let o = &mut self.o;
        let _ = write!(
            o,
            "<p style=\"text-align:{};margin:{:.1}px {:.1}px {:.1}px {:.1}px;text-indent:{:.1}px;line-height:{:.2}\">",
            al(p.al), p.before, p.right, p.after, p.left, p.first, p.line * 1.22
        );
        if !p.bullet.is_empty() {
            let w = (-p.first).max(12.0);
            let size = p.runs.first().map_or(14.0, |r| r.size);
            let _ = write!(o, "<span class=b style=\"min-width:{w:.1}px;font-size:{size:.1}px\">");
            esc(&p.bullet, o);
            o.push_str("</span>");
        }
        for r in &p.runs {
            let _ = write!(o, "<span style=\"font-size:{:.1}px", r.size);
            if r.bold {
                o.push_str(";font-weight:700");
            }
            if r.italic {
                o.push_str(";font-style:italic");
            }
            if r.under || r.strike {
                let _ = write!(o, ";text-decoration:{}{}", if r.under { "underline " } else { "" }, if r.strike { "line-through" } else { "" });
            }
            if let Some(c) = r.color {
                let _ = write!(o, ";color:#{c:06x}");
            }
            if let Some(f) = r.font.as_deref().filter(|f| f.chars().all(|c| c.is_alphanumeric() || " -".contains(c))) {
                let _ = write!(o, ";font-family:'{f}',{}", if f.contains("Courier") || f.contains("Consol") { "monospace" } else { "sans-serif" });
            }
            o.push_str("\">");
            esc(&r.text, o);
            o.push_str("</span>");
        }
        if p.runs.is_empty() {
            o.push_str("&nbsp;");
        }
        o.push_str("</p>");
    }

    fn table(&mut self, t: &Table) {
        let _ = write!(self.o, "<table class=\"{}\" style=\"width:{:.0}px\"><colgroup>", if t.border { "t g" } else { "t" }, t.cols.iter().sum::<f32>());
        for w in &t.cols {
            let _ = write!(self.o, "<col style=\"width:{w:.0}px\">");
        }
        self.o.push_str("</colgroup>");
        for (y, row) in t.rows.iter().enumerate() {
            let _ = write!(self.o, "<tr style=\"height:{:.0}px\">", t.heights.get(y).copied().unwrap_or(0.0));
            let mut x = 0;
            for c in row {
                let span = c.span.max(1);
                let col = x;
                x += span;
                if c.joined {
                    continue;
                }
                // Cells below that continue this one.
                let down = t.rows[y + 1..].iter().take_while(|r| {
                    let mut at = 0;
                    r.iter().find(|c| { let hit = at == col; at += c.span.max(1); hit }).is_some_and(|c| c.joined)
                });
                let _ = write!(self.o, "<td colspan={span} rowspan={}", down.count() + 1);
                if let Some(f) = c.fill {
                    let _ = write!(self.o, " style=\"background:#{f:06x}\"");
                }
                self.o.push('>');
                self.blocks(&c.blocks);
                self.o.push_str("</td>");
            }
            self.o.push_str("</tr>");
        }
        self.o.push_str("</table>");
    }

    fn blocks(&mut self, v: &[Block]) {
        for b in v {
            match b {
                Block::Para(p) => self.para(p),
                Block::Table(t) => self.table(t),
                Block::Image(i, w, h, a) => {
                    if let Some(i) = self.image(*i) {
                        let _ = write!(self.o, "<div style=\"text-align:{}\"><i class=\"m i{i}\" style=\"width:{w:.0}px\"><b style=\"display:block;padding-top:{:.2}%\"></b></i></div>", al(*a), h / w.max(1.0) * 100.0);
                    }
                }
                Block::PageBreak => self.o.push_str("<hr>"),
            }
        }
    }

    fn shape(&mut self, s: &Shape) {
        let q = s.q;
        let fill = s.fill.map(|c| format!("#{c:06x}"));
        if s.form == Form::Line {
            let (c, w) = s.line.unwrap_or((0, 1.0));
            let (y1, y2) = if s.flip { (q.h, 0.0) } else { (0.0, q.h) };
            let _ = write!(
                self.o,
                "<svg class=s style=\"left:{:.1}px;top:{:.1}px;width:{:.1}px;height:{:.1}px;overflow:visible\"><line x1=0 y1={y1:.1} x2={:.1} y2={y2:.1} stroke=\"#{c:06x}\" stroke-width={w:.1} /></svg>",
                q.x, q.y, q.w.max(1.0), q.h.max(1.0), q.w
            );
            return;
        }
        let _ = write!(self.o, "<div class=s style=\"left:{:.1}px;top:{:.1}px;width:{:.1}px;height:{:.1}px", q.x, q.y, q.w, q.h);
        match s.form {
            Form::Round => {
                let _ = write!(self.o, ";border-radius:{:.1}px", q.w.min(q.h) * 0.12);
            }
            Form::Ellipse => self.o.push_str(";border-radius:50%"),
            _ => {}
        }
        if let Some(c) = fill {
            let _ = write!(self.o, ";background-color:{c}");
        }
        if let Some((c, w)) = s.line {
            let _ = write!(self.o, ";box-shadow:inset 0 0 0 {:.1}px #{c:06x}", w.max(0.75));
        }
        self.o.push_str("\">");
        if let Some(i) = s.image.and_then(|i| self.image(i)) {
            let [l, t, r, b] = s.crop;
            let (kw, kh) = ((1.0 - l - r).max(0.01), (1.0 - t - b).max(0.01));
            let _ = write!(
                self.o,
                "<div class=k><i class=\"m i{i}\" style=\"position:absolute;left:{:.2}%;top:{:.2}%;width:{:.2}%;height:{:.2}%\"></i></div>",
                -l / kw * 100.0, -t / kh * 100.0, 100.0 / kw, 100.0 / kh
            );
        }
        if let Some(t) = &s.table {
            self.table(t);
        }
        if !s.paras.is_empty() {
            let [l, t, r, b] = s.inset;
            let at = ["flex-start", "center", "flex-end"][s.anchor.min(2) as usize];
            let _ = write!(self.o, "<div class=x style=\"justify-content:{at};padding:{t:.1}px {r:.1}px {b:.1}px {l:.1}px\">");
            for p in &s.paras {
                self.para(p);
            }
            self.o.push_str("</div>");
        }
        self.o.push_str("</div>");
    }
}

fn sheet(o: &mut String, s: &Sheet) -> bool {
    let rows = (s.ys.len().saturating_sub(1) as u32).min(ROWS);
    let cols = s.xs.len().saturating_sub(1) as u32;
    let _ = write!(o, "<table class=e style=\"width:{:.0}px\"><colgroup><col style=\"width:44px\">", s.xs.last().copied().unwrap_or(0.0) + 44.0);
    for c in 0..cols as usize {
        let _ = write!(o, "<col style=\"width:{:.0}px\">", s.xs[c + 1] - s.xs[c]);
    }
    o.push_str("</colgroup><tr><th></th>");
    for c in 0..cols {
        let (mut n, mut name) = (c + 1, String::new());
        while n > 0 {
            name.insert(0, (b'A' + ((n - 1) % 26) as u8) as char);
            n = (n - 1) / 26;
        }
        let _ = write!(o, "<th>{name}</th>");
    }
    o.push_str("</tr>");
    let mut hidden = std::collections::HashSet::new();
    let mut spans = BTreeMap::new();
    for &(r0, c0, r1, c1) in &s.merges {
        let (r1, c1) = (r1.min(rows.saturating_sub(1)), c1.min(cols.saturating_sub(1)));
        if r0 > r1 || c0 > c1 || (r1 - r0) as u64 * (c1 - c0) as u64 > 100_000 {
            continue;
        }
        spans.insert((r0, c0), (r1 - r0 + 1, c1 - c0 + 1));
        hidden.extend((r0..=r1).flat_map(|r| (c0..=c1).map(move |c| (r, c))).filter(|k| *k != (r0, c0)));
    }
    for r in 0..rows {
        let _ = write!(o, "<tr style=\"height:{:.0}px\"><th>{}</th>", s.ys[r as usize + 1] - s.ys[r as usize], r + 1);
        for c in 0..cols {
            if hidden.contains(&(r, c)) {
                continue;
            }
            o.push_str("<td");
            if let Some((h, w)) = spans.get(&(r, c)) {
                let _ = write!(o, " rowspan={h} colspan={w}");
            }
            if let Some(x) = s.cells.get(&(r, c)) {
                let _ = write!(o, " style=\"font-size:{:.1}px", if x.size > 0.0 { x.size } else { 13.0 });
                if let Some(a) = x.al {
                    let _ = write!(o, ";text-align:{}", al(a));
                }
                for (on, css) in [(x.bold, ";font-weight:700"), (x.italic, ";font-style:italic"), (x.wrap, ";white-space:pre-wrap"), (x.border, ";border-color:#8a94a6")] {
                    if on {
                        o.push_str(css);
                    }
                }
                if let Some(f) = x.color {
                    let _ = write!(o, ";color:#{f:06x}");
                }
                if let Some(f) = x.fill {
                    let _ = write!(o, ";background:#{f:06x}");
                }
                o.push_str("\">");
                esc(&x.text, o);
            } else {
                o.push('>');
            }
            o.push_str("</td>");
        }
        o.push_str("</tr>");
    }
    o.push_str("</table>");
    s.cut || s.ys.len() as u32 - 1 > rows
}

/// Older phones have older web views: no `inset` and no `aspect-ratio`. Only the column names of a sheet stay in view:
/// every fixed cell is a layer of its own, and one per row makes a weak phone wait for many seconds.
const CSS: &str = "*{box-sizing:border-box}html{-webkit-text-size-adjust:none}body{margin:0;font:15px/1.4 sans-serif;color:#1b1f27;background:#fff}\
p{white-space:pre-wrap;overflow-wrap:anywhere}.b{display:inline-block;text-indent:0;padding-right:6px}\
table{border-collapse:collapse;table-layout:fixed}td{overflow:hidden;vertical-align:top}.t td{padding:3px 7px}.g td{border:1px solid #9aa3b2}\
.m{display:inline-block;max-width:100%;background-size:100% 100%;background-repeat:no-repeat}\
hr{border:0;border-top:2px dashed #d5dae2;margin:28px 0}\
.s{position:absolute}.k{position:absolute;top:0;right:0;bottom:0;left:0;overflow:hidden}.k .m{max-width:none}.x{position:absolute;top:0;right:0;bottom:0;left:0;display:flex;flex-direction:column}\
.d{position:relative;overflow:hidden;margin:0 0 18px;box-shadow:0 1px 6px #0003}\
.e{font-size:13px}.e td{border:1px solid #dadfe6;padding:1px 5px;white-space:nowrap;vertical-align:middle}\
.e th{background:#f1f4f8;color:#64708a;font-weight:400;border:1px solid #dadfe6}.e tr:first-child th{position:sticky;top:0}\
.c{padding:14px;color:#64708a;text-align:center}\
pre{margin:0;padding:14px;font:13px/1.55 monospace;white-space:pre-wrap;overflow-wrap:anywhere}";

/// One page per spreadsheet tab, otherwise a single page: (tab name, HTML). `cut_note` is shown when the end is missing.
pub fn render(d: &Doc, cut_note: &str) -> Vec<(String, String)> {
    let wrap = |view: &str, css: &str, body: &str, cut: bool| {
        let mut note = String::new();
        if cut {
            note.push_str("<div class=c>");
            esc(cut_note, &mut note);
            note.push_str("</div>");
        }
        format!(
            "<!doctype html><html><head><meta charset=utf-8><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none';img-src data:;style-src 'unsafe-inline'\">\
             <meta name=viewport content=\"width={view}\"><style>{CSS}{css}</style></head><body>{body}{note}</body></html>"
        )
    };
    let page = |images| Page { o: String::new(), images, css: String::new(), seen: vec![false; images.len()] };
    match d {
        Doc::Text { lines, cut } => {
            let mut o = String::from("<pre>");
            for l in lines.iter().take(LINES) {
                esc(l, &mut o);
                o.push('\n');
            }
            o.push_str("</pre>");
            vec![(String::new(), wrap("device-width", "", &o, *cut || lines.len() > LINES))]
        }
        Doc::Flow { w, margin, blocks, images } => {
            let mut p = page(images);
            // Phones are narrow, so the page keeps its text width but loses most of its margin.
            let pad = 28.0;
            let _ = write!(p.o, "<div style=\"padding:{pad}px\">");
            p.blocks(blocks);
            p.o.push_str("</div>");
            let view = (w - margin[0] - margin[2] + 2.0 * pad).max(320.0);
            vec![(String::new(), wrap(&format!("{view:.0}"), &p.css, &p.o, false))]
        }
        Doc::Slides { w, h, slides, images } => {
            let mut p = page(images);
            for s in slides {
                let _ = write!(p.o, "<div class=d style=\"width:{w:.0}px;height:{h:.0}px;background:#{:06x}\">", s.bg);
                for x in &s.shapes {
                    p.shape(x);
                }
                p.o.push_str("</div>");
            }
            vec![(String::new(), wrap(&format!("{w:.0}"), &p.css, &p.o, false))]
        }
        Doc::Sheets(v) => v
            .iter()
            .map(|s| {
                let mut o = String::new();
                let cut = sheet(&mut o, s);
                (s.name.clone(), wrap("device-width", "", &o, cut))
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_contents_cannot_become_markup() {
        let evil = "<script>alert(1)</script>\"'&";
        let run = Run { text: evil.into(), size: 14.0, font: Some("x';}</style><script>".into()), ..Default::default() };
        let blocks = vec![Block::Para(Para { runs: vec![run], bullet: evil.into(), ..Default::default() }), Block::Image(9, 1.0, 1.0, Al::L)];
        let flow = Doc::Flow { w: 800.0, margin: [90.0; 4], blocks, images: vec![] };
        let mut s = Sheet { name: "a".into(), ..Default::default() };
        s.cells.insert((0, 0), Cell { text: evil.into(), ..Default::default() });
        s.merges.push((0, 0, u32::MAX, u32::MAX));
        s.finish(&BTreeMap::new(), &BTreeMap::new(), true);
        for d in [flow, Doc::Sheets(vec![s]), Doc::Text { lines: vec![evil.into()], cut: true }] {
            for (_, h) in render(&d, evil) {
                assert!(!h.contains("<script"), "{h}");
                assert!(h.contains("&lt;script&gt;alert(1)"));
            }
        }
    }
    #[test]
    fn merged_table_cells() {
        let c = |joined| TCell { span: 1, joined, ..Default::default() };
        let t = Table { cols: vec![50.0, 50.0], rows: vec![vec![c(false), c(false)], vec![c(true), c(false)]], heights: vec![20.0; 2], border: true };
        let h = &render(&Doc::Flow { w: 800.0, margin: [90.0; 4], blocks: vec![Block::Table(t)], images: vec![] }, "")[0].1;
        assert_eq!(h.matches("<td").count(), 3);
        assert!(h.contains("rowspan=2"));
    }
}
