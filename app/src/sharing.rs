//! Everything on screen about sharing: the list, its dialogs, and the frame around somebody else's share.
use crate::edit::Edit;
use crate::gfx::*;
use crate::icons;
use crate::ui::*;
use crate::win;
use accesskit::Role;
use nex_core::lang::t;
use nex_core::*;

const ROW: f32 = 84.0;

fn files(n: u32) -> String {
    format!("{n} {}", t("file", if n == 1 { "file" } else { "files" }))
}

impl Ui {
    fn share_of(&self, id: &str) -> Option<ShareInfo> {
        self.shares().iter().find(|s| s.share.id == id).cloned()
    }
    pub fn guest_name(&self) -> String {
        self.guests.iter().find(|g| Some(g.who) == self.guest).map_or(String::new(), |g| g.name.clone())
    }

    pub fn share_act(&mut self, a: Act, ids: Vec<Id>) {
        match a {
            Act::Shares => {
                self.set_view(View::Folder(String::new()), 0.0);
                self.sharing = true;
                self.share_scroll = 0.0;
                self.search.set("");
            }
            Act::ShareAsk if !ids.is_empty() => {
                let name = |id: &Id| self.engine.as_ref().and_then(|e| e.inner.store.item(id).ok().flatten()).map(|i| i.name);
                let first = name(&ids[0]).unwrap_or_default();
                let name = match &self.view {
                    _ if ids.len() == 1 => first,
                    View::Folder(f) if !f.is_empty() => name(f).unwrap_or(first),
                    _ => first,
                };
                self.share_ask(ids, name);
            }
            Act::ShareAlbumAsk(id) => {
                let list = self.engine.as_ref().and_then(|e| e.inner.store.list(&View::Album(id.clone()), SortBy::Name, false).ok()).unwrap_or_default();
                let name = self.albums.iter().find(|a| a.id == id).map_or(String::new(), |a| a.name.clone());
                if list.is_empty() {
                    return self.toast(false, t("Bộ sưu tập đang trống", "This collection is empty"), None);
                }
                self.share_ask(list.into_iter().map(|i| i.id).collect(), name);
            }
            Act::ShareKind(v) => self.share_opts(|o| o.album = v),
            Act::ShareFull(v) => self.share_opts(|o| o.full = v),
            Act::ShareDays(v) => self.share_opts(|o| o.days = v),
            Act::ShareApprove(v) => self.share_opts(|o| o.ask = v),
            Act::ShareCopy(id) => {
                if let Some(s) = self.share_of(&id) {
                    win::copy(&s.share.link);
                    self.toast(true, t("Đã sao chép link", "Link copied"), None);
                }
            }
            Act::ShareStopAsk(id) => {
                let Some(s) = self.share_of(&id) else { return };
                let (title, body, yes) = if s.share.kind == ShareKind::Guest {
                    (
                        t("Bỏ khỏi danh sách?", "Remove from the list?"),
                        t("Bạn sẽ rời kênh chia sẻ này. Những gì đã tải hoặc đã lưu vào kho vẫn còn.", "You will leave this share. What you downloaded or saved to your library stays."),
                        t("Bỏ", "Remove"),
                    )
                } else {
                    (
                        t("Ngừng chia sẻ?", "Stop sharing?"),
                        t(
                            "Kênh chia sẻ bị xoá và link hết tác dụng. File trong kho của bạn vẫn còn. Những gì người khác đã tải về thì không lấy lại được.",
                            "The share's channel is deleted and its link stops working. Your own files stay. What others have already downloaded cannot be taken back.",
                        ),
                        t("Ngừng chia sẻ", "Stop sharing"),
                    )
                };
                self.confirm(title, body, yes, Act::ShareStop(id));
            }
            Act::ShareStop(id) => {
                self.modal = None;
                // Its engine has files open in the folder that is about to go.
                self.guests.retain(|g| g.share != id);
                self.send(Cmd::ShareStop(id));
            }
            Act::ShareRetry(id) => self.send(Cmd::ShareRetry(id)),
            Act::ShareOpenAsk => {
                // Whoever comes here usually has just copied the link.
                let link = win::paste().filter(|s| ShareLink::parse(s).is_some()).unwrap_or_default();
                self.fa = Edit::new("https://t.me/+…#nx1…").with(link.trim());
                self.focus = Field::A;
                self.modal = Some(Modal::OpenLink);
            }
            Act::ShareEnter(id) => {
                if let Some(s) = self.share_of(&id) {
                    self.send(Cmd::ShareOpen { link: s.share.link, pass: None });
                }
            }
            Act::ShareExit => {
                if let Some(id) = self.acc.as_ref().map(|a| a.id).filter(|_| self.guest.is_some()) {
                    self.activate(id);
                    self.share_act(Act::Shares, vec![]);
                }
            }
            Act::ShareSave => {
                let Some((home, here)) = self.home().zip(self.engine.clone()).filter(|_| self.guest.is_some()) else { return };
                let ids = if ids.is_empty() { here.inner.store.children("").unwrap_or_default().into_iter().map(|i| i.id).collect() } else { ids };
                if !ids.is_empty() {
                    let name = self.guest_name();
                    self.toast(true, &format!("{} “{name}”", t("Đang lưu vào thư mục", "Saving to the folder")), None);
                    home.save_from(&here, ids, name);
                }
            }
            _ => {}
        }
    }

