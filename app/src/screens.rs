//! Sign-in, image viewer and dialogs.
use crate::gfx::*;
use crate::icons;
use crate::ui::*;
use crate::{own, update, win};
use accesskit::Role;
use nex_core::lang::t;
use nex_core::*;

const WHITE: C = C(0xFFFFFF, 1.0);
const API_URL: &str = "https://my.telegram.org/apps";

impl Ui {
    pub fn input(&mut self, q: R, f: Field) {
        let (on, c, th) = (self.focus == f, self.caret(), self.th);
        let e = if f == Field::A { &mut self.fa } else { &mut self.fb };
        e.draw(&mut self.g, &th, q, on, c);
        let (name, secret) = (e.hint.clone(), e.secret);
        self.ctl(q, Act::Focus(f), if secret { Role::PasswordInput } else { Role::TextInput }, &name, None);
    }
    fn link(&mut self, q: R, s: &str, act: Act) {
        let w = self.g.width(s, 13.5, Wt::Semi);
        let q = r(q.x + (q.w - w) / 2.0 - 8.0, q.y, w + 16.0, q.h);
        if self.hot(q) {
            self.g.round(q, 7.0, self.th.hover);
        }
        self.g.text(s, q, 13.5, Wt::Semi, Al::C, self.th.accent);
        self.ctl(q, act, Role::Link, s, None);
    }

