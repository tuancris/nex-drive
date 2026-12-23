//! Readers for Word, Excel and PowerPoint files. They cover what matters for a quick look (text, styles, tables, pictures,
//! cell formats, slide layouts), not every feature, and need no Office installation.
use crate::*;
use anyhow::{Context, Result, bail};
use roxmltree::{Document, Node};
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

/// Largest part read from a package, which also stops zip bombs.
const PART_MAX: u64 = 96 << 20;
const DEPTH: usize = 12;
const CELLS_MAX: usize = 300_000;

type N<'a, 'b> = Node<'a, 'b>;
type Rels = HashMap<String, String>;

struct Pkg {
    zip: zip::ZipArchive<BufReader<File>>,
    images: Vec<Option<Pixels>>,
    seen: HashMap<String, usize>,
    decode: Decode,
}
impl Pkg {
    fn open(p: &Path, decode: Decode) -> Result<Pkg> {
        Ok(Pkg { zip: zip::ZipArchive::new(BufReader::new(File::open(p)?))?, images: vec![], seen: HashMap::new(), decode })
    }
    fn bytes(&mut self, name: &str) -> Result<Vec<u8>> {
        let mut b = vec![];
        self.zip.by_name(name)?.take(PART_MAX + 1).read_to_end(&mut b)?;
        if b.len() as u64 > PART_MAX {
            bail!("part too large")
        }
        Ok(b)
    }
    fn xml(&mut self, name: &str) -> Result<String> {
        Ok(to_text(&self.bytes(name)?, false))
    }
    /// Related parts by ID, as full names, and by type under `*type`.
    fn rels(&mut self, part: &str) -> Rels {
        let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
        let mut m = Rels::new();
        let Ok(s) = self.xml(&format!("{dir}/_rels/{file}.rels")) else { return m };
        let Ok(d) = Document::parse(&s) else { return m };
        for n in d.root_element().children().filter(|n| n.is_element() && at(*n, "TargetMode") != Some("External")) {
            let (Some(id), Some(to)) = (at(n, "Id"), at(n, "Target")) else { continue };
            let mut v: Vec<&str> = if to.starts_with('/') { vec![] } else { dir.split('/').collect() };
            for x in to.split('/') {
                match x {
                    ".." => drop(v.pop()),
                    "" | "." => {}
                    x => v.push(x),
                }
            }
            let full = v.join("/");
            if let Some(k) = at(n, "Type").and_then(|t| t.rsplit('/').next()) {
                m.entry(format!("*{k}")).or_insert_with(|| full.clone());
            }
            m.insert(id.into(), full);
        }
        m
    }
    fn image(&mut self, name: &str) -> usize {
        if let Some(i) = self.seen.get(name) {
            return *i;
        }
        // Keep memory in check for files full of photos.
        let px = if self.images.len() < 400 { self.bytes(name).ok().and_then(|b| (self.decode)(&b)) } else { None };
        self.images.push(px);
        self.seen.insert(name.into(), self.images.len() - 1);
        self.images.len() - 1
    }
}

/// Attribute by local name, whatever its namespace.
fn at<'a>(n: N<'a, '_>, k: &str) -> Option<&'a str> {
    n.attributes().find(|a| a.name() == k).map(|a| a.value())
}
fn num(n: N, k: &str) -> Option<f32> {
    at(n, k)?.trim_end_matches("pt").parse().ok().filter(|v: &f32| v.is_finite())
}
fn is(n: N, k: &str) -> bool {
    n.is_element() && n.tag_name().name() == k
}
fn kid<'a, 'b>(n: N<'a, 'b>, k: &str) -> Option<N<'a, 'b>> {
    n.children().find(|c| is(*c, k))
}
fn kids<'a, 'b: 'a>(n: N<'a, 'b>, k: &'a str) -> impl Iterator<Item = N<'a, 'b>> + 'a {
    n.children().filter(move |c| is(*c, k))
}
fn way<'a, 'b>(n: N<'a, 'b>, p: &[&str]) -> Option<N<'a, 'b>> {
    p.iter().try_fold(n, |n, k| kid(n, k))
}
fn find<'a, 'b>(n: N<'a, 'b>, k: &str) -> Option<N<'a, 'b>> {
    n.descendants().find(|c| is(*c, k))
}
fn yes(n: N) -> bool {
    !matches!(at(n, "val"), Some("0" | "false" | "none" | "off"))
}
fn hex(s: &str) -> Option<u32> {
    let s = if s.len() == 8 { s.get(2..)? } else { s };
    (s.len() == 6).then(|| u32::from_str_radix(s, 16).ok())?
}
fn mix(c: u32, f: impl Fn(f32) -> f32) -> u32 {
    let g = |s: u32| (f(((c >> s) & 255) as f32 / 255.0).clamp(0.0, 1.0) * 255.0).round() as u32;
    g(16) << 16 | g(8) << 8 | g(0)
}

/// Colors and fonts of a theme part.
#[derive(Default, Clone)]
struct Palette {
    colors: HashMap<String, u32>,
    major: Option<String>,
    minor: Option<String>,
}
impl Palette {
    fn read(p: &mut Pkg, part: Option<&String>) -> Palette {
        let mut t = Palette::default();
        let Some(s) = part.and_then(|n| p.xml(n).ok()) else { return t };
        let Ok(d) = Document::parse(&s) else { return t };
        if let Some(c) = find(d.root_element(), "clrScheme") {
            for n in c.children().filter(|n| n.is_element()) {
                let v = n.first_element_child().and_then(|v| hex(at(v, "lastClr").or(at(v, "val"))?));
                if let Some(v) = v {
                    t.colors.insert(n.tag_name().name().into(), v);
                }
            }
        }
        let font = |k| {
            let f = at(way(find(d.root_element(), k)?, &["latin"])?, "typeface")?;
            (!f.is_empty()).then(|| f.to_string())
        };
        (t.major, t.minor) = (font("majorFont"), font("minorFont"));
        t
    }
}

// ---- Word ----

#[derive(Clone, Default)]
struct RStyle {
    bold: Option<bool>,
    italic: Option<bool>,
    under: Option<bool>,
    strike: Option<bool>,
    caps: Option<bool>,
    hide: Option<bool>,
    size: Option<f32>,
    color: Option<u32>,
    font: Option<String>,
}
#[derive(Clone, Default)]
struct PStyle {
    al: Option<Al>,
    left: Option<f32>,
    right: Option<f32>,
    first: Option<f32>,
    before: Option<f32>,
    after: Option<f32>,
    line: Option<f32>,
    num: Option<String>,
    lvl: Option<usize>,
}
macro_rules! over {
    ($a:ident, $b:ident, $($f:ident),*) => { $(if $b.$f.is_some() { $a.$f = $b.$f.clone(); })* };
}
impl RStyle {
    fn put(&mut self, o: &RStyle) {
        over!(self, o, bold, italic, under, strike, caps, hide, size, color, font);
    }
    fn run(&self, text: String) -> Run {
        Run {
            text: if self.caps == Some(true) { text.to_uppercase() } else { text },
            size: self.size.unwrap_or(10.0) * 96.0 / 72.0,
            bold: self.bold == Some(true),
            italic: self.italic == Some(true),
            under: self.under == Some(true),
            strike: self.strike == Some(true),
            color: self.color,
            font: self.font.clone(),
        }
    }
}
impl PStyle {
    fn put(&mut self, o: &PStyle) {
        over!(self, o, al, left, right, first, before, after, line, num, lvl);
    }
}
#[derive(Clone, Default)]
struct Style {
    base: Option<String>,
    r: RStyle,
    p: PStyle,
    border: Option<bool>,
}
struct Level {
    fmt: String,
    text: String,
    start: u32,
    p: PStyle,
}

const TWIP: f32 = 96.0 / 1440.0;
const EMU: f32 = 96.0 / 914_400.0;

struct Word {
    pkg: Pkg,
    rels: Rels,
    pal: Palette,
    base: Style,
    styles: HashMap<String, Style>,
    normal: String,
    lists: HashMap<String, HashMap<usize, Level>>,
    counts: HashMap<(String, usize), u32>,
}