    fn share_ask(&mut self, ids: Vec<Id>, name: String) {
        self.close_viewer();
        self.fa = Edit::new(t("Tên hiện cho người nhận", "Name the others will see")).with(&name);
        self.fb = Edit::new(t("Mật khẩu (không bắt buộc)", "Password (optional)"));
        self.focus = Field::None;
        self.busy = false;
        self.modal = Some(Modal::Share { ids, opts: ShareOpts { album: true, ..Default::default() } });
    }
    fn share_opts(&mut self, f: impl Fn(&mut ShareOpts)) {
        if let Some(Modal::Share { opts, .. }) = &mut self.modal {
            f(opts);
            if opts.album && self.focus == Field::B {
                self.focus = Field::None;
            }
        }
    }

    pub fn share_submit(&mut self) {
        if self.busy {
            return;
        }
        let text = self.fa.get();
        let c = match &self.modal {
            Some(Modal::Share { ids, opts }) => {
                let mut opts = opts.clone();
                opts.pass = if opts.album { String::new() } else { self.fb.get() };
                Cmd::Share { ids: ids.clone(), name: text, opts }
            }
            Some(Modal::OpenLink) if !text.trim().is_empty() => Cmd::ShareOpen { link: text, pass: None },
            Some(Modal::SharePass { link, .. }) if !text.is_empty() => Cmd::ShareOpen { link: link.clone(), pass: Some(text) },
            _ => return,
        };
        self.busy = true;
        self.send(c);
    }

    // ---- the list ----

    pub fn shares_nav(&mut self, y: f32) {
        let th = self.th;
        let q = r(10.0, y, SW - 20.0, 34.0);
        let s = t("Chia sẻ", "Shared");
        if self.sharing || self.hot(q) {
            self.g.round(q, 8.0, if self.sharing { th.sel } else { th.hover });
        }
        self.g.icon(icons::PEOPLE, r(q.x + 8.0, q.y, 22.0, q.h), 15.0, th.accent);
        self.g.text(s, r(q.x + 38.0, q.y, q.w - 80.0, q.h), 13.5, if self.sharing { Wt::Semi } else { Wt::Normal }, Al::L, th.text);
        let n = self.shares().len();
        if n > 0 {
            self.g.text(&n.to_string(), r(q.x, q.y, q.w - 10.0, q.h), 12.0, Wt::Normal, Al::R, th.sub);
        }
        self.ctl(q, Act::Shares, Role::Tab, s, Some(self.sharing));
    }

    pub fn shares_bar(&mut self) {
        let th = self.th;
        let s = t("Chia sẻ", "Shared");
        let q = r(SW + 16.0, TB + 11.0, 300.0, 32.0);
        self.g.text(s, r(q.x + 7.0, q.y, q.w, q.h), 17.0, Wt::Semi, Al::L, th.text);
        self.say(q, s);
        self.button(r(self.w - 236.0, TB + 9.0, 220.0, 36.0), Some(icons::LINK), t("Mở link được chia sẻ", "Open a shared link"), true, false, Act::ShareOpenAsk);
    }