    pub fn welcome(&mut self) {
        let th = self.th;
        // Left half: branding. Dropped when the window is narrow.
        let left = if self.w > 860.0 { self.w * 0.44 } else { 0.0 };
        if left > 0.0 {
            self.g.gradient(r(0.0, 0.0, left, self.h), 0.0, C(0x1748C9, 1.0), C(0x0F93AE, 1.0));
            for (x, y, s, a) in [(0.92, 0.12, 190.0, 0.05), (0.08, 0.92, 260.0, 0.05), (0.80, 0.82, 90.0, 0.06)] {
                self.g.circle(left * x, self.h * y, s, C(0xFFFFFF, a));
            }
            // The circles must not spill into the right half.
            self.g.fill(r(left, 0.0, self.w - left, self.h), th.bg);
            let x = 56.0;
            let y = self.h * 0.5 - 150.0;
            self.logo(r(x, y, 60.0, 60.0));
            self.g.stroke(r(x, y, 60.0, 60.0), 17.0, C(0xFFFFFF, 0.25), 1.0);
            self.g.text("NexDrive", r(x, y + 78.0, left - x, 48.0), 38.0, Wt::Bold, Al::L, WHITE);
            self.g.para(
                t("Bộ sưu tập ảnh, video và tài liệu của bạn, cất trong chính tài khoản Telegram của bạn.", "Your photos, videos and documents, kept in your own Telegram account."),
                r(x, y + 134.0, left - x - 40.0, 90.0),
                16.0,
                Wt::Normal,
                Al::L,
                C(0xFFFFFF, 0.88),
            );
            let mut y = y + 222.0;
            for s in [
                t("Không cần tài khoản riêng, không qua máy chủ trung gian", "No extra account, no server in between"),
                t("Tải song song, tự nối tiếp khi rớt mạng", "Parallel transfers that resume on their own"),
                t("Đổi máy vẫn còn nguyên thư mục", own("Switch PCs and keep your folders", "Switch computers and keep your folders")),
            ] {
                self.g.icon('\u{E73E}', r(x, y, 20.0, 26.0), 13.0, WHITE);
                self.g.text(s, r(x + 30.0, y, left - x - 40.0, 26.0), 13.5, Wt::Normal, Al::L, C(0xFFFFFF, 0.88));
                y += 30.0;
            }
            self.g.text(
                t("Ứng dụng độc lập dùng Telegram API, không thuộc Telegram.", "Independent app using the Telegram API, not affiliated with Telegram."),
                r(x, self.h - 44.0, left - x - 20.0, 20.0),
                11.5,
                Wt::Normal,
                Al::L,
                C(0xFFFFFF, 0.65),
            );
        }
        let cx = left + (self.w - left) / 2.0;
        let col = r(cx - 170.0, (self.h - 500.0) / 2.0, 340.0, 500.0);
        let (title, step) = match &self.screen {
            Screen::Boot(s) => (s.clone(), None),
            Screen::Setup => (t("Kết nối Telegram API", "Connect the Telegram API").into(), None),
            Screen::Login(s) => (t("Đăng nhập bằng Telegram", "Sign in with Telegram").into(), Some(s.clone())),
            Screen::Main => return,
        };
        self.say(r(col.x - 40.0, col.y, col.w + 80.0, 34.0), &title);
        if self.login.is_some() && self.can_return() {
            self.link(r(self.w - 420.0, self.h - 46.0, 200.0, 30.0), t("Quay lại NexDrive", "Back to NexDrive"), Act::LoginCancel);
        }
        if matches!(self.screen, Screen::Boot(_)) {
            let y = self.h / 2.0 - 30.0;
            self.logo(r(cx - 28.0, y - 50.0, 56.0, 56.0));
            self.g.para(&title, r(cx - 200.0, y + 30.0, 400.0, 80.0), 14.5, Wt::Normal, Al::C, th.sub);
            return;
        }
        self.g.text(&title, r(col.x - 40.0, col.y, col.w + 80.0, 34.0), 23.0, Wt::Bold, Al::C, th.text);
        let mut y = col.y + 44.0;
        let sub = |ui: &mut Ui, s: &str, y: &mut f32| {
            ui.say(r(col.x, *y, col.w, 60.0), s);
            *y += ui.g.para(s, r(col.x, *y, col.w, 100.0), 13.5, Wt::Normal, Al::C, th.sub) + 22.0;
        };
        match step {
            None => {
                sub(
                    self,
                    t(
                        "Bản build này chưa gắn khoá API. Tạo khoá miễn phí tại my.telegram.org rồi điền vào đây, chỉ một lần.",
                        "This build has no API key. Create one for free at my.telegram.org and enter it here, just once.",
                    ),
                    &mut y,
                );
                self.input(r(col.x, y, col.w, 42.0), Field::A);
                self.input(r(col.x, y + 52.0, col.w, 42.0), Field::B);
                self.button(r(col.x, y + 112.0, col.w, 42.0), None, t("Tiếp tục", "Continue"), true, false, Act::Setup);
                self.link(r(col.x, y + 168.0, col.w, 30.0), t("Mở my.telegram.org", "Open my.telegram.org"), Act::Web(API_URL));
                self.link(r(col.x, y + 200.0, col.w, 30.0), t("Dùng thử không cần Telegram", "Try it without Telegram"), Act::Demo);
                y += 240.0;
            }
            Some(Step::Qr(u)) => {
                sub(
                    self,
                    t(
                        "Trên điện thoại, mở Telegram › Cài đặt › Thiết bị › Liên kết thiết bị rồi quét mã này.",
                        "On your phone open Telegram › Settings › Devices › Link Desktop Device and scan this code.",
                    ),
                    &mut y,
                );
                let q = r(cx - 128.0, y, 256.0, 256.0);
                self.g.shadow(q, 20.0, 18.0, 0.2);
                self.g.round(q, 20.0, WHITE);
                self.g.stroke(q, 20.0, th.line, 1.0);
                match u.as_deref().and_then(|u| qrcodegen::QrCode::encode_text(u, qrcodegen::QrCodeEcc::Quartile).ok()) {
                    Some(c) => {
                        let n = c.size();
                        let s = (q.w - 40.0) / n as f32;
                        let ink = C(0x10203F, 1.0);
                        for yy in 0..n {
                            let mut xx = 0;
                            while xx < n {
                                let a = xx;
                                while xx < n && c.get_module(xx, yy) {
                                    xx += 1;
                                }
                                if xx > a {
                                    // Overlap slightly so no gaps show between rows.
                                    let h = if yy + 1 < n { s + 0.4 } else { s };
                                    self.g.fill(r(q.x + 20.0 + a as f32 * s, q.y + 20.0 + yy as f32 * s, (xx - a) as f32 * s, h), ink);
                                }
                                xx += 1;
                            }
                        }
                        let l = r(cx - 23.0, y + 105.0, 46.0, 46.0);
                        self.g.round(l, 11.0, WHITE);
                        self.logo(l.inset(5.0));
                    }
                    None => self.g.text(t("Đang tạo mã…", "Creating code…"), q, 14.0, Wt::Normal, Al::C, C(0x64708A, 1.0)),
                }
                y += 276.0;
                self.link(r(col.x, y, col.w, 32.0), t("Dùng số điện thoại", "Use phone number"), Act::LoginPhone);
                y += 40.0;
            }
            Some(s) => {
                let (msg, btn) = match &s {
                    Step::Phone => (
                        t("Nhập số đã đăng ký Telegram, kèm mã quốc gia.", "Enter your Telegram number with country code.").to_string(),
                        t("Gửi mã", "Send code"),
                    ),
                    Step::Code => (
                        t("Telegram vừa gửi mã cho bạn, thường là trong chính app Telegram.", "Telegram sent you a code, usually inside the Telegram app.").into(),
                        t("Đăng nhập", "Sign in"),
                    ),
                    _ => (
                        t("Tài khoản có xác minh hai bước. Nhập mật khẩu Telegram của bạn.", "Two-step verification is on. Enter your Telegram password.").into(),
                        t("Đăng nhập", "Sign in"),
                    ),
                };
                sub(self, &msg, &mut y);
                if let Step::Password(h) = &s
                    && !h.is_empty()
                {
                    self.g.text(&format!("{}: {h}", t("Gợi ý", "Hint")), r(col.x, y - 14.0, col.w, 20.0), 13.0, Wt::Normal, Al::C, th.sub);
                    y += 14.0;
                }
                self.input(r(col.x, y, col.w, 44.0), Field::A);
                let l = if self.busy { t("Đang kiểm tra…", "Checking…") } else { btn };
                self.button(r(col.x, y + 58.0, col.w, 44.0), None, l, true, false, Act::LoginGo);
                self.link(r(col.x, y + 116.0, col.w, 32.0), t("Quét mã QR", "Use QR code"), Act::LoginQr);
                y += 156.0;
            }
        }
        if !self.login_err.is_empty() {
            let e = self.login_err.clone();
            self.say(r(col.x - 20.0, y + 4.0, col.w + 40.0, 40.0), &e);
            self.g.para(&e, r(col.x - 20.0, y + 4.0, col.w + 40.0, 60.0), 13.5, Wt::Normal, Al::C, th.danger);
            if self.cfg.api_id != 0 && crate::account::Config::builtin().is_none() && matches!(self.screen, Screen::Login(_)) {
                self.link(r(col.x, y + 48.0, col.w, 30.0), t("Sửa khoá API", "Edit API key"), Act::EditApi);
            }
        }
        let en = nex_core::lang::is_english();
        self.link(r(self.w - 120.0, self.h - 46.0, 100.0, 30.0), if en { "Tiếng Việt" } else { "English" }, Act::Lang(!en));
    }