fn rpr(n: N, pal: &Palette) -> RStyle {
    let flag = |k| kid(n, k).map(yes);
    RStyle {
        bold: flag("b"),
        italic: flag("i"),
        under: flag("u"),
        strike: flag("strike"),
        caps: flag("caps"),
        hide: flag("vanish"),
        size: kid(n, "sz").and_then(|s| num(s, "val")).map(|v| (v / 2.0).clamp(1.0, 400.0)),
        color: kid(n, "color").and_then(|c| hex(at(c, "val")?)),
        font: kid(n, "rFonts").and_then(|f| match at(f, "asciiTheme") {
            Some(t) if t.starts_with("major") => pal.major.clone(),
            Some(_) => pal.minor.clone(),
            None => at(f, "ascii").map(Into::into),
        }),
    }
}
fn ppr(n: N) -> PStyle {
    let tw = |k: &str, ks: &[&str]| kid(n, k).and_then(|x| ks.iter().find_map(|a| num(x, a))).map(|v| v * TWIP);
    let line = kid(n, "spacing").and_then(|s| {
        let v = num(s, "line")?;
        matches!(at(s, "lineRule"), None | Some("auto")).then_some((v / 240.0).clamp(0.7, 4.0))
    });
    PStyle {
        al: kid(n, "jc").and_then(|j| at(j, "val")).map(|v| match v {
            "center" => Al::C,
            "right" | "end" => Al::R,
            _ => Al::L,
        }),
        left: tw("ind", &["left", "start"]),
        right: tw("ind", &["right", "end"]),
        first: tw("ind", &["hanging"]).map(|v| -v).or(tw("ind", &["firstLine"])),
        before: tw("spacing", &["before"]),
        after: tw("spacing", &["after"]),
        line,
        num: way(n, &["numPr", "numId"]).and_then(|x| at(x, "val")).map(Into::into),
        lvl: way(n, &["numPr", "ilvl"]).and_then(|x| at(x, "val")).and_then(|v| v.parse().ok()),
    }
}
fn borders(n: Option<N>) -> Option<bool> {
    n.map(|n| n.children().any(|b| b.is_element() && !matches!(at(b, "val"), None | Some("nil" | "none"))))
}

pub fn docx(p: &Path, decode: Decode) -> Result<Doc> {
    let mut pkg = Pkg::open(p, decode)?;
    let main = pkg.rels("").remove("*officeDocument").unwrap_or("word/document.xml".into());
    let rels = pkg.rels(&main);
    let pal = Palette::read(&mut pkg, rels.get("*theme"));
    let mut w = Word {
        pkg,
        rels,
        pal,
        base: Style::default(),
        styles: HashMap::new(),
        normal: String::new(),
        lists: HashMap::new(),
        counts: HashMap::new(),
    };
    w.read_styles();
    w.read_lists();
    let s = w.pkg.xml(&main)?;
    let d = Document::parse(&s)?;
    let body = kid(d.root_element(), "body").context("no body")?;
    let mut blocks = vec![];
    w.blocks(body, &mut blocks, 0, None);
    let sect = body.children().rfind(|n| is(*n, "sectPr")).or_else(|| find(body, "sectPr"));
    let page = |a: &str, k: &str, or: f32| sect.and_then(|s| num(kid(s, a)?, k)).map_or(or, |v| v.abs() * TWIP);
    let width = page("pgSz", "w", 816.0).clamp(300.0, 3000.0);
    let m = |k| page("pgMar", k, 96.0).clamp(20.0, width / 3.0);
    let margin = [m("left"), m("top"), m("right"), m("bottom")];
    let blocks = blocks.into_iter().flat_map(split).collect();
    Ok(Doc::Flow { w: width, margin, blocks, images: w.pkg.images })
}

/// Long tables become several short ones, so that only the visible part has to be laid out.
fn split(b: Block) -> Vec<Block> {
    let Block::Table(t) = b else { return vec![b] };
    let mut out: Vec<Block> = vec![];
    let mut part = Table { cols: t.cols.clone(), border: t.border, ..Default::default() };
    for (row, h) in t.rows.into_iter().zip(t.heights) {
        if part.rows.len() >= 12 && !row.iter().any(|c| c.joined) {
            let next = Table { cols: t.cols.clone(), border: t.border, ..Default::default() };
            out.push(Block::Table(std::mem::replace(&mut part, next)));
        }
        part.rows.push(row);
        part.heights.push(h);
    }
    out.push(Block::Table(part));
    out
}

impl Word {
    fn read_styles(&mut self) {
        let Some(s) = self.rels.get("*styles").cloned().and_then(|n| self.pkg.xml(&n).ok()) else { return };
        let Ok(d) = Document::parse(&s) else { return };
        let root = d.root_element();
        if let Some(n) = way(root, &["docDefaults", "rPrDefault", "rPr"]) {
            self.base.r = rpr(n, &self.pal);
        }
        if let Some(n) = way(root, &["docDefaults", "pPrDefault", "pPr"]) {
            self.base.p = ppr(n);
        }
        for n in kids(root, "style") {
            let Some(id) = at(n, "styleId") else { continue };
            if at(n, "type") == Some("paragraph") && at(n, "default").is_some_and(|v| v != "0") {
                self.normal = id.into();
            }
            let st = Style {
                base: kid(n, "basedOn").and_then(|b| at(b, "val")).map(Into::into),
                r: kid(n, "rPr").map(|r| rpr(r, &self.pal)).unwrap_or_default(),
                p: kid(n, "pPr").map(ppr).unwrap_or_default(),
                border: borders(way(n, &["tblPr", "tblBorders"])),
            };
            self.styles.insert(id.into(), st);
        }
    }
    fn read_lists(&mut self) {
        let Some(s) = self.rels.get("*numbering").cloned().and_then(|n| self.pkg.xml(&n).ok()) else { return };
        let Ok(d) = Document::parse(&s) else { return };
        let root = d.root_element();
        for n in kids(root, "num") {
            let (Some(id), Some(a)) = (at(n, "numId"), kid(n, "abstractNumId").and_then(|a| at(a, "val"))) else { continue };
            let Some(abs) = kids(root, "abstractNum").find(|x| at(*x, "abstractNumId") == Some(a)) else { continue };
            let val = |l: N, k: &str| kid(l, k).and_then(|x| at(x, "val")).unwrap_or("").to_string();
            let lv = kids(abs, "lvl").filter_map(|l| {
                let p = kid(l, "pPr").map(ppr).unwrap_or_default();
                let start = val(l, "start").parse().unwrap_or(1);
                Some((at(l, "ilvl")?.parse().ok()?, Level { fmt: val(l, "numFmt"), text: val(l, "lvlText"), start, p }))
            });
            self.lists.insert(id.into(), lv.collect());
        }
    }
    fn style(&self, id: &str) -> Style {
        let (mut chain, mut cur) = (vec![], self.styles.get(id));
        while let Some(s) = cur.filter(|_| chain.len() < DEPTH) {
            chain.push(s);
            cur = s.base.as_ref().and_then(|b| self.styles.get(b));
        }
        let mut o = Style::default();
        for s in chain.iter().rev() {
            o.r.put(&s.r);
            o.p.put(&s.p);
            o.border = s.border.or(o.border);
        }
        o
    }

    fn blocks(&mut self, n: N, out: &mut Vec<Block>, depth: usize, cell: Option<&Style>) {
        if depth > DEPTH {
            return;
        }
        for c in n.children().filter(|c| c.is_element()) {
            match c.tag_name().name() {
                "p" => self.para(c, out, depth, cell),
                "tbl" => self.table(c, out, depth),
                "sdt" => {
                    if let Some(x) = kid(c, "sdtContent") {
                        self.blocks(x, out, depth + 1, cell)
                    }
                }
                "ins" | "customXml" | "smartTag" => self.blocks(c, out, depth + 1, cell),
                _ => {}
            }
        }
    }

    fn para(&mut self, n: N, out: &mut Vec<Block>, depth: usize, cell: Option<&Style>) {
        let pp = kid(n, "pPr");
        let id = pp.and_then(|p| at(kid(p, "pStyle")?, "val")).unwrap_or(&self.normal).to_string();
        let mut st = self.base.clone();
        if let Some(c) = cell {
            st.r.put(&c.r);
            st.p.put(&c.p);
        }
        let s = self.style(&id);
        st.r.put(&s.r);
        let own = pp.map(ppr).unwrap_or_default();
        let mut ps = s.p.clone();
        ps.put(&own);
        let mut bullet = String::new();
        if let Some(list) = ps.num.clone().filter(|v| v != "0") {
            let lvl = ps.lvl.unwrap_or(0);
            bullet = self.bullet(&list, lvl);
            if let Some(l) = self.lists.get(&list).and_then(|l| l.get(&lvl)) {
                st.p.put(&l.p);
            }
            let mut rest = s.p;
            if own.num.is_some() {
                (rest.left, rest.first) = (None, None);
            }
            rest.put(&own);
            ps = rest;
        }
        st.p.put(&ps);
        let p = &st.p;
        let mut base = Para {
            al: p.al.unwrap_or(Al::L),
            left: p.left.unwrap_or(0.0),
            right: p.right.unwrap_or(0.0),
            first: p.first.unwrap_or(0.0),
            before: p.before.unwrap_or(0.0),
            after: p.after.unwrap_or(0.0),
            line: p.line.unwrap_or(1.0),
            bullet,
            runs: vec![],
        };
        if pp.is_some_and(|p| kid(p, "pageBreakBefore").is_some_and(yes)) {
            out.push(Block::PageBreak);
        }
        let from = out.len();
        self.runs(n, &st.r, &mut base, out, depth);
        if !base.runs.is_empty() || !base.bullet.is_empty() || out.len() == from {
            if base.runs.is_empty() {
                // Keeps the height of an empty line.
                let mut r = st.r.clone();
                if let Some(x) = pp.and_then(|p| kid(p, "rPr")) {
                    r.put(&rpr(x, &self.pal));
                }
                base.runs.push(r.run(String::new()));
            }
            out.push(Block::Para(base));
        }
    }