    pub fn draw_shares(&mut self) {
        let th = self.th;
        let c = self.content();
        self.on(c, Act::Blank);
        let (guest, mine): (Vec<_>, Vec<_>) = self.shares().iter().cloned().partition(|s| s.share.kind == ShareKind::Guest);
        if guest.is_empty() && mine.is_empty() {
            let (cx, y) = (c.x + c.w / 2.0, c.y + c.h * 0.22);
            self.g.icon(icons::PEOPLE, r(cx - 50.0, y - 50.0, 100.0, 100.0), 84.0, th.accent);
            let a = t("Chưa chia sẻ gì", "Nothing is shared yet");
            let b = t(
                "Bấm chuột phải vào thư mục hoặc file rồi chọn “Chia sẻ…”. Người nhận chỉ cần Telegram để xem album ảnh.",
                "Right-click a folder or file and choose “Share…”. To look at a photo album, people only need Telegram.",
            );
            self.g.text(a, r(c.x, y + 66.0, c.w, 28.0), 18.0, Wt::Semi, Al::C, th.text);
            self.g.para(b, r(cx - 260.0, y + 100.0, 520.0, 60.0), 13.5, Wt::Normal, Al::C, th.sub);
            return self.say(r(c.x, y + 66.0, c.w, 80.0), &format!("{a}. {b}"));
        }
        let groups = [(t("Được chia sẻ với tôi", "Shared with me"), guest), (t("Tôi chia sẻ", "Shared by me"), mine)];
        let all: f32 = groups.iter().filter(|g| !g.1.is_empty()).map(|g| 40.0 + g.1.len() as f32 * ROW).sum::<f32>() + 24.0;
        self.share_scroll = self.share_scroll.min((all - c.h).max(0.0));
        self.push_clip(c);
        let mut y = c.y - self.share_scroll;
        for (head, list) in groups {
            if list.is_empty() {
                continue;
            }
            self.g.text(head, r(c.x + 24.0, y + 6.0, 400.0, 30.0), 13.0, Wt::Semi, Al::L, th.sub);
            y += 40.0;
            for s in list {
                if y > c.y - ROW && y < c.bottom() {
                    self.share_row(&s, r(c.x + 16.0, y, c.w - 32.0, ROW - 8.0));
                }
                y += ROW;
            }
        }
        self.pop_clip();
    }