    pub fn draw_viewer(&mut self) {
        let Some(v) = &self.viewer else { return };
        let (it, bmp, err, prog, zoom, pan) = (v.item.clone(), v.bmp.clone(), v.err.clone(), v.prog, v.zoom, v.pan);
        let (full, wait) = (v.full, v.wait);
        let (has_bmp, failed) = (bmp.is_some(), err.is_some());
        let all = r(0.0, 0.0, self.w, self.h);
        self.g.fill(all, C(0x07090D, 1.0));
        self.on(all, Act::ViewerArea);
        let area = r(70.0, 60.0, self.w - 140.0, self.h - 90.0);
        let mut doc = self.viewer.as_mut().and_then(|v| v.doc.take());
        let is_doc = doc.is_some();
        let mut note = String::new();
        if let Some(d) = &mut doc {
            let tabs = d.sheets();
            let foot = if tabs.is_empty() { 0.0 } else { 40.0 };
            if d.draw(&mut self.g, r(64.0, 56.0, self.w - 128.0, self.h - 56.0 - foot)) {
                self.anim = true;
            }
            note = d.status();
            if let Some((t, ..)) = d.bar() {
                self.on(t, Act::ViewerBar);
            }
            let now = d.sheet;
            if foot > 0.0 {
                self.sheet_tabs(r(64.0, self.h - foot, self.w - 128.0, foot), &tabs, now);
            }
        }
        if let Some(v) = &mut self.viewer {
            v.doc = doc;
        }
        if is_doc {
        } else if let Some(b) = bmp {
            let s = size_of_bmp(&b);
            // A smaller copy takes the place that the original will have.
            let k = (area.w / s.0).min(area.h / s.1).min(if full { 1.0 } else { f32::MAX }) * zoom;
            let (w, h) = (s.0 * k, s.1 * k);
            self.g.image(&b, r(area.x + (area.w - w) / 2.0 + pan.0, area.y + (area.h - h) / 2.0 + pan.1, w, h), 1.0);
        } else {
            let (cx, cy) = (self.w / 2.0, self.h / 2.0);
            let sub = C(0xFFFFFF, 0.65);
            if it.cat == Cat::Image && err.is_none() {
                // Blurred but in its final place, until something better arrives.
                match self.thumb_of(&it) {
                    Some(b) => {
                        let s = size_of_bmp(&b);
                        let k = (area.w / s.0).min(area.h / s.1);
                        let (w, h) = (s.0 * k, s.1 * k);
                        self.g.image(&b, r(area.x + (area.w - w) / 2.0, area.y + (area.h - h) / 2.0, w, h), 1.0);
                    }
                    None => self.draw_thumb(&it, r(cx - 160.0, cy - 150.0, 320.0, 240.0), 12.0, 60.0),
                }
            } else if crate::doc::supported(&it) {
                self.draw_thumb(&it, r(cx - 160.0, cy - 150.0, 320.0, 240.0), 12.0, 60.0);
                if let Some(e) = err {
                    self.g.text(&e, r(cx - 300.0, cy + 104.0, 600.0, 26.0), 14.0, Wt::Normal, Al::C, C(0xFF8B93, 1.0));
                    self.button(r(cx - 100.0, cy + 142.0, 200.0, 40.0), None, t("Mở bằng app khác", "Open with another app"), false, false, Act::ViewerOpen);
                } else {
                    let b = r(cx - 160.0, cy + 112.0, 320.0, 4.0);
                    self.g.round(b, 2.0, C(0xFFFFFF, 0.15));
                    self.g.round(r(b.x, b.y, (b.w * prog.0 as f32 / prog.1.max(1) as f32).max(4.0), 4.0), 2.0, self.th.accent);
                }
            } else {
                self.draw_thumb(&it, r(cx - 240.0, cy - 190.0, 480.0, 270.0), 14.0, 72.0);
                self.button(r(cx - 208.0, cy + 104.0, 200.0, 42.0), Some('\u{E768}'), t("Phát ngay", "Play now"), true, false, Act::ViewerPlay);
                self.button(r(cx + 8.0, cy + 104.0, 200.0, 42.0), Some('\u{E8E5}'), t("Tải rồi mở", "Download and open"), false, false, Act::ViewerOpen);
                self.g.text(
                    t("Phát ngay mở trong trình duyệt, không cần tải hết file.", "Play now opens in your browser without downloading the whole file."),
                    r(cx - 300.0, cy + 156.0, 600.0, 22.0),
                    12.5,
                    Wt::Normal,
                    Al::C,
                    sub,
                );
            }
        }
        if it.cat == Cat::Image && !full && (has_bmp || !failed) {
            let p = prog.0 as f32 / prog.1.max(1) as f32;
            let s = if failed {
                t("Không tải được ảnh gốc, đang hiện bản xem nhanh", "The original could not be loaded. This is the quick preview").into()
            } else if wait > 0 {
                rest(wait)
            } else {
                format!("{} {:.0}% · {} / {}", t("Đang tải ảnh gốc", "Loading the original"), p * 100.0, human(prog.0), human(prog.1))
            };
            let w = self.g.width(&s, 12.5, Wt::Normal) + 32.0;
            let q = r((self.w - w) / 2.0, self.h - 68.0, w, 30.0);
            self.g.round(q, 15.0, C(0x07090D, 0.86));
            self.g.text(&s, q, 12.5, Wt::Normal, Al::C, C(0xFFFFFF, 0.92));
            self.say(q, &s);
            if !failed {
                self.g.round(r(q.x + 15.0, q.bottom() - 4.0, ((q.w - 30.0) * p).max(2.0), 2.0), 1.0, self.th.accent);
            }
        }
        self.g.fill(r(0.0, 0.0, self.w, 52.0), C(0x07090D, 0.75));
        let left = win::caption(self.hwnd).0;
        self.icon_btn(r(12.0 + left, 9.0, 34.0, 34.0), '\u{E72B}', t("Đóng (Esc)", "Close (Esc)"), Act::ViewerClose, WHITE);
        self.g.text(&it.name, r(58.0 + left, 7.0, self.w - 500.0 - left, 20.0), 14.0, Wt::Semi, Al::L, WHITE);
        self.say(r(58.0 + left, 7.0, self.w - 500.0 - left, 37.0), &it.name);
        let mut s = format!("{} · {}", human(it.size), stamp(it.created));
        if !note.is_empty() {
            s += &format!(" · {note}");
        }
        self.g.text(&s, r(58.0 + left, 27.0, self.w - 500.0 - left, 17.0), 12.0, Wt::Normal, Al::L, C(0xFFFFFF, 0.65));
        let star = if it.starred {
            ('\u{E735}', t("Bỏ gắn sao", "Unstar"), Act::Star(false))
        } else {
            ('\u{E734}', t("Gắn sao", "Star"), Act::Star(true))
        };
        let mut tools = vec![
            ('\u{E74D}', t("Chuyển vào thùng rác", "Move to trash"), Act::Trash),
            ('\u{E93C}', t("Thêm vào bộ sưu tập", "Add to collection"), Act::AlbumAsk),
            star,
            (icons::SHARE, t("Chia sẻ", "Share"), Act::ShareAsk),
            ('\u{E896}', t("Tải xuống", "Download"), Act::Download(false)),
            ('\u{E8C8}', t(own("Sao chép (Ctrl+C)", "Sao chép (⌘C)"), own("Copy (Ctrl+C)", "Copy (⌘C)")), Act::Copy(false)),
            ('\u{E8E5}', t("Mở bằng app khác", "Open with another app"), Act::ViewerOpen),
        ];
        if self.guest.is_some() {
            tools.drain(..4);
            tools.insert(0, (UPLOAD, t("Lưu vào kho của tôi", "Save to my library"), Act::ShareSave));
        }
        for (i, (g, s, a)) in tools.into_iter().enumerate() {
            self.icon_btn(r(self.w - 56.0 - i as f32 * 40.0, 9.0, 34.0, 34.0), g, s, a, WHITE);
        }
        if is_doc {
            for (i, (g, s, a)) in [
                ('\u{E71E}', t(own("Phóng to (Ctrl + lăn chuột)", "Phóng to (chụm hai ngón)"), own("Zoom in (Ctrl + wheel)", "Zoom in (pinch)")), Act::ViewerZoom(true)),
                ('\u{E71F}', t("Thu nhỏ", "Zoom out"), Act::ViewerZoom(false)),
            ]
            .into_iter()
            .enumerate()
            {
                self.icon_btn(r(self.w - 348.0 - i as f32 * 40.0, 9.0, 34.0, 34.0), g, s, a, WHITE);
            }
        }
        let y = self.h / 2.0 - 24.0;
        self.icon_btn(r(12.0, y, 44.0, 48.0), '\u{E76B}', t("Trước", "Previous"), Act::ViewerStep(-1), WHITE);
        self.icon_btn(r(self.w - 56.0, y, 44.0, 48.0), '\u{E76C}', t("Sau", "Next"), Act::ViewerStep(1), WHITE);
    }