    fn runs(&mut self, n: N, st: &RStyle, cur: &mut Para, out: &mut Vec<Block>, depth: usize) {
        if depth > DEPTH {
            return;
        }
        for c in n.children().filter(|c| c.is_element()) {
            match c.tag_name().name() {
                "r" => {
                    let mut s = st.clone();
                    if let Some(x) = kid(c, "rPr") {
                        if let Some(id) = kid(x, "rStyle").and_then(|v| at(v, "val")) {
                            s.put(&self.style(id).r);
                        }
                        s.put(&rpr(x, &self.pal));
                    }
                    if s.hide != Some(true) {
                        self.run(c, &s, cur, out, depth);
                    }
                }
                "hyperlink" | "ins" | "smartTag" | "fldSimple" | "sdt" | "sdtContent" | "customXml" => self.runs(c, st, cur, out, depth + 1),
                "oMath" | "oMathPara" => {
                    let t: String = c.descendants().filter(|x| is(*x, "t")).filter_map(|x| x.text()).collect();
                    cur.runs.push(st.run(t));
                }
                _ => {}
            }
        }
    }
    fn run(&mut self, n: N, s: &RStyle, cur: &mut Para, out: &mut Vec<Block>, depth: usize) {
        let mut text = String::new();
        for c in n.children().filter(|c| c.is_element()) {
            match c.tag_name().name() {
                "t" => text += c.text().unwrap_or(""),
                "tab" => text.push('\t'),
                "noBreakHyphen" => text.push('-'),
                "cr" => text.push('\n'),
                "br" if at(c, "type") == Some("page") => {
                    if !text.is_empty() {
                        cur.runs.push(s.run(std::mem::take(&mut text)));
                    }
                    self.flush(cur, out);
                    out.push(Block::PageBreak);
                }
                "br" => text.push('\n'),
                "sym" => text.push('•'),
                "drawing" | "pict" | "object" | "AlternateContent" => {
                    if !text.is_empty() {
                        cur.runs.push(s.run(std::mem::take(&mut text)));
                    }
                    let c = kid(c, "Choice").unwrap_or(c);
                    self.picture(c, cur, out);
                    let boxes: Vec<_> = c.descendants().filter(|x| is(*x, "txbxContent")).take(20).collect();
                    for b in boxes {
                        self.flush(cur, out);
                        self.blocks(b, out, depth + 4, None);
                    }
                }
                _ => {}
            }
        }
        if !text.is_empty() {
            cur.runs.push(s.run(text));
        }
    }
    /// Ends the paragraph so far; what follows continues below it.
    fn flush(&mut self, cur: &mut Para, out: &mut Vec<Block>) {
        if !cur.runs.is_empty() {
            let mut p = cur.clone();
            p.after = 0.0;
            out.push(Block::Para(p));
            cur.runs.clear();
            (cur.bullet, cur.before) = (String::new(), 0.0);
        }
    }
    fn picture(&mut self, c: N, cur: &mut Para, out: &mut Vec<Block>) {
        for b in c.descendants().filter(|x| is(*x, "blip") || is(*x, "imagedata")).take(50) {
            let Some(part) = at(b, "embed").or(at(b, "id")).and_then(|i| self.rels.get(i)).cloned() else { continue };
            let i = self.pkg.image(&part);
            let Some(px) = &self.pkg.images[i] else { continue };
            let size = b.ancestors().find(|a| is(*a, "inline") || is(*a, "anchor")).and_then(|a| {
                let e = kid(a, "extent")?;
                Some((num(e, "cx")? * EMU, num(e, "cy")? * EMU))
            });
            let (w, h) = size.filter(|s| s.0 > 0.0 && s.1 > 0.0).unwrap_or((px.w as f32 * 0.75, px.h as f32 * 0.75));
            self.flush(cur, out);
            out.push(Block::Image(i, w, h, cur.al));
        }
    }

    fn bullet(&mut self, list: &str, lvl: usize) -> String {
        let Some(levels) = self.lists.get(list) else { return String::new() };
        let Some(l) = levels.get(&lvl) else { return String::new() };
        let n = self.counts.entry((list.into(), lvl)).and_modify(|n| *n += 1).or_insert(l.start);
        let _ = n;
        self.counts.retain(|k, _| k.0 != list || k.1 <= lvl);
        match l.fmt.as_str() {
            "none" => String::new(),
            // Symbol fonts store bullets as private characters.
            "bullet" => match l.text.chars().next() {
                Some(c @ ('-' | '–' | '+' | '*' | '○' | '■' | '▪' | '➢' | '✓')) => c.into(),
                Some('o') => "◦".into(),
                Some('\u{F0A7}') => "▪".into(),
                Some('\u{F0D8}') => "➢".into(),
                Some('\u{F0FC}') => "✓".into(),
                _ => "•".into(),
            },
            _ => {
                let mut s = l.text.clone();
                for i in 0..=lvl {
                    let Some(x) = levels.get(&i) else { continue };
                    let v = self.counts.get(&(list.to_string(), i)).copied().unwrap_or(x.start);
                    s = s.replace(&format!("%{}", i + 1), &counted(v, &x.fmt));
                }
                s
            }
        }
    }

    fn table(&mut self, n: N, out: &mut Vec<Block>, depth: usize) {
        let pr = kid(n, "tblPr");
        let st = pr.and_then(|p| at(kid(p, "tblStyle")?, "val")).map(|s| self.style(s)).unwrap_or_default();
        let mut t = Table { border: borders(pr.and_then(|p| kid(p, "tblBorders"))).or(st.border).unwrap_or(false), ..Default::default() };
        t.cols = kid(n, "tblGrid").map(|g| kids(g, "gridCol").map(|c| num(c, "w").unwrap_or(1000.0).max(1.0) * TWIP).collect()).unwrap_or_default();
        let rows: Vec<_> = n.children().flat_map(|c| if is(c, "sdt") { kid(c, "sdtContent").map(|x| x.children().collect()).unwrap_or_default() } else { vec![c] }).filter(|c| is(*c, "tr")).collect();
        for r in rows {
            let val = |c: N, k: &str| way(c, &["tcPr", k]).and_then(|x| at(x, "val")).map(str::to_string);
            let mut row = vec![];
            let skip = way(r, &["trPr", "gridBefore"]).and_then(|x| at(x, "val")).and_then(|v| v.parse().ok()).unwrap_or(0);
            if skip > 0 {
                row.push(TCell { span: skip, ..Default::default() });
            }
            for c in kids(r, "tc") {
                let mut x = TCell { span: val(c, "gridSpan").and_then(|v| v.parse().ok()).unwrap_or(1).clamp(1, 200), ..Default::default() };
                x.joined = way(c, &["tcPr", "vMerge"]).is_some_and(|m| at(m, "val") != Some("restart"));
                x.fill = way(c, &["tcPr", "shd"]).and_then(|s| hex(at(s, "fill")?));
                t.border |= borders(way(c, &["tcPr", "tcBorders"])).unwrap_or(false);
                self.blocks(c, &mut x.blocks, depth + 1, Some(&st));
                row.push(x);
            }
            t.heights.push(way(r, &["trPr", "trHeight"]).and_then(|h| num(h, "val")).map_or(0.0, |v| (v * TWIP).clamp(0.0, 2000.0)));
            t.rows.push(row);
        }
        let n = t.rows.iter().map(|r| r.iter().map(|c| c.span).sum::<usize>()).max().unwrap_or(0);
        if n > 0 {
            t.cols.resize(n.max(t.cols.len()), 80.0);
            out.push(Block::Table(t));
        }
    }
}

