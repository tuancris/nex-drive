//! Single-line text field: caret, selection, clipboard.
use crate::gfx::*;
use crate::theme::Theme;

#[derive(Default, Clone)]
pub struct Edit {
    pub text: Vec<char>,
    pub at: usize,
    pub sel: usize,
    pub hint: String,
    pub secret: bool,
    pub icon: Option<char>,
    /// Characters that an input method is still composing. They are underlined.
    pub mark: Option<(usize, usize)>,
    off: f32,
    pub area: R,
}

impl Edit {
    pub fn new(hint: &str) -> Self {
        Edit { hint: hint.into(), ..Default::default() }
    }
    pub fn with(mut self, s: &str) -> Self {
        self.set(s);
        self
    }
    pub fn secret(mut self) -> Self {
        self.secret = true;
        self
    }
    pub fn set(&mut self, s: &str) {
        self.mark = None;
        self.text = s.chars().collect();
        self.at = self.text.len();
        self.sel = self.at;
    }
    pub fn get(&self) -> String {
        self.text.iter().collect()
    }
    /// Selects the name and leaves the file extension out.
    pub fn select_stem(&mut self) {
        self.sel = 0;
        self.at = self.text.iter().rposition(|c| *c == '.').filter(|i| *i > 0).unwrap_or(self.text.len());
    }
    fn range(&self) -> (usize, usize) {
        (self.at.min(self.sel), self.at.max(self.sel))
    }
    pub fn insert(&mut self, s: &str) {
        let (a, b) = self.range();
        let new: Vec<char> = s.chars().filter(|c| !c.is_control()).take(512).collect();
        let n = new.len();
        self.text.splice(a..b, new);
        self.at = a + n;
        self.sel = self.at;
    }
    pub fn selected(&self) -> Option<String> {
        let (a, b) = self.range();
        (a < b && !self.secret).then(|| self.text[a..b].iter().collect())
    }
    pub fn select_all(&mut self) {
        self.sel = 0;
        self.at = self.text.len();
    }
    /// `true` if the text changed.
    pub fn back(&mut self, fwd: bool, word: bool) -> bool {
        if self.at == self.sel {
            let to = self.step(if fwd { 1 } else { -1 }, word);
            if to == self.at {
                return false;
            }
            self.sel = to;
        }
        self.insert("");
        true
    }
    fn step(&self, d: i32, word: bool) -> usize {
        let n = self.text.len();
        let mut i = self.at;
        loop {
            let next = i as i32 + d;
            if next < 0 || next > n as i32 {
                return i;
            }
            i = next as usize;
            let edge = i == 0 || i == n || (self.text[i - 1].is_whitespace() && !self.text[i].is_whitespace());
            if !word || edge {
                return i;
            }
        }
    }
    pub fn arrow(&mut self, d: i32, shift: bool, word: bool) {
        let (a, b) = self.range();
        self.at = if !shift && a != b { if d < 0 { a } else { b } } else { self.step(d, word) };
        if !shift {
            self.sel = self.at;
        }
    }
    pub fn jump(&mut self, end: bool, shift: bool) {
        self.at = if end { self.text.len() } else { 0 };
        if !shift {
            self.sel = self.at;
        }
    }
    /// Horizontal position of the character at `n`.
    #[cfg(target_os = "macos")]
    pub fn x_of(&self, g: &mut Gfx, n: usize) -> f32 {
        self.area.x + g.width(&self.shown(n), 14.0, Wt::Normal) - self.off
    }
    fn shown(&self, n: usize) -> String {
        if self.secret { "•".repeat(n) } else { self.text[..n].iter().collect() }
    }
    pub fn mouse(&mut self, g: &mut Gfx, x: f32, drag: bool) {
        let x = x - self.area.x + self.off;
        let mut best = (f32::MAX, 0);
        for i in 0..=self.text.len() {
            let d = (g.width(&self.shown(i), 14.0, Wt::Normal) - x).abs();
            if d < best.0 {
                best = (d, i);
            }
        }
        self.at = best.1;
        if !drag {
            self.sel = self.at;
        }
    }

    pub fn draw(&mut self, g: &mut Gfx, th: &Theme, q: R, focus: bool, caret: bool) {
        g.round(q, 8.0, th.field);
        g.stroke(q, 8.0, if focus { th.accent } else { th.line }, if focus { 1.5 } else { 1.0 });
        let mut x = q.x + 12.0;
        if let Some(i) = self.icon {
            g.icon(i, r(q.x + 8.0, q.y, 22.0, q.h), 13.0, th.sub);
            x += 24.0;
        }
        self.area = r(x, q.y, q.right() - x - 12.0, q.h);
        let ca = g.width(&self.shown(self.at), 14.0, Wt::Normal);
        self.off = self.off.min(ca).max(ca - self.area.w + 2.0).max(0.0);
        g.clip(self.area);
        if self.text.is_empty() {
            let h = self.hint.clone();
            g.text(&h, self.area, 14.0, Wt::Normal, Al::L, th.sub);
        }
        let (a, b) = self.range();
        if focus && a < b {
            let xa = g.width(&self.shown(a), 14.0, Wt::Normal);
            let xb = g.width(&self.shown(b), 14.0, Wt::Normal);
            g.fill(r(x + xa - self.off, q.y + 7.0, xb - xa, q.h - 14.0), th.accent.a(0.3));
        }
        let s = self.shown(self.text.len());
        let w = g.width(&s, 14.0, Wt::Normal) + 4.0;
        g.text(&s, r(x - self.off, q.y, w, q.h), 14.0, Wt::Normal, Al::L, th.text);
        if let Some((a, b)) = self.mark.filter(|m| focus && m.0 < m.1 && m.1 <= self.text.len()) {
            let xa = g.width(&self.shown(a), 14.0, Wt::Normal);
            let xb = g.width(&self.shown(b), 14.0, Wt::Normal);
            g.fill(r(x + xa - self.off, q.y + q.h / 2.0 + 9.0, xb - xa, 1.0), th.text);
        }
        if focus && caret {
            g.fill(r(x + ca - self.off, q.y + 8.0, 1.5, q.h - 16.0), th.text);
        }
        g.unclip();
    }
}