    fn sheet_tabs(&mut self, q: R, names: &[String], now: usize) {
        self.g.fill(q, C(0x12161E, 1.0));
        let w: Vec<f32> = names.iter().map(|n| (self.g.width(n, 13.0, Wt::Semi) + 28.0).clamp(56.0, 220.0)).collect();
        // Scroll just enough to show the open sheet.
        let end: f32 = w[..=now.min(w.len() - 1)].iter().sum();
        let mut x = q.x + 6.0 - (end + 60.0 - q.w).max(0.0);
        self.push_clip(q);
        for (i, n) in names.iter().enumerate() {
            let e = r(x, q.y + 6.0, w[i] - 4.0, 28.0);
            let on = i == now;
            if on || self.hot(e) {
                self.g.round(e, 7.0, if on { C(0x1E7A4C, 1.0) } else { C(0xFFFFFF, 0.1) });
            }
            self.g.text(n, e.inset(4.0), 13.0, if on { Wt::Semi } else { Wt::Normal }, Al::C, C(0xFFFFFF, if on { 1.0 } else { 0.75 }));
            self.ctl(e, Act::ViewerSheet(i), Role::Tab, n, Some(on));
            x += w[i];
        }
        self.pop_clip();
    }

    pub fn card(&mut self, w: f32, h: f32, title: &str) -> R {
        let th = self.th;
        let (w, h) = (w.min(self.w - 32.0), h.min(self.h - 32.0));
        let q = r((self.w - w) / 2.0, (self.h - h) / 2.0, w, h);
        self.g.shadow(q, 16.0, 26.0, 0.4);
        self.g.round(q, 16.0, if th.dark { C(0x181D27, 1.0) } else { th.card });
        self.g.stroke(q, 16.0, th.line, 1.0);
        self.on(q, Act::Nothing);
        self.g.text(title, r(q.x + 24.0, q.y + 16.0, q.w - 80.0, 32.0), 18.0, Wt::Bold, Al::L, th.text);
        self.say(r(q.x + 24.0, q.y + 16.0, q.w - 80.0, 32.0), title);
        q
    }
    pub fn buttons(&mut self, q: R, yes: &str, danger: bool) {
        let w = self.g.width(yes, 13.5, Wt::Semi) + 44.0;
        let y = q.bottom() - 58.0;
        self.button(r(q.right() - 24.0 - w, y, w, 38.0), None, yes, !danger, danger, Act::Ok);
        self.button(r(q.right() - 34.0 - w - 90.0, y, 90.0, 38.0), None, t("Huỷ", "Cancel"), false, false, Act::CloseModal);
    }