fn counted(n: u32, fmt: &str) -> String {
    match fmt {
        "lowerLetter" | "upperLetter" => {
            let c = char::from(b'a' + ((n.max(1) - 1) % 26) as u8);
            let s = c.to_string().repeat(((n.max(1) - 1) / 26 + 1).min(5) as usize);
            if fmt == "upperLetter" { s.to_uppercase() } else { s }
        }
        "lowerRoman" | "upperRoman" => {
            let (mut n, mut s) = (n.min(4000), String::new());
            let t = [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")];
            for (v, r) in t {
                while n >= v {
                    s += r;
                    n -= v;
                }
            }
            if fmt == "upperRoman" { s.to_uppercase() } else { s }
        }
        "decimalZero" => format!("{n:02}"),
        _ => n.to_string(),
    }
}

// ---- Excel ----

#[derive(Default, Clone)]
struct Xf {
    fmt: String,
    cell: Cell,
}

/// `BC12` as zero-based (row, column).
fn cell_ref(s: &str) -> Option<(u32, u32)> {
    let n = s.find(|c: char| c.is_ascii_digit())?;
    let c = s[..n].bytes().filter(u8::is_ascii_alphabetic).take(4).fold(0u32, |a, b| a * 26 + (b.to_ascii_uppercase() - 64) as u32);
    Some((s[n..].parse::<u32>().ok()?.checked_sub(1)?, c.checked_sub(1)?))
}

pub fn xlsx(p: &Path) -> Result<Doc> {
    let mut k = Pkg::open(p, |_| None)?;
    let main = k.rels("").remove("*officeDocument").unwrap_or("xl/workbook.xml".into());
    let rels = k.rels(&main);
    let pal = Palette::read(&mut k, rels.get("*theme"));
    let shared: Vec<String> = match rels.get("*sharedStrings").map(|n| k.xml(n)) {
        Some(Ok(s)) => {
            let d = Document::parse(&s)?;
            kids(d.root_element(), "si").map(rich_text).collect()
        }
        _ => vec![],
    };
    let xfs = rels.get("*styles").and_then(|n| k.xml(n).ok()).map(|s| xfs(&s, &pal)).unwrap_or_default();
    let s = k.xml(&main)?;
    let d = Document::parse(&s)?;
    let y1904 = kid(d.root_element(), "workbookPr").and_then(|n| at(n, "date1904")).is_some_and(|v| v != "0" && v != "false");
    let list = kid(d.root_element(), "sheets").context("no sheets")?;
    let mut out = vec![];
    for n in kids(list, "sheet").filter(|n| !at(*n, "state").is_some_and(|s| s != "visible")) {
        let Some(part) = n.attributes().find(|a| a.name() == "id").and_then(|a| rels.get(a.value())) else { continue };
        if !part.contains("worksheets/") {
            continue;
        }
        let s = k.xml(part)?;
        let mut sh = sheet(&s, &shared, &xfs, y1904)?;
        sh.name = at(n, "name").unwrap_or("").into();
        out.push(sh);
    }
    if out.is_empty() {
        bail!("no worksheet")
    }
    Ok(Doc::Sheets(out))
}
fn rich_text(n: N) -> String {
    n.descendants().filter(|x| is(*x, "t") && !x.ancestors().any(|a| is(a, "rPh"))).filter_map(|x| x.text()).collect()
}

fn xfs(s: &str, pal: &Palette) -> Vec<Xf> {
    let Ok(d) = Document::parse(s) else { return vec![] };
    let root = d.root_element();
    let color = |n: N| -> Option<u32> {
        if let Some(c) = at(n, "rgb") {
            return hex(c);
        }
        if let Some(i) = at(n, "indexed").and_then(|v| v.parse::<usize>().ok()) {
            let t = [0, 0xFFFFFF, 0xFF0000, 0xFF00, 0xFF, 0xFFFF00, 0xFF00FF, 0xFFFF];
            return match i {
                0..16 => Some(t[i % 8]),
                22 => Some(0xC0C0C0),
                23 => Some(0x808080),
                _ => None,
            };
        }
        let i = at(n, "theme")?.parse::<usize>().ok()?;
        let name = ["lt1", "dk1", "lt2", "dk2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6", "hlink", "folHlink"].get(i)?;
        let c = *pal.colors.get(*name)?;
        let t = num(n, "tint").unwrap_or(0.0);
        Some(mix(c, |v| if t < 0.0 { v * (1.0 + t) } else { v + (1.0 - v) * t }))
    };
    let list = |a: &str, b: &'static str| -> Vec<N> { kid(root, a).map(|n| n.children().filter(|c| is(*c, b)).collect()).unwrap_or_default() };
    let formats: HashMap<&str, &str> = list("numFmts", "numFmt").iter().filter_map(|n| Some((at(*n, "numFmtId")?, at(*n, "formatCode")?))).collect();
    let (fonts, fills, lines) = (list("fonts", "font"), list("fills", "fill"), list("borders", "border"));
    let get = |n: N, k: &str| at(n, k).and_then(|v| v.parse::<usize>().ok());
    list("cellXfs", "xf")
        .into_iter()
        .map(|x| {
            let id = at(x, "numFmtId").unwrap_or("0");
            let fmt = formats.get(id).copied().unwrap_or(builtin(id)).to_string();
            let mut c = Cell { size: 11.0, ..Default::default() };
            if let Some(f) = get(x, "fontId").and_then(|i| fonts.get(i)) {
                c.bold = kid(*f, "b").is_some_and(yes);
                c.italic = kid(*f, "i").is_some_and(yes);
                c.size = kid(*f, "sz").and_then(|s| num(s, "val")).unwrap_or(11.0).clamp(4.0, 100.0);
                c.color = kid(*f, "color").and_then(color);
            }
            c.size *= 96.0 / 72.0;
            let fill = get(x, "fillId").and_then(|i| fills.get(i)).and_then(|f| kid(*f, "patternFill"));
            c.fill = fill.filter(|f| at(*f, "patternType") != Some("none")).and_then(|f| color(kid(f, "fgColor")?));
            c.border = get(x, "borderId").and_then(|i| lines.get(i)).is_some_and(|b| b.children().any(|s| at(s, "style").is_some_and(|v| v != "none")));
            if let Some(a) = kid(x, "alignment") {
                c.wrap = at(a, "wrapText").is_some_and(|v| v != "0" && v != "false");
                c.al = match at(a, "horizontal") {
                    Some("center" | "centerContinuous") => Some(Al::C),
                    Some("right") => Some(Al::R),
                    Some("left" | "justify") => Some(Al::L),
                    _ => None,
                };
            }
            Xf { fmt, cell: c }
        })
        .collect()
}
fn builtin(id: &str) -> &'static str {
    match id {
        "1" => "0",
        "2" => "0.00",
        "3" | "37" | "38" | "41" | "42" => "#,##0",
        "4" | "39" | "40" | "43" | "44" => "#,##0.00",
        "9" => "0%",
        "10" => "0.00%",
        "11" | "48" => "0.00E+00",
        "14" => "dd/mm/yyyy",
        "15" => "d-mmm-yy",
        "16" => "d-mmm",
        "17" => "mmm-yy",
        "18" => "h:mm AM/PM",
        "19" => "h:mm:ss AM/PM",
        "20" => "h:mm",
        "21" => "h:mm:ss",
        "22" => "dd/mm/yyyy h:mm",
        "45" => "mm:ss",
        "46" => "[h]:mm:ss",
        "47" => "mm:ss.0",
        _ => "General",
    }
}

fn sheet(s: &str, shared: &[String], xfs: &[Xf], y1904: bool) -> Result<Sheet> {
    let d = Document::parse(s)?;
    let root = d.root_element();
    let mut sh = Sheet::default();
    let (mut widths, mut heights) = (BTreeMap::new(), BTreeMap::new());
    let px = |w: f32| (w * 7.0 + 5.0).clamp(0.0, 1200.0);
    let base = kid(root, "sheetFormatPr").and_then(|f| num(f, "defaultColWidth")).map(px);
    if let Some(b) = base {
        widths.extend((0..COLS_MAX).map(|c| (c, b)));
    }
    if let Some(cols) = kid(root, "cols") {
        for c in kids(cols, "col") {
            let (Some(a), Some(b)) = (num(c, "min"), num(c, "max")) else { continue };
            let hide = at(c, "hidden").is_some_and(|v| v != "0" && v != "false");
            let Some(w) = num(c, "width").map(px).or(hide.then_some(0.0)) else { continue };
            for i in a.max(1.0) as u32..=(b as u32).min(COLS_MAX) {
                widths.insert(i - 1, if hide { 0.0 } else { w });
            }
        }
    }
    let mut row = 0;
    for r in kid(root, "sheetData").into_iter().flat_map(|d| d.children().filter(|n| is(*n, "row"))) {
        row = at(r, "r").and_then(|v| v.parse::<u32>().ok()).map_or(row, |v| v.max(1) - 1);
        if row >= ROWS_MAX || sh.cells.len() > CELLS_MAX {
            sh.cut = true;
            break;
        }
        if at(r, "hidden").is_some_and(|v| v != "0" && v != "false") {
            heights.insert(row, 0.0);
        } else if let Some(h) = num(r, "ht") {
            heights.insert(row, (h * 96.0 / 72.0).clamp(0.0, 600.0));
        }
        let mut col = 0;
        for c in kids(r, "c") {
            col = at(c, "r").and_then(cell_ref).map_or(col, |v| v.1);
            if col >= COLS_MAX {
                sh.cut = true;
                break;
            }
            let xf = at(c, "s").and_then(|v| v.parse::<usize>().ok()).and_then(|i| xfs.get(i));
            let mut x = xf.map_or(Cell { size: 14.6, ..Default::default() }, |x| x.cell.clone());
            let v = kid(c, "v").and_then(|v| v.text()).unwrap_or("");
            let mut al = Al::L;
            x.text = match at(c, "t") {
                Some("s") => v.parse::<usize>().ok().and_then(|i| shared.get(i)).cloned().unwrap_or_default(),
                Some("inlineStr") => rich_text(c),
                Some("str") => v.into(),
                Some("b") => {
                    al = Al::C;
                    if v == "1" { "TRUE" } else { "FALSE" }.into()
                }
                Some("e" | "d") => v.into(),
                _ => match v.parse::<f64>() {
                    Ok(n) => {
                        al = Al::R;
                        number(n, xf.map_or("General", |x| &x.fmt), y1904)
                    }
                    Err(_) => v.into(),
                },
            };
            x.al = x.al.or(Some(al));
            if !x.text.is_empty() || x.fill.is_some() || x.border {
                sh.cells.insert((row, col), x);
            }
            col += 1;
        }
        row += 1;
    }
    for m in kid(root, "mergeCells").into_iter().flat_map(|m| m.children()).filter(|m| is(*m, "mergeCell")).take(20_000) {
        let Some((a, b)) = at(m, "ref").and_then(|r| r.split_once(':')) else { continue };
        if let (Some(a), Some(b)) = (cell_ref(a), cell_ref(b))
            && a.0 <= b.0
            && a.1 <= b.1
        {
            sh.merges.push((a.0, a.1, b.0, b.1));
        }
    }
    // Rows without a stored height grow with their font.
    let mut tall: BTreeMap<u32, f32> = BTreeMap::new();
    for ((r, _), c) in &sh.cells {
        if c.size > 15.0 && !heights.contains_key(r) {
            let h = tall.entry(*r).or_default();
            *h = h.max(c.size * 1.4);
        }
    }
    heights.extend(tall);
    sh.finish(&widths, &heights, false);
    Ok(sh)
}