    fn share_row(&mut self, i: &ShareInfo, q: R) {
        let th = self.th;
        let s = &i.share;
        let guest = s.kind == ShareKind::Guest;
        self.g.round(q, 12.0, th.card);
        if guest && self.hot(q) {
            self.g.round(q, 12.0, th.hover);
        }
        self.g.stroke(q, 12.0, th.line, 1.0);
        let icon = match s.kind {
            ShareKind::Album => icons::SEND,
            ShareKind::Link => icons::LOCK,
            ShareKind::Guest => icons::PEOPLE,
        };
        if guest {
            self.ctl(q, Act::ShareEnter(s.id.clone()), Role::Button, &s.name, None);
        }
        self.g.icon(icon, r(q.x + 12.0, q.y, 44.0, q.h), 28.0, th.accent);
        let busy = !guest && !s.ready && i.error.is_empty() && i.total > 0;
        let mut bad = false;
        let sub = if !i.error.is_empty() {
            bad = true;
            i.error.clone()
        } else if busy {
            format!("{} {} / {} · {} / {}", t("Đang đưa lên", "Posting"), i.done, i.total, human(i.done_bytes), human(i.bytes))
        } else if !s.ready {
            if guest { t("Người chia sẻ vẫn đang đưa file lên", "The owner is still adding files") } else { t("Đang được đưa lên từ thiết bị khác", "Being posted by another device") }.into()
        } else {
            let mut v = vec![files(s.files), human(s.bytes)];
            match s.kind {
                ShareKind::Album => v.push(t("Album Telegram", "Telegram album").into()),
                ShareKind::Link => v.push(if s.locked { t("Link NexDrive, có mật khẩu", "NexDrive link with password") } else { t("Link NexDrive", "NexDrive link") }.into()),
                ShareKind::Guest => {}
            }
            if s.skipped > 0 {
                v.push(format!("{} {}", files(s.skipped), t("không gửi được", "left out")));
            }
            if s.until > 0 {
                let over = s.until < now();
                v.push(if over { t("link đã hết hạn", "link expired").into() } else { format!("{} {}", t("link hết hạn", "link expires"), date(s.until)) });
            }
            v.join(" · ")
        };
        let mut x = q.right() - 12.0;
        let mut b = |ui: &mut Ui, w: f32, icon: char, s: &str, act: Act| {
            x -= w;
            ui.button(r(x, q.y + (q.h - 34.0) / 2.0, w, 34.0), Some(icon), s, false, false, act);
            x -= 8.0;
        };
        let stop = if guest { t("Bỏ", "Remove") } else { t("Ngừng", "Stop") };
        b(self, 96.0, '\u{E711}', stop, Act::ShareStopAsk(s.id.clone()));
        if !guest {
            b(self, 152.0, icons::LINK, t("Sao chép link", "Copy link"), Act::ShareCopy(s.id.clone()));
        }
        if bad {
            b(self, 104.0, '\u{E72C}', t("Thử lại", "Retry"), Act::ShareRetry(s.id.clone()));
        }
        let w = (x - q.x - 68.0).max(0.0);
        self.g.text(&s.name, r(q.x + 64.0, q.y + 15.0, w, 22.0), 14.5, Wt::Semi, Al::L, th.text);
        self.g.text(&sub, r(q.x + 64.0, q.y + 38.0, w, 20.0), 12.5, Wt::Normal, Al::L, if bad { th.danger } else { th.sub });
        self.say(r(q.x + 64.0, q.y + 12.0, w, 48.0), &format!("{}. {sub}", s.name));
        if busy {
            let b = r(q.x + 64.0, q.y + 62.0, w, 4.0);
            let p = (i.done_bytes as f32 / i.bytes.max(1) as f32).min(1.0);
            self.g.round(b, 2.0, th.line);
            self.g.round(r(b.x, b.y, (b.w * p).max(4.0), b.h), 2.0, th.accent);
        }
    }

    // ---- inside somebody's share ----

    pub fn guest_sidebar(&mut self) {
        let th = self.th;
        self.button(r(14.0, TB + 8.0, SW - 28.0, 40.0), Some('\u{E72B}'), t("Về kho của tôi", "Back to my library"), true, false, Act::ShareExit);
        let mut y = TB + 62.0;
        self.nav(y, icons::FOLDER, t("Tất cả file", "All files"), View::Folder(String::new()), "", None);
        y += 36.0;
        self.nav(y, icons::IMAGE, t("Ảnh & video", "Photos & videos"), View::Photos, "", None);
        y += 54.0;
        self.g.text(t("Được chia sẻ với bạn", "Shared with you"), r(20.0, y, SW - 40.0, 20.0), 12.0, Wt::Semi, Al::L, th.sub);
        let name = self.guest_name();
        let h = self.g.para(&name, r(20.0, y + 24.0, SW - 40.0, 66.0), 15.0, Wt::Semi, Al::L, th.text).min(66.0);
        let s = format!("{} · {}", files(self.stats.files as u32), human(self.stats.bytes));
        self.g.text(&s, r(20.0, y + 30.0 + h, SW - 40.0, 20.0), 12.5, Wt::Normal, Al::L, th.sub);
        self.say(r(20.0, y, SW - 40.0, 50.0 + h), &format!("{name}. {s}"));
        if self.stats.files > 0 {
            self.button(r(14.0, y + 62.0 + h, SW - 28.0, 38.0), Some(UPLOAD), t("Lưu vào kho của tôi", "Save to my library"), false, false, Act::ShareSave);
            self.g.para(
                t("Lưu ngay, không phải tải về rồi tải lên lại. Vẫn còn khi họ ngừng chia sẻ.", "Saved at once, without downloading anything. It stays when they stop sharing."),
                r(20.0, y + 108.0 + h, SW - 40.0, 60.0),
                12.0,
                Wt::Normal,
                Al::L,
                th.sub,
            );
        }
    }

    // ---- dialogs ----