    pub fn draw_modal(&mut self) {
        let th = self.th;
        let Some(m) = self.modal.take() else { return };
        // `hot` needs to know that a dialog is open, so keep a placeholder while drawing.
        self.modal = Some(Modal::Settings);
        match &m {
            Modal::NewFolder | Modal::Rename(_) | Modal::NewAlbum(_) | Modal::RenameAlbum(_) => {
                let (s, yes) = match &m {
                    Modal::NewFolder => (t("Thư mục mới", "New folder"), t("Tạo", "Create")),
                    Modal::NewAlbum(_) => (t("Bộ sưu tập mới", "New collection"), t("Tạo", "Create")),
                    _ => (t("Đổi tên", "Rename"), t("Lưu", "Save")),
                };
                let q = self.card(420.0, 184.0, s);
                self.input(r(q.x + 24.0, q.y + 60.0, q.w - 48.0, 42.0), Field::A);
                self.buttons(q, yes, false);
            }
            Modal::Confirm { title, body, yes, .. } => {
                let q = self.card(440.0, 196.0, title);
                self.say(r(q.x + 24.0, q.y + 58.0, q.w - 48.0, 80.0), body);
                self.g.para(body, r(q.x + 24.0, q.y + 58.0, q.w - 48.0, 80.0), 14.0, Wt::Normal, Al::L, th.sub);
                self.buttons(q, yes, true);
            }
            Modal::Key { create, err } => {
                let q = self.card(460.0, if *create { 372.0 } else { 236.0 }, if *create { t("Bật mã hoá", "Turn on encryption") } else { t("Mở khoá kho", "Unlock vault") });
                let mut y = q.y + 56.0;
                let s = if *create {
                    t(
                        "Tên và nội dung file mới sẽ được mã hoá trước khi rời máy. File đã tải lên trước đó giữ nguyên. Quên mật khẩu này thì không ai lấy lại được dữ liệu, và mã hoá không tắt được.",
                        "Names and contents of new files are encrypted before they leave this computer. Files already uploaded stay as they are. If you forget this password nobody can recover the data, and encryption cannot be turned off.",
                    )
                } else {
                    t("Kho này đã được mã hoá trên máy khác.", "This vault was encrypted on another device.")
                };
                self.say(r(q.x + 24.0, y, q.w - 48.0, 80.0), s);
                y += self.g.para(s, r(q.x + 24.0, y, q.w - 48.0, 110.0), 13.5, Wt::Normal, Al::L, th.sub) + 14.0;
                self.input(r(q.x + 24.0, y, q.w - 48.0, 42.0), Field::A);
                y += 50.0;
                if *create {
                    self.input(r(q.x + 24.0, y, q.w - 48.0, 42.0), Field::B);
                    y += 48.0;
                }
                self.say(r(q.x + 24.0, y, q.w - 48.0, 22.0), err);
                self.g.text(err, r(q.x + 24.0, y, q.w - 48.0, 22.0), 13.0, Wt::Normal, Al::L, th.danger);
                let yes = if self.busy { t("Đang xử lý…", "Working…") } else if *create { t("Bật mã hoá", "Turn on") } else { t("Mở khoá", "Unlock") };
                self.buttons(q, yes, false);
            }
            Modal::Move { rows, pick, .. } => {
                let q = self.card(460.0, 500.0, t("Chuyển đến", "Move to"));
                let area = r(q.x + 14.0, q.y + 58.0, q.w - 28.0, q.h - 130.0);
                self.modal_scroll = self.modal_scroll.min((rows.len() as f32 * 38.0 - area.h).max(0.0));
                self.push_clip(area);
                let first = (self.modal_scroll / 38.0) as usize;
                for (i, (id, name, depth)) in rows.iter().enumerate().skip(first).take((area.h / 38.0) as usize + 2) {
                    let e = r(area.x, area.y + i as f32 * 38.0 - self.modal_scroll, area.w, 36.0);
                    if id == pick {
                        self.g.round(e, 8.0, th.sel);
                    } else if self.hot(e) {
                        self.g.round(e, 8.0, th.hover);
                    }
                    let x = e.x + 10.0 + (*depth as f32 * 18.0).min(200.0);
                    self.g.icon(icons::FOLDER, r(x, e.y, 22.0, e.h), 16.0, WHITE);
                    self.g.text(name, r(x + 32.0, e.y, e.right() - x - 40.0, e.h), 13.5, Wt::Normal, Al::L, th.text);
                    self.ctl(e, Act::PickFolder(id.clone()), Role::ListBoxOption, name, Some(id == pick));
                }
                self.pop_clip();
                self.buttons(q, t("Chuyển", "Move"), false);
            }
            Modal::Album(_) => {
                let q = self.card(420.0, 440.0, t("Thêm vào bộ sưu tập", "Add to collection"));
                let area = r(q.x + 14.0, q.y + 58.0, q.w - 28.0, q.h - 130.0);
                let list = self.albums.clone();
                self.modal_scroll = self.modal_scroll.min((list.len() as f32 * 42.0 - area.h).max(0.0));
                self.push_clip(area);
                if list.is_empty() {
                    self.g.text(t("Chưa có bộ sưu tập nào", "No collections yet"), area, 14.0, Wt::Normal, Al::C, th.sub);
                }
                for (i, a) in list.iter().enumerate() {
                    let e = r(area.x, area.y + i as f32 * 42.0 - self.modal_scroll, area.w, 40.0);
                    if self.hot(e) {
                        self.g.round(e, 8.0, th.hover);
                    }
                    self.g.icon(icons::ALBUM, r(e.x + 10.0, e.y, 24.0, e.h), 16.0, WHITE);
                    self.g.text(&a.name, r(e.x + 44.0, e.y, e.w - 100.0, e.h), 14.0, Wt::Normal, Al::L, th.text);
                    self.g.text(&a.count.to_string(), r(e.x, e.y, e.w - 12.0, e.h), 12.5, Wt::Normal, Al::R, th.sub);
                    self.ctl(e, Act::PickAlbum(a.id.clone()), Role::Button, &a.name, None);
                }
                self.pop_clip();
                let y = q.bottom() - 58.0;
                self.button(r(q.x + 24.0, y, 180.0, 38.0), Some('\u{E710}'), t("Bộ sưu tập mới", "New collection"), true, false, Act::NewAlbum);
                self.button(r(q.right() - 114.0, y, 90.0, 38.0), None, t("Huỷ", "Cancel"), false, false, Act::CloseModal);
            }
            Modal::Info(it, path) => {
                let q = self.card(460.0, 330.0, t("Chi tiết", "Details"));
                let rows = [
                    (t("Tên", "Name"), it.name.clone()),
                    (t("Nằm trong", "Location"), path.clone()),
                    (t("Dung lượng", "Size"), if it.is_folder() { "—".into() } else { format!("{} ({} byte)", human(it.size), it.size) }),
                    (t("Ngày sửa", "Modified"), stamp(it.mtime)),
                    (t("Ngày thêm", "Added"), stamp(it.created)),
                    (t("Mã hoá", "Encrypted"), if it.enc { t("Có", "Yes") } else { t("Không", "No") }.into()),
                ];
                for (i, (k, v)) in rows.iter().enumerate() {
                    let y = q.y + 60.0 + i as f32 * 32.0;
                    self.g.text(k, r(q.x + 24.0, y, 110.0, 30.0), 13.5, Wt::Normal, Al::L, th.sub);
                    self.say(r(q.x + 24.0, y, q.w - 48.0, 30.0), &format!("{k}: {v}"));
                    self.g.text(v, r(q.x + 134.0, y, q.w - 158.0, 30.0), 13.5, Wt::Normal, Al::L, th.text);
                }
                self.button(r(q.right() - 114.0, q.bottom() - 58.0, 90.0, 38.0), None, t("Đóng", "Close"), true, false, Act::CloseModal);
            }
            Modal::Check(c) => self.check(c),
            Modal::Share { opts, ids } => self.share_form(opts, ids.len()),
            Modal::Shared(id) => self.share_link(id),
            Modal::OpenLink => self.share_open_form(),
            Modal::SharePass { wrong, .. } => self.share_pass_form(*wrong),
            Modal::Settings => self.settings(),
        }
        // Actions only run on mouse release, so putting the dialog back is safe.
        self.modal = Some(m);
    }