/// Years, months, days, hours, minutes, seconds of an Excel serial date.
fn date(v: f64, y1904: bool) -> (i64, i64, i64, i64, i64, i64) {
    let secs = (v * 86400.0).round() as i64;
    let (mut days, s) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    days += if y1904 { 1462 } else { 0 };
    // Excel believes 1900 was a leap year.
    let z = days - if days < 60 { 25568 } else { 25569 } + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (m <= 2) as i64, m, doy - (153 * mp + 2) / 5 + 1, s / 3600, s / 60 % 60, s % 60)
}

fn general(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e15 {
        return format!("{v:.0}");
    }
    let a = v.abs();
    if !(1e-9..1e15).contains(&a) {
        return format!("{v:.5e}").replace('e', "E");
    }
    let d = (10 - a.log10().floor() as i32).clamp(0, 12) as usize;
    let s = format!("{v:.d$}");
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').into() } else { s }
}

/// Applies an Excel number format.
pub fn number(v: f64, fmt: &str, y1904: bool) -> String {
    if fmt.is_empty() || fmt.eq_ignore_ascii_case("general") || fmt == "@" {
        return general(v);
    }
    let parts: Vec<&str> = fmt.split(';').collect();
    let (part, v) = match parts.len() {
        1 => (parts[0], v),
        _ if v < 0.0 => (parts[1], -v),
        n if n > 2 && v == 0.0 => (parts[2], v),
        _ => (parts[0], v),
    };
    // Literals are kept apart from the characters that carry meaning.
    let mut toks: Vec<(bool, char)> = vec![];
    let mut elapsed = false;
    let mut it = part.chars();
    while let Some(c) = it.next() {
        match c {
            '"' => toks.extend(it.by_ref().take_while(|c| *c != '"').map(|c| (true, c))),
            '\\' => toks.extend(it.next().map(|c| (true, c))),
            '_' => {
                it.next();
                toks.push((true, ' '));
            }
            '*' => drop(it.next()),
            '[' => {
                let s: String = it.by_ref().take_while(|c| *c != ']').collect();
                if let Some(c) = s.strip_prefix('$') {
                    toks.extend(c.split('-').next().unwrap_or("").chars().map(|c| (true, c)));
                } else if matches!(s.to_lowercase().as_str(), "h" | "hh" | "m" | "mm" | "s" | "ss") {
                    elapsed = true;
                    toks.extend(s.to_lowercase().chars().map(|c| (false, c)));
                }
            }
            c => toks.push((false, c)),
        }
    }
    let has = |s: &str| toks.iter().any(|(l, c)| !l && s.contains(c.to_ascii_lowercase()));
    if has("ydhs") || (has("m") && !has("0#")) {
        return stamp(v, &toks, elapsed, y1904);
    }
    if !has("0#?") {
        let s: String = toks.iter().map(|t| t.1).collect();
        return if s.to_lowercase().contains("general") { s.to_lowercase().replace("general", &general(v)) } else { s };
    }
    let slot = |t: &(bool, char)| !t.0 && matches!(t.1, '0' | '#' | '?');
    let (a, b) = (toks.iter().position(slot).unwrap(), toks.iter().rposition(slot).unwrap());
    let core = &toks[a..=b];
    let dot = core.iter().position(|t| *t == (false, '.'));
    let digits = |s: &[(bool, char)], z: bool| s.iter().filter(|t| if z { **t == (false, '0') } else { slot(t) }).count();
    let (max, min) = dot.map_or((0, 0), |d| (digits(&core[d..], false), digits(&core[d..], true)));
    let ints = digits(&core[..dot.unwrap_or(core.len())], true);
    let comma = core.contains(&(false, ','));
    let mut x = v * 100f64.powi(toks.iter().filter(|t| **t == (false, '%')).count() as i32);
    // Commas after the last digit divide by a thousand.
    x /= 1000f64.powi(toks[b + 1..].iter().take_while(|t| **t == (false, ',')).count() as i32);
    if has("e") {
        let d = if max > 0 { 2 } else { 0 };
        return format!("{x:.d$e}").replace('e', "E");
    }
    let mut s = format!("{:.*}", max.min(15), x.abs());
    if max > min && s.contains('.') {
        let keep = s.find('.').unwrap() + 1 + min;
        while s.len() > keep && s.ends_with('0') {
            s.pop();
        }
        s = s.trim_end_matches('.').into();
    }
    let zero = !s.contains(|c: char| ('1'..='9').contains(&c));
    let (i, f) = s.split_once('.').map_or((s.as_str(), None), |(i, f)| (i, Some(f)));
    let mut i = if ints == 0 && i == "0" { String::new() } else { format!("{i:0>ints$}") };
    if comma {
        let n = i.len();
        i = i.chars().enumerate().flat_map(|(k, c)| ((k > 0 && (n - k) % 3 == 0).then_some(',')).into_iter().chain([c])).collect();
    }
    let lit = |t: &[(bool, char)]| t.iter().filter(|t| t.0 || !matches!(t.1, ',' | '?')).map(|t| t.1).collect::<String>();
    let sign = if x < 0.0 && !zero { "-" } else { "" };
    format!("{sign}{}{i}{}{}", lit(&toks[..a]), f.map(|f| format!(".{f}")).unwrap_or_default(), lit(&toks[b + 1..])).trim().into()
}

fn stamp(v: f64, toks: &[(bool, char)], elapsed: bool, y1904: bool) -> String {
    let (y, mo, d, h, mi, s) = date(v, y1904);
    let plain: String = toks.iter().map(|t| if t.0 { '\0' } else { t.1.to_ascii_lowercase() }).collect();
    let half = plain.contains("am/pm") || plain.contains("a/p");
    let names = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let days = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    let (mut out, mut i, mut time) = (String::new(), 0, false);
    let p: Vec<char> = plain.chars().collect();
    while i < toks.len() {
        if toks[i].0 {
            out.push(toks[i].1);
            i += 1;
            continue;
        }
        let c = p[i];
        let n = p[i..].iter().take_while(|x| **x == c).count();
        let two = |v: i64| if n > 1 { format!("{v:02}") } else { v.to_string() };
        let rest: String = p[i..].iter().collect();
        if rest.starts_with("am/pm") || rest.starts_with("a/p") {
            out += if h < 12 { "AM" } else { "PM" };
            i += if rest.starts_with("am") { 5 } else { 3 };
            continue;
        }
        match c {
            'y' => out += &if n > 2 { format!("{y:04}") } else { format!("{:02}", y % 100) },
            'd' if n > 2 => {
                let serial = v.floor() as i64 + if y1904 { 1462 } else { 0 };
                out += days[(serial - 1).rem_euclid(7) as usize]
            }
            'd' => out += &two(d),
            'h' => {
                time = true;
                let h = if elapsed { (v * 24.0 + 1e-9).floor() as i64 } else if half { (h + 11) % 12 + 1 } else { h };
                out += &two(h)
            }
            's' => out += &two(s),
            'm' => {
                let next = p[i + n..].iter().find(|c| c.is_ascii_alphabetic());
                if time || next == Some(&'s') {
                    out += &two(mi)
                } else if n > 2 {
                    out += names[(mo - 1) as usize]
                } else {
                    out += &two(mo)
                }
                time = false;
            }
            '.' if p.get(i + 1) == Some(&'0') => {}
            '0' | '#' | '?' => {}
            c => out.extend(std::iter::repeat_n(c, n)),
        }
        i += n;
    }
    out.trim().into()
}