    fn option_card(&mut self, q: R, icon: char, title: &str, body: &str, on: bool, act: Act) {
        let th = self.th;
        self.g.round(q, 12.0, if on { th.sel } else { th.hover });
        self.g.stroke(q, 12.0, if on { th.accent } else { th.line }, if on { 2.0 } else { 1.0 });
        self.g.icon(icon, r(q.x + 14.0, q.y + 12.0, 30.0, 30.0), 26.0, th.accent);
        self.g.text(title, r(q.x + 54.0, q.y + 12.0, q.w - 62.0, 30.0), 14.5, Wt::Semi, Al::L, th.text);
        self.g.para(body, r(q.x + 14.0, q.y + 50.0, q.w - 28.0, q.h - 54.0), 12.5, Wt::Normal, Al::L, th.sub);
        self.ctl(q, act, Role::RadioButton, &format!("{title}. {body}"), Some(on));
    }

    pub fn share_form(&mut self, o: &ShareOpts, n: usize) {
        let th = self.th;
        let title = if n == 1 { t("Chia sẻ", "Share").to_string() } else { format!("{} {n} {}", t("Chia sẻ", "Share"), t("mục", "items")) };
        let q = self.card(600.0, 484.0, &title);
        let (x, w) = (q.x + 24.0, q.w - 48.0);
        let mut y = q.y + 58.0;
        let cw = (w - 12.0) / 2.0;
        self.option_card(
            r(x, y, cw, 122.0),
            icons::SEND,
            t("Album Telegram", "Telegram album"),
            t("Ai có Telegram cũng xem được ngay, cả iPhone. Không mã hoá: Telegram và người có link đọc được.", "Anybody with Telegram can look at it, iPhone too. Not encrypted: Telegram and everyone with the link can see it."),
            o.album,
            Act::ShareKind(true),
        );
        self.option_card(
            r(x + cw + 12.0, y, cw, 122.0),
            icons::LOCK,
            t("Link NexDrive", "NexDrive link"),
            t("File gốc, được mã hoá. Người nhận mở bằng app NexDrive trên Windows, macOS hoặc Android.", "Original files, encrypted. People open it in the NexDrive app for Windows, macOS or Android."),
            !o.album,
            Act::ShareKind(false),
        );
        y += 138.0;
        self.input(r(x, y, w, 42.0), Field::A);
        y += 54.0;
        if o.album {
            self.switch(r(x, y, w, 42.0), t("Gửi ảnh gốc dạng file (lâu hơn, giữ nguyên chất lượng)", "Send original photos as files (slower, full quality)"), o.full, Act::ShareFull(!o.full));
        } else {
            self.input(r(x, y, w, 42.0), Field::B);
        }
        y += 54.0;
        self.g.text(t("Link hết hạn", "Link expires"), r(x, y, 160.0, 36.0), 13.5, Wt::Normal, Al::L, th.text);
        let days = [(0, t("Không", "Never")), (1, t("1 ngày", "1 day")), (7, t("7 ngày", "7 days")), (30, t("30 ngày", "30 days"))];
        let opts: Vec<_> = days.iter().map(|(d, s)| (*s, o.days == *d, Act::ShareDays(*d))).collect();
        let cw: f32 = opts.iter().map(|o| self.g.width(o.0, 13.0, Wt::Semi) + 26.0).sum::<f32>() + 6.0;
        self.choice(x + w - cw, y, &opts);
        y += 44.0;
        self.switch(r(x, y, w, 38.0), t("Tôi duyệt từng người trong Telegram", "I approve everyone in Telegram first"), o.ask, Act::ShareApprove(!o.ask));
        let yes = if self.busy { t("Đang tạo link…", "Creating the link…") } else { t("Tạo link", "Create link") };
        self.buttons(q, yes, false);
    }