    fn check(&mut self, c: &nex_core::Check) {
        let th = self.th;
        let bad = c.missing.len() + c.differ.len() + c.gone.len();
        let q = self.card(540.0, if c.finished && bad + c.unread.len() > 0 { 470.0 } else { 250.0 }, t("So với thư mục trên máy", own("Compare with a folder on this PC", "Compare with a folder on this Mac")));
        let (x, w) = (q.x + 24.0, q.w - 48.0);
        self.g.text(&c.path.to_string_lossy(), r(x, q.y + 50.0, w, 22.0), 13.0, Wt::Normal, Al::L, th.sub);
        let y = q.y + 88.0;
        let files = |n: usize| format!("{n} {}", t("file", if n == 1 { "file" } else { "files" }));
        let line = |ui: &mut Ui, s: &str, c: C| {
            ui.g.para(s, r(x, y, w, 48.0), 15.0, Wt::Semi, Al::L, c);
            ui.say(r(x, y, w, 48.0), s);
        };
        if !c.finished {
            let s = if c.total == 0 { t("Đang hỏi Telegram…", "Asking Telegram…").into() } else { format!("{} {} / {}", t("Đang so từng byte:", "Comparing every byte:"), human(c.done), human(c.total)) };
            line(self, &s, th.text);
            let b = r(x, y + 44.0, w, 5.0);
            self.g.round(b, 2.5, th.line);
            self.g.round(r(b.x, b.y, (b.w * c.done as f32 / c.total.max(1) as f32).max(5.0), b.h), 2.5, th.accent);
        } else if !c.error.is_empty() {
            line(self, &c.error, th.danger);
        } else if c.all_there() {
            line(
                self,
                &format!("{} {} ({}) {}", t("Đủ cả", "All"), files(c.ok as usize), human(c.bytes), t("đã nằm trên Telegram, giống hệt bản trên máy.", "are on Telegram and identical to the ones here.")),
                th.ok,
            );
            if c.empty > 0 {
                let s = format!("{} {}", files(c.empty as usize), t("rỗng (0 byte) không tính, vì Telegram không nhận.", "with 0 bytes not counted: Telegram does not accept them."));
                self.g.text(&s, r(x, y + 52.0, w, 20.0), 12.5, Wt::Normal, Al::L, th.sub);
            }
        } else {
            line(self, &format!("{} {}, {} {}", t("Đã đủ", "Safe:"), files(c.ok as usize), t("còn thiếu hoặc khác:", "missing or different:"), files(bad + c.unread.len())), th.danger);
            let area = r(x, y + 40.0, w, q.bottom() - 78.0 - y - 40.0);
            let rows: Vec<(&str, &String)> = [
                (t("Chưa tải lên", "Not uploaded"), &c.missing),
                (t("Khác bản trên máy", "Different"), &c.differ),
                (t("Mất trên Telegram", "Gone from Telegram"), &c.gone),
                (t("Không đọc được", "Cannot be read"), &c.unread),
            ]
            .into_iter()
            .flat_map(|(k, v)| v.iter().map(move |n| (k, n)))
            .collect();
            self.modal_scroll = self.modal_scroll.min((rows.len() as f32 * 26.0 - area.h).max(0.0));
            self.push_clip(area);
            let first = (self.modal_scroll / 26.0) as usize;
            for (i, (k, n)) in rows.iter().enumerate().skip(first).take((area.h / 26.0) as usize + 2) {
                let e = r(area.x, area.y + i as f32 * 26.0 - self.modal_scroll, area.w, 26.0);
                self.g.text(n, r(e.x, e.y, e.w - 150.0, e.h), 13.0, Wt::Normal, Al::L, th.text);
                self.g.text(k, r(e.right() - 145.0, e.y, 145.0, e.h), 12.0, Wt::Normal, Al::R, th.sub);
            }
            self.pop_clip();
        }
        let y = q.bottom() - 58.0;
        self.button(r(q.right() - 114.0, y, 90.0, 38.0), None, t("Đóng", "Close"), bad == 0, false, Act::CloseModal);
        if c.finished && bad > 0 {
            self.button(r(q.x + 24.0, y, 220.0, 38.0), Some(UPLOAD), t("Tải lên phần còn thiếu", "Upload what is missing"), true, false, Act::CheckFix);
        }
    }