/// Older and other spreadsheet formats: values only.
pub fn workbook(p: &Path) -> Result<Doc> {
    use calamine::{Data, Reader};
    let mut b = calamine::open_workbook_auto(p)?;
    let mut out = vec![];
    for name in b.sheet_names() {
        let Ok(rg) = b.worksheet_range(&name) else { continue };
        let mut s = Sheet { name, ..Default::default() };
        let (r0, c0) = rg.start().unwrap_or((0, 0));
        for (r, c, v) in rg.used_cells() {
            let (r, c) = (r as u32 + r0, c as u32 + c0);
            if r >= ROWS_MAX || c >= COLS_MAX || s.cells.len() > CELLS_MAX {
                s.cut = true;
                continue;
            }
            let (text, al) = match v {
                Data::Int(i) => (i.to_string(), Al::R),
                Data::Float(f) => (general(*f), Al::R),
                Data::Bool(b) => (b.to_string().to_uppercase(), Al::C),
                Data::DateTime(d) => {
                    let v = d.as_f64();
                    (number(v, if v < 1.0 { "h:mm:ss" } else if v.fract() == 0.0 { "dd/mm/yyyy" } else { "dd/mm/yyyy hh:mm" }, false), Al::R)
                }
                Data::String(s) => (s.clone(), Al::L),
                v => (v.to_string(), Al::L),
            };
            if !text.is_empty() {
                s.cells.insert((r, c), Cell { text, al: Some(al), size: 14.0, ..Default::default() });
            }
        }
        s.finish(&BTreeMap::new(), &BTreeMap::new(), true);
        out.push(s);
    }
    if out.is_empty() {
        bail!("no worksheet")
    }
    Ok(Doc::Sheets(out))
}

// ---- PowerPoint ----

/// Text settings of one outline level.
#[derive(Clone, Default)]
struct Lvl {
    r: RStyle,
    al: Option<Al>,
    left: Option<f32>,
    first: Option<f32>,
    before: Option<f32>,
    after: Option<f32>,
    line: Option<f32>,
    bullet: Option<String>,
}
impl Lvl {
    fn put(&mut self, o: &Lvl) {
        self.r.put(&o.r);
        over!(self, o, al, left, first, before, after, line, bullet);
    }
}
type Levels = Vec<Lvl>;

/// Placeholder on a layout or master.
#[derive(Clone, Default)]
struct Holder {
    kind: String,
    idx: String,
    q: Option<R>,
    levels: Levels,
    anchor: Option<u8>,
}
#[derive(Default)]
struct Master {
    pal: Palette,
    map: HashMap<String, String>,
    title: Levels,
    body: Levels,
    other: Levels,
    /// Layout first, then master.
    holders: Vec<Holder>,
    shapes: Vec<Shape>,
    bg: Option<u32>,
    bg_image: Option<usize>,
}
impl Master {
    fn color(&self, n: N) -> Option<u32> {
        let c = n.children().find(|c| c.is_element() && c.tag_name().name().ends_with("Clr"))?;
        let v = at(c, "val");
        let mut o = match c.tag_name().name() {
            "srgbClr" => hex(v?)?,
            "sysClr" => hex(at(c, "lastClr")?)?,
            "schemeClr" => {
                let k = v?;
                let k = self.map.get(k).map_or(k, |s| s);
                let k = match k {
                    "tx1" => "dk1",
                    "bg1" => "lt1",
                    "tx2" => "dk2",
                    "bg2" => "lt2",
                    k => k,
                };
                *self.pal.colors.get(k)?
            }
            "prstClr" => match v? {
                "white" => 0xFFFFFF,
                "red" => 0xFF0000,
                "blue" => 0xFF,
                "green" => 0x8000,
                "yellow" => 0xFFFF00,
                "gray" | "grey" => 0x808080,
                _ => 0,
            },
            _ => return None,
        };
        for m in c.children().filter(|m| m.is_element()) {
            let k = num(m, "val").unwrap_or(100_000.0) / 100_000.0;
            match m.tag_name().name() {
                "lumMod" | "shade" => o = mix(o, |v| v * k),
                "lumOff" => o = mix(o, |v| v + k),
                "tint" => o = mix(o, |v| v * k + 1.0 - k),
                _ => {}
            }
        }
        Some(o)
    }
    /// Outer `None`: nothing said; inner `None`: explicitly no fill.
    fn fill(&self, n: N) -> Option<Option<u32>> {
        for c in n.children().filter(|c| c.is_element()) {
            match c.tag_name().name() {
                "noFill" => return Some(None),
                "solidFill" => return Some(self.color(c)),
                "pattFill" => return Some(kid(c, "fgClr").and_then(|c| self.color(c))),
                "gradFill" => {
                    let v: Vec<u32> = kid(c, "gsLst").map(|g| kids(g, "gs").filter_map(|s| self.color(s)).collect()).unwrap_or_default();
                    return Some(v.get(v.len() / 2).copied());
                }
                _ => {}
            }
        }
        None
    }
    fn level(&self, n: N) -> Lvl {
        let sp = |k: &str| kid(n, k).and_then(|s| Some(num(kid(s, "spcPts")?, "val")? / 100.0 * 96.0 / 72.0));
        let bullet = n.children().find_map(|b| match b.tag_name().name() {
            "buNone" => Some(String::new()),
            "buAutoNum" => Some("#".into()),
            "buChar" => Some(match at(b, "char").unwrap_or("•") {
                "§" | "\u{F0A7}" => "▪".into(),
                "Ø" => "➢".into(),
                "ü" => "✓".into(),
                "o" => "◦".into(),
                c => c.to_string(),
            }),
            _ => None,
        });
        Lvl {
            r: kid(n, "defRPr").map(|r| self.rstyle(r)).unwrap_or_default(),
            al: at(n, "algn").map(|v| match v {
                "ctr" => Al::C,
                "r" => Al::R,
                _ => Al::L,
            }),
            left: num(n, "marL").map(|v| v * EMU),
            first: num(n, "indent").map(|v| v * EMU),
            before: sp("spcBef"),
            after: sp("spcAft"),
            line: way(n, &["lnSpc", "spcPct"]).and_then(|s| num(s, "val")).map(|v| (v / 100_000.0).clamp(0.6, 3.0)),
            bullet,
        }
    }
    fn rstyle(&self, n: N) -> RStyle {
        let flag = |k| at(n, k).map(|v| !matches!(v, "0" | "false" | "none" | "noStrike"));
        RStyle {
            bold: flag("b"),
            italic: flag("i"),
            under: flag("u"),
            strike: flag("strike"),
            caps: at(n, "cap").map(|v| v == "all"),
            hide: None,
            size: num(n, "sz").map(|v| (v / 100.0).clamp(1.0, 400.0)),
            color: self.fill(n).flatten(),
            font: kid(n, "latin").and_then(|f| at(f, "typeface")).and_then(|f| match f {
                "+mj-lt" => self.pal.major.clone(),
                "+mn-lt" => self.pal.minor.clone(),
                f => Some(f.into()),
            }),
        }
    }
    fn levels(&self, n: Option<N>) -> Levels {
        let Some(n) = n else { return vec![] };
        (1..=9).map(|i| kid(n, &format!("lvl{i}pPr")).map(|l| self.level(l)).unwrap_or_default()).collect()
    }
}

#[derive(Clone, Copy)]
struct Group {
    kx: f32,
    ky: f32,
    x: f32,
    y: f32,
}
fn xfrm(n: N, g: Group) -> Option<R> {
    let (o, e) = (kid(n, "off")?, kid(n, "ext")?);
    let q = r(num(o, "x")? * EMU, num(o, "y")? * EMU, num(e, "cx")? * EMU, num(e, "cy")? * EMU);
    let mut q = r(q.x * g.kx + g.x, q.y * g.ky + g.y, q.w * g.kx, q.h * g.ky);
    // Turned on its side: swap width and height around the center.
    let turn = (num(n, "rot").unwrap_or(0.0) / 60_000.0).rem_euclid(180.0);
    if (45.0..135.0).contains(&turn) {
        q = r(q.x + (q.w - q.h) / 2.0, q.y + (q.h - q.w) / 2.0, q.h, q.w);
    }
    Some(q)
}