    pub fn share_link(&mut self, id: &str) {
        let th = self.th;
        let Some(i) = self.share_of(id) else { return };
        let s = &i.share;
        let q = self.card(540.0, 306.0, t("Link đã sẵn sàng", "The link is ready"));
        let (x, w) = (q.x + 24.0, q.w - 48.0);
        let b = r(x, q.y + 60.0, w, 44.0);
        self.g.round(b, 9.0, th.hover);
        self.g.stroke(b, 9.0, th.line, 1.0);
        self.g.text(&s.link, b.inset(10.0), 13.5, Wt::Normal, Al::L, th.text);
        self.say(b, &s.link);
        let note = match (s.kind, s.locked) {
            (ShareKind::Album, _) => t("Gửi link này cho người nhận. Họ bấm vào là Telegram mở album.", "Send this link. When people tap it, Telegram opens the album.").to_string(),
            (_, true) => t(
                "Gửi link này cho người nhận, còn mật khẩu thì gửi qua đường khác. Họ mở NexDrive, vào Chia sẻ rồi chọn “Mở link được chia sẻ”.",
                "Send this link, and the password some other way. People open NexDrive, go to Shared and choose “Open a shared link”.",
            )
            .into(),
            _ => t(
                "Ai có nguyên cả link này đều xem được. Họ mở NexDrive, vào Chia sẻ rồi chọn “Mở link được chia sẻ”.",
                "Everyone who has this whole link can see the files. They open NexDrive, go to Shared and choose “Open a shared link”.",
            )
            .into(),
        };
        self.say(r(x, b.bottom() + 12.0, w, 66.0), &note);
        self.g.para(&note, r(x, b.bottom() + 12.0, w, 66.0), 13.5, Wt::Normal, Al::L, th.sub);
        let y = b.bottom() + 88.0;
        let state = if !i.error.is_empty() {
            i.error.clone()
        } else if s.ready {
            format!("{} {}", t("Đã đưa lên đủ", "Everything is there:"), files(s.files))
        } else {
            format!("{} {} / {}. {}", t("Đang đưa file lên:", "Posting files:"), i.done, i.total, t("Cứ gửi link trước cũng được.", "You can already send the link."))
        };
        self.say(r(x, y, w, 24.0), &state);
        self.g.text(&state, r(x, y, w, 24.0), 13.0, Wt::Semi, Al::L, if !i.error.is_empty() { th.danger } else if s.ready { th.ok } else { th.text });
        let y = q.bottom() - 58.0;
        self.button(r(q.right() - 24.0 - 170.0, y, 170.0, 38.0), Some(icons::LINK), t("Sao chép link", "Copy link"), true, false, Act::ShareCopy(id.into()));
        self.button(r(q.right() - 24.0 - 170.0 - 100.0, y, 90.0, 38.0), None, t("Đóng", "Close"), false, false, Act::CloseModal);
    }

    pub fn share_open_form(&mut self) {
        let th = self.th;
        let q = self.card(520.0, 244.0, t("Mở link được chia sẻ", "Open a shared link"));
        let (x, w) = (q.x + 24.0, q.w - 48.0);
        let s = t("Dán nguyên link bạn nhận được, kể cả phần sau dấu #.", "Paste the whole link you were given, including the part after the #.");
        self.say(r(x, q.y + 56.0, w, 24.0), s);
        self.g.text(s, r(x, q.y + 56.0, w, 24.0), 13.5, Wt::Normal, Al::L, th.sub);
        self.input(r(x, q.y + 94.0, w, 42.0), Field::A);
        self.buttons(q, if self.busy { t("Đang mở…", "Opening…") } else { t("Mở", "Open") }, false);
    }

    pub fn share_pass_form(&mut self, wrong: bool) {
        let th = self.th;
        let q = self.card(440.0, 244.0, t("Link này có mật khẩu", "This link has a password"));
        let (x, w) = (q.x + 24.0, q.w - 48.0);
        let s = t("Hỏi mật khẩu từ người đã gửi link cho bạn.", "Ask the person who sent you the link.");
        self.say(r(x, q.y + 56.0, w, 24.0), s);
        self.g.text(s, r(x, q.y + 56.0, w, 24.0), 13.5, Wt::Normal, Al::L, th.sub);
        self.input(r(x, q.y + 90.0, w, 42.0), Field::A);
        if wrong && !self.busy {
            let e = t("Mật khẩu không đúng", "Wrong password");
            self.say(r(x, q.y + 138.0, w, 22.0), e);
            self.g.text(e, r(x, q.y + 138.0, w, 22.0), 13.0, Wt::Normal, Al::L, th.danger);
        }
        self.buttons(q, if self.busy { t("Đang mở…", "Opening…") } else { t("Mở", "Open") }, false);
    }
}