    fn settings(&mut self) {
        let th = self.th;
        let q = self.card(600.0, 620.0, t("Cài đặt", "Settings"));
        self.icon_btn(r(q.right() - 50.0, q.y + 16.0, 32.0, 32.0), '\u{E8BB}', t("Đóng", "Close"), Act::CloseModal, th.sub);
        let area = r(q.x, q.y + 60.0, q.w, q.h - 72.0);
        self.modal_scroll = self.modal_scroll.min((self.settings_h - area.h).max(0.0));
        self.push_clip(area);
        let x = q.x + 24.0;
        let w = q.w - 48.0;
        let mut y = area.y - self.modal_scroll;
        let head = |ui: &mut Ui, y: &mut f32, s: &str| {
            ui.say(r(x, *y, w, 24.0), s);
            ui.g.text(s, r(x, *y, w, 24.0), 12.5, Wt::Semi, Al::L, th.sub);
            *y += 30.0;
        };
        head(self, &mut y, t("Giao diện", "Appearance"));
        let cur = self.cfg.theme;
        self.choice(x, y, &[(t(own("Theo Windows", "Theo macOS"), own("Match Windows", "Match macOS")), cur == 0, Act::Theme(0)), (t("Sáng", "Light"), cur == 1, Act::Theme(1)), (t("Tối", "Dark"), cur == 2, Act::Theme(2))]);
        let en = nex_core::lang::is_english();
        self.choice(x + 340.0, y, &[("Tiếng Việt", !en, Act::Lang(false)), ("English", en, Act::Lang(true))]);
        y += 58.0;

        head(self, &mut y, t("Chạy ngầm", "Background"));
        let tray = self.cfg.tray.unwrap_or(true);
        self.switch(
            r(x, y, w, 36.0),
            t(own("Đóng cửa sổ thì vẫn chạy ở khay hệ thống", "Đóng cửa sổ thì vẫn chạy trên thanh menu"), own("Keep running in the system tray when the window is closed", "Keep running in the menu bar when the window is closed")),
            tray,
            Act::Tray(!tray),
        );
        y += 38.0;
        let auto = win::autostart();
        self.switch(r(x, y, w, 36.0), t(own("Mở cùng Windows, ẩn dưới khay", "Mở khi đăng nhập máy, ẩn trên thanh menu"), own("Start with Windows, hidden in the tray", "Open at login, hidden in the menu bar")), auto, Act::Autostart(!auto));
        y += 54.0;

        head(self, &mut y, t("Thư mục tự sao lưu", "Automatic backup"));
        self.g.para(
            t(
                own(
                    "File mới và file đã sửa được tải lên mỗi 5 phút khi NexDrive đang mở hoặc chạy ở khay. Xoá file trên máy không xoá bản trên Telegram.",
                    "File mới và file đã sửa được tải lên mỗi 5 phút khi NexDrive đang mở hoặc chạy trên thanh menu. Xoá file trên máy không xoá bản trên Telegram.",
                ),
                own(
                    "New and changed files are uploaded every 5 minutes while NexDrive is open or in the tray. Deleting a file here does not delete the Telegram copy.",
                    "New and changed files are uploaded every 5 minutes while NexDrive is open or in the menu bar. Deleting a file here does not delete the Telegram copy.",
                ),
            ),
            r(x, y, w, 40.0),
            13.0,
            Wt::Normal,
            Al::L,
            th.sub,
        );
        y += 46.0;
        for b in self.backups.clone() {
            let e = r(x, y, w, 38.0);
            self.g.round(e, 9.0, th.hover);
            self.g.icon(icons::FOLDER, r(e.x + 8.0, e.y, 24.0, e.h), 16.0, WHITE);
            self.g.text(&b.path, r(e.x + 42.0, e.y, e.w - 190.0, e.h), 13.5, Wt::Normal, Al::L, th.text);
            let s = if b.last > 0 { date(b.last) } else { "—".into() };
            self.g.text(&s, r(e.right() - 150.0, e.y, 104.0, e.h), 12.0, Wt::Normal, Al::R, th.sub);
            self.icon_btn(r(e.right() - 36.0, e.y + 4.0, 30.0, 30.0), '\u{E711}', t("Ngừng sao lưu thư mục này", "Stop backing up"), Act::BackupDel(b.id), th.sub);
            y += 44.0;
        }
        self.button(r(x, y, 170.0, 36.0), Some('\u{E710}'), t("Thêm thư mục", "Add folder"), false, false, Act::BackupAdd);
        if !self.backups.is_empty() {
            self.button(r(x + 180.0, y, 150.0, 36.0), Some('\u{E72C}'), t("Quét ngay", "Scan now"), false, false, Act::BackupNow);
        }
        y += 58.0;

        head(self, &mut y, t("Mã hoá đầu cuối", "End-to-end encryption"));
        if self.encrypted {
            self.g.icon('\u{E72E}', r(x, y, 22.0, 24.0), 14.0, th.ok);
            self.g.text(t("Đang bật cho mọi file mới", "On for every new file"), r(x + 30.0, y, w, 24.0), 13.5, Wt::Normal, Al::L, th.text);
            y += 44.0;
        } else {
            self.g.text(
                t("Đang tắt. Telegram đọc được tên và nội dung file của bạn.", "Off. Telegram can see your file names and contents."),
                r(x, y, w - 160.0, 36.0),
                13.5,
                Wt::Normal,
                Al::L,
                th.text,
            );
            self.button(r(x + w - 140.0, y, 140.0, 36.0), Some('\u{E72E}'), t("Bật mã hoá", "Turn on"), false, false, Act::KeyAsk);
            y += 58.0;
        }

        head(self, &mut y, t("Tài khoản", "Accounts"));
        let cur = self.acc.as_ref().map(|a| a.id);
        let accs: Vec<_> = self.slots.iter().map(|s| s.acc.clone()).collect();
        for a in accs {
            let mut s = a.name.clone();
            let n = a.phone.chars().count();
            if n > 5 {
                s += &format!(" · +{}•••{}", a.phone.chars().take(2).collect::<String>(), a.phone.chars().skip(n - 3).collect::<String>());
            }
            let e = r(x, y, w, 38.0);
            let on = cur == Some(a.id);
            self.g.round(e, 9.0, if on { th.sel } else { th.hover });
            self.g.icon('\u{E77B}', r(e.x + 8.0, e.y, 24.0, e.h), 15.0, if on { th.accent } else { th.sub });
            self.g.text(&s, r(e.x + 42.0, e.y, e.w - 180.0, e.h), 13.5, Wt::Normal, Al::L, th.text);
            let tail = if on { t("Đang xem", "On screen") } else { t("Chuyển sang", "Switch to") };
            self.g.text(tail, r(e.right() - 140.0, e.y, 128.0, e.h), 12.5, Wt::Normal, Al::R, if on { th.sub } else { th.accent });
            self.ctl(e, Act::Switch(a.id), Role::RadioButton, &s, Some(on));
            y += 44.0;
        }
        if !self.demo {
            self.button(r(x, y, 170.0, 36.0), Some('\u{E710}'), t("Thêm tài khoản", "Add account"), false, false, Act::AddAccount);
            y += 44.0;
        }
        self.button(r(x, y, 230.0, 36.0), Some('\u{E777}'), t("Dựng lại từ Telegram", "Rebuild from Telegram"), false, false, Act::Rebuild);
        self.button(r(x + 240.0, y, 140.0, 36.0), Some('\u{F3B1}'), t("Đăng xuất", "Sign out"), false, false, Act::LogoutAsk);
        y += 58.0;

        head(self, &mut y, t("Cập nhật", "Updates"));
        let auto = self.cfg.updates.unwrap_or(true);
        self.switch(
            r(x, y, w, 36.0),
            t("Tự tìm và tải bản mới từ GitHub", "Find and download new versions from GitHub"),
            auto,
            Act::AutoUpdate(!auto),
        );
        y += 42.0;
        let mut b = Some((t("Kiểm tra ngay", "Check now").to_string(), Act::UpdateCheck));
        let state = match &self.update {
            update::State::Idle => format!("NexDrive {}", env!("CARGO_PKG_VERSION")),
            update::State::Checking => {
                b = None;
                t("Đang kiểm tra…", "Checking…").into()
            }
            update::State::Latest => format!("NexDrive {} · {}", env!("CARGO_PKG_VERSION"), t("bản mới nhất", "up to date")),
            update::State::Loading(v, n, all) => {
                b = None;
                format!("{} {v}: {} / {}", t("Đang tải", "Downloading"), human(*n), human(*all))
            }
            update::State::Ready(f) => {
                b = Some((t("Cập nhật và mở lại", "Update and restart").into(), Act::UpdateInstall));
                format!("{} {}", t("Đã tải xong bản", "Ready to install:"), f.version)
            }
            update::State::Page(v) => {
                b = Some((t("Mở trang tải", "Open download page").into(), Act::UpdatePage));
                format!("{} {v}", t("Có bản mới", "New version:"))
            }
            update::State::Failed(e) => format!("{}: {e}", t("Không kiểm tra được", "Could not check")),
        };
        self.say(r(x, y, w - 200.0, 36.0), &state);
        self.g.text(&state, r(x, y, w - 200.0, 36.0), 13.5, Wt::Normal, Al::L, th.text);
        if let Some((s, a)) = b {
            self.button(r(x + w - 190.0, y, 190.0, 36.0), None, &s, matches!(a, Act::UpdateInstall), false, a);
        }
        y += 54.0;
        self.g.para(
            &format!(
                "NexDrive {} · {}",
                env!("CARGO_PKG_VERSION"),
                t(
                    "Ứng dụng độc lập dùng Telegram API, không thuộc Telegram. Hãy giữ thêm một bản sao của dữ liệu quan trọng ở nơi khác.",
                    "Independent app using the Telegram API, not affiliated with Telegram. Keep another copy of anything important.",
                )
            ),
            r(x, y, w, 50.0),
            12.0,
            Wt::Normal,
            Al::L,
            th.sub,
        );
        self.settings_h = y + 50.0 - (area.y - self.modal_scroll);
        self.pop_clip();
    }