pub fn pptx(p: &Path, decode: Decode) -> Result<Doc> {
    let mut k = Pkg::open(p, decode)?;
    let main = k.rels("").remove("*officeDocument").unwrap_or("ppt/presentation.xml".into());
    let rels = k.rels(&main);
    let s = k.xml(&main)?;
    let d = Document::parse(&s)?;
    let size = kid(d.root_element(), "sldSz");
    let dim = |a, or: f32| size.and_then(|s| num(s, a)).map_or(or, |v| (v * EMU).clamp(100.0, 6000.0));
    let (w, h) = (dim("cx", 1280.0), dim("cy", 720.0));
    let mut layouts: HashMap<String, Master> = HashMap::new();
    let mut slides = vec![];
    for n in kid(d.root_element(), "sldIdLst").into_iter().flat_map(|l| l.children()).filter(|n| is(*n, "sldId")).take(1000) {
        // `id` is also a plain attribute, the relationship is the one with a namespace.
        let Some(part) = n.attributes().find(|a| a.name() == "id" && a.namespace().is_some()).and_then(|a| rels.get(a.value())) else { continue };
        let Ok(s) = k.xml(part) else { continue };
        let Ok(d) = Document::parse(&s) else { continue };
        let sr = k.rels(part);
        let lay = sr.get("*slideLayout").cloned().unwrap_or_default();
        if !layouts.contains_key(&lay) {
            let m = master(&mut k, &lay);
            layouts.insert(lay.clone(), m);
        }
        let m = &layouts[&lay];
        let root = d.root_element();
        let mut shapes = vec![];
        let (bg, img) = background(&mut k, m, &sr, root);
        if let Some(i) = img.or(if bg.is_none() { m.bg_image } else { None }) {
            shapes.push(Shape { image: Some(i), ..plain(r(0.0, 0.0, w, h)) });
        }
        if at(root, "showMasterSp") != Some("0") {
            shapes.extend(m.shapes.iter().cloned());
        }
        if let Some(t) = way(root, &["cSld", "spTree"]) {
            tree(&mut k, m, &sr, t, Group { kx: 1.0, ky: 1.0, x: 0.0, y: 0.0 }, false, &mut shapes, 0);
        }
        slides.push(Slide { bg: bg.or(m.bg).unwrap_or(0xFFFFFF), shapes });
    }
    if slides.is_empty() {
        bail!("no slides")
    }
    Ok(Doc::Slides { w, h, slides, images: k.images })
}

fn plain(q: R) -> Shape {
    Shape { q, form: Form::Rect, flip: false, fill: None, line: None, image: None, crop: [0.0; 4], paras: vec![], table: None, anchor: 0, inset: [9.6, 4.8, 9.6, 4.8] }
}
fn background(k: &mut Pkg, m: &Master, rels: &Rels, root: N) -> (Option<u32>, Option<usize>) {
    let Some(bg) = way(root, &["cSld", "bg"]) else { return (None, None) };
    if let Some(p) = kid(bg, "bgPr") {
        let img = way(p, &["blipFill", "blip"]).and_then(|b| rels.get(at(b, "embed")?)).cloned().map(|n| k.image(&n));
        return (m.fill(p).flatten(), img);
    }
    (kid(bg, "bgRef").and_then(|b| m.color(b)), None)
}

fn master(k: &mut Pkg, layout: &str) -> Master {
    let mut m = Master::default();
    let lr = k.rels(layout);
    let name = lr.get("*slideMaster").cloned().unwrap_or_default();
    let mr = k.rels(&name);
    m.pal = Palette::read(k, mr.get("*theme"));
    let one = Group { kx: 1.0, ky: 1.0, x: 0.0, y: 0.0 };
    let (ls, ms) = (k.xml(layout).unwrap_or_default(), k.xml(&name).unwrap_or_default());
    let mut from_master = vec![];
    if let Ok(d) = Document::parse(&ms) {
        let root = d.root_element();
        if let Some(c) = kid(root, "clrMap") {
            m.map = c.attributes().map(|a| (a.name().into(), a.value().into())).collect();
        }
        let tx = |k| way(root, &["txStyles", k]);
        (m.title, m.body, m.other) = (m.levels(tx("titleStyle")), m.levels(tx("bodyStyle")), m.levels(tx("otherStyle")));
        (m.bg, m.bg_image) = background(k, &m, &mr, root);
        if let Some(t) = way(root, &["cSld", "spTree"]) {
            from_master = holders(&m, t);
            let mut v = vec![];
            tree(k, &m, &mr, t, one, true, &mut v, 0);
            m.shapes = v;
        }
    }
    if let Ok(d) = Document::parse(&ls) {
        let root = d.root_element();
        let (bg, img) = background(k, &m, &lr, root);
        if bg.is_some() || img.is_some() {
            (m.bg, m.bg_image) = (bg.or(m.bg), img);
        }
        if at(root, "showMasterSp") == Some("0") {
            m.shapes.clear();
        }
        if let Some(t) = way(root, &["cSld", "spTree"]) {
            m.holders = holders(&m, t);
            let mut v = std::mem::take(&mut m.shapes);
            tree(k, &m, &lr, t, one, true, &mut v, 0);
            m.shapes = v;
        }
    }
    m.holders.extend(from_master);
    m
}
fn holder(n: N) -> Option<(String, String)> {
    let nv = n.children().find(|c| c.is_element() && c.tag_name().name().starts_with("nv"))?;
    let p = way(nv, &["nvPr", "ph"])?;
    let kind = match at(p, "type").unwrap_or("body") {
        "ctrTitle" => "title",
        k => k,
    };
    Some((kind.into(), at(p, "idx").unwrap_or("0").into()))
}
fn anchor(n: Option<N>) -> Option<u8> {
    n.and_then(|b| at(b, "anchor")).map(|v| match v {
        "ctr" => 1,
        "b" => 2,
        _ => 0,
    })
}
fn holders(m: &Master, tree: N) -> Vec<Holder> {
    let g = Group { kx: 1.0, ky: 1.0, x: 0.0, y: 0.0 };
    let read = |n: N| {
        let (kind, idx) = holder(n)?;
        let tx = kid(n, "txBody");
        Some(Holder {
            kind,
            idx,
            q: way(n, &["spPr", "xfrm"]).and_then(|x| xfrm(x, g)),
            levels: m.levels(tx.and_then(|t| kid(t, "lstStyle"))),
            anchor: anchor(tx.and_then(|t| kid(t, "bodyPr"))),
        })
    };
    tree.children().filter(|c| is(*c, "sp")).filter_map(read).collect()
}

#[allow(clippy::too_many_arguments)]
fn tree(k: &mut Pkg, m: &Master, rels: &Rels, n: N, g: Group, deco: bool, out: &mut Vec<Shape>, depth: usize) {
    if depth > DEPTH {
        return;
    }
    for c in n.children().filter(|c| c.is_element()) {
        if out.len() > 3000 {
            return;
        }
        let hidden = find(c, "cNvPr").and_then(|p| at(p, "hidden")).is_some_and(|v| v != "0");
        if hidden || (deco && holder(c).is_some()) {
            continue;
        }
        match c.tag_name().name() {
            "grpSp" => {
                let x = way(c, &["grpSpPr", "xfrm"]);
                let inner = x.and_then(|x| {
                    let q = xfrm(x, g)?;
                    let (o, e) = (kid(x, "chOff")?, kid(x, "chExt")?);
                    let (cx, cy) = (num(e, "cx")? * EMU, num(e, "cy")? * EMU);
                    let (kx, ky) = (if cx > 0.0 { q.w / cx } else { 1.0 }, if cy > 0.0 { q.h / cy } else { 1.0 });
                    Some(Group { kx, ky, x: q.x - num(o, "x")? * EMU * kx, y: q.y - num(o, "y")? * EMU * ky })
                });
                tree(k, m, rels, c, inner.unwrap_or(g), deco, out, depth + 1);
            }
            "AlternateContent" => {
                if let Some(x) = kid(c, "Fallback").or(kid(c, "Choice")) {
                    tree(k, m, rels, x, g, deco, out, depth + 1)
                }
            }
            "sp" | "cxnSp" | "pic" => out.extend(shape(k, m, rels, c, g)),
            "graphicFrame" => {
                let Some(q) = kid(c, "xfrm").and_then(|x| xfrm(x, g)) else { continue };
                let mut s = plain(q);
                if let Some(t) = find(c, "tbl") {
                    s.table = Some(slide_table(m, t, q));
                } else {
                    s.line = Some((0xB8C0CC, 1.0));
                    s.anchor = 1;
                    let what = if find(c, "chart").is_some() { nex_core::lang::t("Biểu đồ", "Chart") } else { nex_core::lang::t("Đối tượng nhúng", "Embedded object") };
                    s.paras = vec![Para { runs: vec![Run { text: what.into(), size: 16.0, color: Some(0x7A8494), ..Default::default() }], al: Al::C, ..Default::default() }];
                }
                out.push(s);
            }
            _ => {}
        }
    }
}