    pub fn switch(&mut self, q: R, s: &str, on: bool, act: Act) {
        let th = self.th;
        if self.hot(q) {
            self.g.round(r(q.x - 8.0, q.y, q.w + 16.0, q.h), 8.0, th.hover);
        }
        self.g.text(s, r(q.x, q.y, q.w - 60.0, q.h), 13.5, Wt::Normal, Al::L, th.text);
        let b = r(q.right() - 40.0, q.y + (q.h - 20.0) / 2.0, 40.0, 20.0);
        self.g.round(b, 10.0, if on { th.accent } else { th.line });
        self.g.circle(if on { b.right() - 10.0 } else { b.x + 10.0 }, b.y + 10.0, 7.0, WHITE);
        self.ctl(q, act, Role::Switch, s, Some(on));
    }

    pub fn choice(&mut self, x: f32, y: f32, opts: &[(&str, bool, Act)]) {
        let th = self.th;
        let ws: Vec<f32> = opts.iter().map(|o| self.g.width(o.0, 13.0, Wt::Semi) + 26.0).collect();
        let all = r(x, y, ws.iter().sum::<f32>() + 6.0, 36.0);
        self.g.round(all, 9.0, th.hover);
        let mut x = x + 3.0;
        for ((s, on, a), w) in opts.iter().zip(ws) {
            let q = r(x, y + 3.0, w, 30.0);
            if *on {
                self.g.round(q, 7.0, if th.dark { C(0x323B4D, 1.0) } else { WHITE });
                self.g.stroke(q, 7.0, th.line, 1.0);
            }
            self.g.text(s, q, 13.0, if *on { Wt::Semi } else { Wt::Normal }, Al::C, if *on { th.text } else { th.sub });
            self.ctl(q, a.clone(), Role::RadioButton, s, Some(*on));
            x += w;
        }
    }
}