fn shape(k: &mut Pkg, m: &Master, rels: &Rels, n: N, g: Group) -> Option<Shape> {
    let pr = kid(n, "spPr")?;
    let ph = holder(n);
    let hs: Vec<&Holder> = match &ph {
        // The layout is matched by index, then the master by type.
        Some((kind, idx)) => {
            let same = |h: &&Holder| h.kind == *kind || (matches!(kind.as_str(), "body" | "obj" | "subTitle") && h.kind == "body");
            let a = m.holders.iter().find(|h| h.idx == *idx && idx != "0").or(m.holders.iter().find(same));
            let b = m.holders.iter().rev().find(|h| a.map_or(h.kind == *kind, |a| h.kind == a.kind) || same(h));
            a.into_iter().chain(b).collect()
        }
        None => vec![],
    };
    let x = kid(pr, "xfrm");
    let q = x.and_then(|x| xfrm(x, g)).or(hs.iter().find_map(|h| h.q))?;
    let mut s = plain(q);
    let on = |k| x.and_then(|x| at(x, k)).is_some_and(|v| v != "0");
    s.flip = on("flipH") != on("flipV");
    let geom = kid(pr, "prstGeom").and_then(|p| at(p, "prst")).unwrap_or("rect");
    s.form = match geom {
        "ellipse" | "donut" | "pie" | "arc" | "chord" => Form::Ellipse,
        "roundRect" | "round2SameRect" | "round2DiagRect" | "flowChartAlternateProcess" | "flowChartTerminator" | "wedgeRoundRectCallout" => Form::Round,
        g if g == "line" || g.contains("Connector") => Form::Line,
        _ => Form::Rect,
    };
    let st = kid(n, "style");
    let by_ref = |k: &str| st.and_then(|s| kid(s, k)).filter(|r| at(*r, "idx") != Some("0")).and_then(|r| m.color(r));
    s.fill = m.fill(pr).unwrap_or_else(|| by_ref("fillRef"));
    if kid(pr, "custGeom").is_some() {
        // A free-form outline: a filled box in its place would hide what is behind.
        s.fill = None;
    }
    let ln = kid(pr, "ln");
    let color = ln.and_then(|l| m.fill(l)).unwrap_or_else(|| by_ref("lnRef"));
    if kid(pr, "custGeom").is_none() {
        s.line = color.map(|c| (c, ln.and_then(|l| num(l, "w")).map_or(1.0, |w| (w * EMU).clamp(0.5, 40.0))));
    }
    let blip = kid(n, "blipFill").or(kid(pr, "blipFill"));
    if let Some(b) = blip {
        if let Some(p) = kid(b, "blip").and_then(|b| rels.get(at(b, "embed")?)).cloned() {
            s.image = Some(k.image(&p));
        }
        if let Some(c) = kid(b, "srcRect") {
            s.crop = ["l", "t", "r", "b"].map(|e| (num(c, e).unwrap_or(0.0) / 100_000.0).clamp(0.0, 0.95));
        }
    }
    if let Some(t) = kid(n, "txBody") {
        let bp = kid(t, "bodyPr");
        s.anchor = anchor(bp).or(hs.iter().find_map(|h| h.anchor)).unwrap_or(0);
        for (i, e) in ["lIns", "tIns", "rIns", "bIns"].iter().enumerate() {
            if let Some(v) = bp.and_then(|b| num(b, e)) {
                s.inset[i] = v * EMU;
            }
        }
        let kind = ph.as_ref().map(|p| p.0.as_str());
        let mut lv = match kind {
            Some("title") => m.title.clone(),
            Some("body" | "obj" | "subTitle") => m.body.clone(),
            _ => m.other.clone(),
        };
        lv.resize(9, Lvl::default());
        let own = m.levels(kid(t, "lstStyle"));
        for l in hs.iter().rev().map(|h| &h.levels).chain([&own]) {
            lv.iter_mut().zip(l).for_each(|(a, b)| a.put(b));
        }
        let ink = by_ref("fontRef").or_else(|| st.and_then(|s| kid(s, "fontRef")).and_then(|r| m.color(r)));
        if let Some(c) = ink {
            lv.iter_mut().for_each(|l| l.r.color = Some(c));
        }
        let fit = bp.and_then(|b| kid(b, "normAutofit"));
        let scale = fit.and_then(|f| num(f, "fontScale")).map_or(1.0, |v| v / 100_000.0);
        s.paras = paras(m, t, &lv, scale);
    }
    Some(s)
}

fn paras(m: &Master, t: N, lv: &Levels, scale: f32) -> Vec<Para> {
    let dark = m.color_named("tx1");
    let mut out = vec![];
    let mut counts = [0u32; 9];
    for p in kids(t, "p").take(2000) {
        let pp = kid(p, "pPr");
        let i = pp.and_then(|p| num(p, "lvl")).map_or(0, |v| (v as usize).min(8));
        let mut l = lv.get(i).cloned().unwrap_or_default();
        if let Some(p) = pp {
            l.put(&m.level(p));
        }
        let run = |n: Option<N>, s: String| {
            let mut r = l.r.clone();
            if let Some(n) = n {
                r.put(&m.rstyle(n));
            }
            r.size = Some(r.size.unwrap_or(18.0) * scale);
            r.color = r.color.or(dark);
            r.font = r.font.or_else(|| m.pal.minor.clone());
            r.run(s)
        };
        let mut runs = vec![];
        for c in p.children().filter(|c| c.is_element()) {
            match c.tag_name().name() {
                "r" | "fld" => runs.push(run(kid(c, "rPr"), kid(c, "t").and_then(|t| t.text()).unwrap_or("").into())),
                "br" => runs.push(run(kid(c, "rPr"), "\n".into())),
                _ => {}
            }
        }
        let empty = runs.iter().all(|r| r.text.is_empty());
        if empty {
            runs = vec![run(kid(p, "endParaRPr"), String::new())];
        }
        counts[i + 1..].fill(0);
        let bullet = match l.bullet {
            _ if empty => String::new(),
            Some(b) if b == "#" => {
                counts[i] += 1;
                format!("{}.", counts[i])
            }
            b => b.unwrap_or_default(),
        };
        let (left, first) = (l.left.unwrap_or(0.0), l.first.unwrap_or(0.0));
        let line = l.line.unwrap_or(1.0);
        out.push(Para { runs, al: l.al.unwrap_or(Al::L), left, right: 0.0, first, bullet, before: l.before.unwrap_or(0.0) * scale, after: l.after.unwrap_or(0.0) * scale, line });
    }
    out
}
impl Master {
    fn color_named(&self, k: &str) -> Option<u32> {
        let k = self.map.get(k).map_or("dk1", |s| s);
        self.pal.colors.get(k).copied()
    }
}

fn slide_table(m: &Master, t: N, q: R) -> Table {
    let mut o = Table { border: true, ..Default::default() };
    o.cols = kid(t, "tblGrid").map(|g| kids(g, "gridCol").map(|c| num(c, "w").unwrap_or(0.0) * EMU).collect()).unwrap_or_default();
    let head = kid(t, "tblPr").and_then(|p| at(p, "firstRow")).is_some_and(|v| v != "0");
    let accent = m.pal.colors.get("accent1").copied();
    let mut lv = m.other.clone();
    lv.resize(9, Lvl::default());
    for (i, tr) in kids(t, "tr").take(500).enumerate() {
        let mut row = vec![];
        for c in kids(tr, "tc") {
            if at(c, "hMerge").is_some_and(|v| v != "0") {
                continue;
            }
            let own = kid(c, "tcPr").and_then(|p| m.fill(p));
            let title = head && i == 0 && own.is_none();
            let mut lv = lv.clone();
            if title {
                lv.iter_mut().for_each(|l| (l.r.color, l.r.bold) = (m.color_named("bg1").or(Some(0xFFFFFF)), Some(true)));
            }
            row.push(TCell {
                span: at(c, "gridSpan").and_then(|v| v.parse().ok()).unwrap_or(1).clamp(1, 200),
                fill: own.unwrap_or(if title { accent } else { None }),
                joined: at(c, "vMerge").is_some_and(|v| v != "0"),
                blocks: kid(c, "txBody").map(|b| paras(m, b, &lv, 1.0).into_iter().map(Block::Para).collect()).unwrap_or_default(),
            });
        }
        o.heights.push(num(tr, "h").unwrap_or(0.0) * EMU);
        o.rows.push(row);
    }
    let n = o.rows.iter().map(|r| r.iter().map(|c| c.span).sum::<usize>()).max().unwrap_or(0).max(1);
    o.cols.resize(n.max(o.cols.len()), q.w / n as f32);
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn number_formats() {
        for (v, f, s) in [
            (1234567.891, "#,##0.00", "1,234,567.89"),
            (1234.0, "#,##0", "1,234"),
            (0.256, "0.0%", "25.6%"),
            (-5.0, "#,##0;(#,##0)", "(5)"),
            (0.1 + 0.2, "General", "0.3"),
            (12.5, "General", "12.5"),
            (5.0, "0000", "0005"),
            (45321.0, "dd/mm/yyyy", "30/01/2024"),
            (45321.75, "yyyy-mm-dd hh:mm", "2024-01-30 18:00"),
            (0.5, "h:mm AM/PM", "12:00 PM"),
            (1.5, "[h]:mm", "36:00"),
            (1500.0, "#,##0\\ \"đ\"", "1,500 đ"),
            (3.0, "0.##", "3"),
            (1.0, "yyyy", "1900"),
        ] {
            assert_eq!(number(v, f, false), s, "{f}");
        }
    }
    #[test]
    fn refs_and_counters() {
        assert_eq!(cell_ref("AB12"), Some((11, 27)));
        assert_eq!(cell_ref("A0"), None);
        assert_eq!(counted(14, "upperRoman"), "XIV");
        assert_eq!(counted(27, "lowerLetter"), "aa");
    }
}
