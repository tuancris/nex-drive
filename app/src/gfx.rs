//! Thin layer over Direct2D/DirectWrite. All coordinates are in DIPs.
use std::collections::HashMap;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::*;
use windows_numerics::Vector2;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
pub fn r(x: f32, y: f32, w: f32, h: f32) -> R {
    R { x, y, w, h }
}
impl R {
    pub fn has(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    pub fn inset(&self, d: f32) -> R {
        r(self.x + d, self.y + d, (self.w - 2.0 * d).max(0.0), (self.h - 2.0 * d).max(0.0))
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn hits(&self, o: &R) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.right(), bottom: self.bottom() }
    }
}

/// 0xRRGGBB plus opacity.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct C(pub u32, pub f32);
impl C {
    pub fn a(self, a: f32) -> C {
        C(self.0, self.1 * a)
    }
    fn d2d(self) -> D2D1_COLOR_F {
        let f = |s: u32| ((self.0 >> s) & 255) as f32 / 255.0;
        D2D1_COLOR_F { r: f(16), g: f(8), b: f(0), a: self.1 }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Al {
    L,
    C,
    R,
}
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Wt {
    Normal,
    Semi,
    Bold,
    Icon,
}

#[derive(PartialEq, Eq, Hash)]
struct Key {
    text: String,
    size: u32,
    wt: Wt,
    w: u32,
    h: u32,
    al: Al,
    wrap: bool,
}

pub struct Pixels {
    pub w: u32,
    pub h: u32,
    /// BGRA with premultiplied alpha.
    pub data: Vec<u8>,
}

/// Icon code for uploads, see [`Gfx::upload_icon`].
pub const UPLOAD: char = '\u{E898}';

pub struct Gfx {
    d2d: ID2D1Factory,
    upload: Option<ID2D1PathGeometry>,
    dw: IDWriteFactory,
    hwnd: HWND,
    rt: Option<(ID2D1HwndRenderTarget, ID2D1SolidColorBrush)>,
    formats: HashMap<(u32, Wt), IDWriteTextFormat>,
    layouts: HashMap<Key, IDWriteTextLayout>,
    text_font: HSTRING,
    icon_font: HSTRING,
    pub dpi: f32,
    /// Incremented each time the device is recreated; older bitmaps are no longer usable.
    pub epoch: u32,
}

impl Gfx {
    pub fn new(hwnd: HWND, dpi: f32) -> Result<Self> {
        unsafe {
            let d2d = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut fonts = None;
            dw.GetSystemFontCollection(&mut fonts, false)?;
            let fonts = fonts.unwrap();
            let pick = |names: &[&str]| -> HSTRING {
                for n in names {
                    let (mut i, mut ok) = (0, BOOL(0));
                    if fonts.FindFamilyName(&HSTRING::from(*n), &mut i, &mut ok).is_ok() && ok.as_bool() {
                        return HSTRING::from(*n);
                    }
                }
                HSTRING::from("Segoe UI")
            };
            Ok(Gfx {
                upload: None,
                text_font: pick(&["Segoe UI Variable Text", "Segoe UI"]),
                icon_font: pick(&["Segoe Fluent Icons", "Segoe MDL2 Assets"]),
                d2d,
                dw,
                hwnd,
                rt: None,
                formats: HashMap::new(),
                layouts: HashMap::new(),
                dpi,
                epoch: 0,
            })
        }
    }

    fn px(&self) -> D2D_SIZE_U {
        let mut c = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut c);
        }
        D2D_SIZE_U { width: (c.right.max(1)) as u32, height: (c.bottom.max(1)) as u32 }
    }
    pub fn size(&self) -> (f32, f32) {
        let s = self.px();
        (s.width as f32 * 96.0 / self.dpi, s.height as f32 * 96.0 / self.dpi)
    }
    pub fn resize(&mut self) {
        let s = self.px();
        if let Some((rt, _)) = &self.rt
            && unsafe { rt.Resize(&s) }.is_err()
        {
            self.rt = None;
        }
    }
    pub fn set_dpi(&mut self, dpi: f32) {
        self.dpi = dpi;
        if let Some((rt, _)) = &self.rt {
            unsafe { rt.SetDpi(dpi, dpi) }
        }
    }

    /// Frees the device; the next frame creates it again.
    pub fn release(&mut self) {
        self.rt = None;
        self.layouts.clear();
    }

    pub fn begin(&mut self, bg: C) -> Result<()> {
        unsafe {
            if self.rt.is_none() {
                let p = D2D1_RENDER_TARGET_PROPERTIES {
                    pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE },
                    dpiX: self.dpi,
                    dpiY: self.dpi,
                    // Lets debug builds read the frame back, see `shot`.
                    usage: if cfg!(debug_assertions) { D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE } else { D2D1_RENDER_TARGET_USAGE_NONE },
                    ..Default::default()
                };
                let h = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                    hwnd: self.hwnd,
                    pixelSize: self.px(),
                    presentOptions: D2D1_PRESENT_OPTIONS_NONE,
                };
                let rt = self.d2d.CreateHwndRenderTarget(&p, &h)?;
                rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                let b = rt.CreateSolidColorBrush(&bg.d2d(), None)?;
                self.rt = Some((rt, b));
                self.epoch += 1;
            }
            let rt = self.t();
            rt.BeginDraw();
            rt.Clear(Some(&bg.d2d()));
        }
        Ok(())
    }
    /// `false` if the device was lost and the frame must be redrawn.
    pub fn end(&mut self) -> bool {
        if self.layouts.len() > 3000 {
            self.layouts.clear();
        }
        #[cfg(debug_assertions)]
        self.shot();
        if unsafe { self.t().EndDraw(None, None) }.is_err() {
            self.rt = None;
            return false;
        }
        true
    }
    /// For UI tests on a hidden desktop, where Windows does not compose windows and screen capture is blank:
    /// when `NEXDRIVE_SHOT` names an empty file, the frame is written there as width, height and BGRA rows.
    #[cfg(debug_assertions)]
    fn shot(&self) {
        use windows::Win32::Graphics::Gdi::*;
        let Some(path) = std::env::var_os("NEXDRIVE_SHOT") else { return };
        if std::fs::metadata(&path).is_ok_and(|m| m.len() == 0) {
            let D2D_SIZE_U { width: w, height: h } = self.px();
            let read = || -> Result<Vec<u8>> {
                unsafe {
                    let t: ID2D1GdiInteropRenderTarget = self.t().cast()?;
                    let dc = t.GetDC(D2D1_DC_INITIALIZE_MODE_COPY)?;
                    let mut bi = BITMAPINFO::default();
                    bi.bmiHeader = BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: w as i32,
                        biHeight: -(h as i32),
                        biPlanes: 1,
                        biBitCount: 32,
                        ..Default::default()
                    };
                    let (mem, mut bits) = (CreateCompatibleDC(Some(dc)), std::ptr::null_mut());
                    let bmp = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0)?;
                    let old = SelectObject(mem, bmp.into());
                    let done = BitBlt(mem, 0, 0, w as i32, h as i32, Some(dc), 0, 0, SRCCOPY);
                    let _ = GdiFlush();
                    let px = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec();
                    SelectObject(mem, old);
                    let _ = DeleteObject(bmp.into());
                    let _ = DeleteDC(mem);
                    t.ReleaseDC(None)?;
                    done.map(|_| px)
                }
            };
            match read() {
                Ok(px) => drop(std::fs::write(path, [&w.to_le_bytes()[..], &h.to_le_bytes(), &px].concat())),
                Err(e) => eprintln!("shot: {e}"),
            }
        }
    }
    fn t(&self) -> &ID2D1HwndRenderTarget {
        &self.rt.as_ref().expect("call begin first").0
    }
    fn br(&self, c: C) -> &ID2D1SolidColorBrush {
        let b = &self.rt.as_ref().expect("call begin first").1;
        unsafe { b.SetColor(&c.d2d()) }
        b
    }

    pub fn fill(&self, q: R, c: C) {
        unsafe { self.t().FillRectangle(&q.d2d(), self.br(c)) }
    }
    pub fn round(&self, q: R, rad: f32, c: C) {
        unsafe { self.t().FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: q.d2d(), radiusX: rad, radiusY: rad }, self.br(c)) }
    }
    pub fn stroke(&self, q: R, rad: f32, c: C, w: f32) {
        let q = q.inset(w / 2.0);
        unsafe {
            self.t().DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: q.d2d(), radiusX: rad, radiusY: rad }, self.br(c), w, None)
        }
    }
    pub fn line(&self, x1: f32, y1: f32, x2: f32, y2: f32, c: C, w: f32) {
        unsafe { self.t().DrawLine(Vector2 { X: x1, Y: y1 }, Vector2 { X: x2, Y: y2 }, self.br(c), w, None) }
    }
    pub fn circle(&self, x: f32, y: f32, rad: f32, c: C) {
        unsafe { self.t().FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: rad, radiusY: rad }, self.br(c)) }
    }
    pub fn shadow(&self, q: R, rad: f32, depth: f32, alpha: f32) {
        for i in (1..=10).rev() {
            let d = depth * i as f32 / 10.0;
            let s = r(q.x - d, q.y - d + depth * 0.35, q.w + 2.0 * d, q.h + 2.0 * d);
            self.round(s, rad + d, C(0, alpha / 26.0));
        }
    }
    pub fn gradient(&self, q: R, rad: f32, a: C, b: C) {
        unsafe {
            let stops = [
                D2D1_GRADIENT_STOP { position: 0.0, color: a.d2d() },
                D2D1_GRADIENT_STOP { position: 1.0, color: b.d2d() },
            ];
            let Ok(s) = self.t().CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) else { return };
            let p = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: q.x, Y: q.y },
                endPoint: Vector2 { X: q.right(), Y: q.bottom() },
            };
            if let Ok(g) = self.t().CreateLinearGradientBrush(&p, None, &s) {
                self.t().FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: q.d2d(), radiusX: rad, radiusY: rad }, &g);
            }
        }
    }
    pub fn clip(&self, q: R) {
        unsafe { self.t().PushAxisAlignedClip(&q.d2d(), D2D1_ANTIALIAS_MODE_ALIASED) }
    }
    pub fn unclip(&self) {
        unsafe { self.t().PopAxisAlignedClip() }
    }

    fn layout(&mut self, text: &str, size: f32, wt: Wt, w: f32, h: f32, al: Al, wrap: bool) -> Option<IDWriteTextLayout> {
        let k = Key { text: text.into(), size: size.to_bits(), wt, w: w.to_bits(), h: h.to_bits(), al, wrap };
        if let Some(l) = self.layouts.get(&k) {
            return Some(l.clone());
        }
        unsafe {
            if !self.formats.contains_key(&(k.size, wt)) {
                let weight = match wt {
                    Wt::Normal | Wt::Icon => DWRITE_FONT_WEIGHT_NORMAL,
                    Wt::Semi => DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    Wt::Bold => DWRITE_FONT_WEIGHT_BOLD,
                };
                let font = if wt == Wt::Icon { &self.icon_font } else { &self.text_font };
                let f = self
                    .dw
                    .CreateTextFormat(font, None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("vi-vn"))
                    .ok()?;
                self.formats.insert((k.size, wt), f);
            }
            let f = &self.formats[&(k.size, wt)];
            let u: Vec<u16> = text.encode_utf16().collect();
            let l = self.dw.CreateTextLayout(&u, f, w.max(0.0), h.max(0.0)).ok()?;
            let _ = l.SetTextAlignment(match al {
                Al::L => DWRITE_TEXT_ALIGNMENT_LEADING,
                Al::C => DWRITE_TEXT_ALIGNMENT_CENTER,
                Al::R => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            if wrap {
                let _ = l.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            } else {
                let _ = l.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let _ = l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            }
            if wt != Wt::Icon
                && let Ok(sign) = self.dw.CreateEllipsisTrimmingSign(f)
            {
                let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                let _ = l.SetTrimming(&t, &sign);
            }
            self.layouts.insert(k, l.clone());
            Some(l)
        }
    }

    /// One line, vertically centered, truncated with an ellipsis.
    pub fn text(&mut self, s: &str, q: R, size: f32, wt: Wt, al: Al, c: C) {
        if let Some(l) = self.layout(s, size, wt, q.w, q.h, al, false) {
            unsafe {
                self.t().DrawTextLayout(Vector2 { X: q.x, Y: q.y }, &l, self.br(c), D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT)
            }
        }
    }
    /// Multiple lines, aligned to the top. Returns the actual height.
    pub fn para(&mut self, s: &str, q: R, size: f32, wt: Wt, al: Al, c: C) -> f32 {
        let Some(l) = self.layout(s, size, wt, q.w, q.h, al, true) else { return 0.0 };
        unsafe {
            self.t().DrawTextLayout(Vector2 { X: q.x, Y: q.y }, &l, self.br(c), D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT)
        }
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = l.GetMetrics(&mut m);
        }
        m.height
    }
    /// Solid cloud with an arrow cut out of it. The font only has a thin arrow under a bar.
    fn upload_icon(&mut self, q: R, size: f32, c: C) {
        if self.upload.is_none() {
            self.upload = unsafe { self.cloud() }.ok();
        }
        let Some(g) = &self.upload else { return };
        let k = size / 24.0;
        let m = windows_numerics::Matrix3x2 {
            M11: k,
            M12: 0.0,
            M21: 0.0,
            M22: k,
            M31: q.x + (q.w - size) / 2.0,
            M32: q.y + (q.h - size) / 2.0,
        };
        unsafe {
            self.t().SetTransform(&m);
            self.t().FillGeometry(g, self.br(c), None);
            self.t().SetTransform(&windows_numerics::Matrix3x2::identity());
        }
    }
    /// Drawn on a 24 x 24 grid.
    unsafe fn cloud(&self) -> Result<ID2D1PathGeometry> {
        let v = |x: f32, y: f32| Vector2 { X: x, Y: y };
        unsafe {
            let g = self.d2d.CreatePathGeometry()?;
            let s = g.Open()?;
            s.SetFillMode(D2D1_FILL_MODE_ALTERNATE);
            let arc = |x, y, rad| {
                s.AddArc(&D2D1_ARC_SEGMENT {
                    point: v(x, y),
                    size: D2D_SIZE_F { width: rad, height: rad },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: D2D1_ARC_SIZE_SMALL,
                })
            };
            s.BeginFigure(v(6.2, 20.0), D2D1_FIGURE_BEGIN_FILLED);
            arc(1.0, 14.6, 5.4);
            arc(5.3, 9.2, 5.5);
            arc(12.0, 4.0, 7.0);
            arc(18.9, 10.2, 7.0);
            arc(23.0, 15.1, 4.9);
            arc(18.1, 20.0, 4.9);
            s.EndFigure(D2D1_FIGURE_END_CLOSED);
            s.BeginFigure(v(12.0, 8.2), D2D1_FIGURE_BEGIN_FILLED);
            s.AddLines(&[v(16.4, 12.8), v(13.3, 12.8), v(13.3, 17.0), v(10.7, 17.0), v(10.7, 12.8), v(7.6, 12.8)]);
            s.EndFigure(D2D1_FIGURE_END_CLOSED);
            s.Close()?;
            Ok(g)
        }
    }
    pub fn icon(&mut self, g: char, q: R, size: f32, c: C) {
        if g == UPLOAD {
            return self.upload_icon(q, size * 1.3, c);
        }
        if let Some(l) = self.layout(g.encode_utf8(&mut [0; 4]), size, Wt::Icon, q.w, q.h, Al::C, false) {
            unsafe { self.t().DrawTextLayout(Vector2 { X: q.x, Y: q.y }, &l, self.br(c), D2D1_DRAW_TEXT_OPTIONS_NONE) }
        }
    }
    pub fn width(&mut self, s: &str, size: f32, wt: Wt) -> f32 {
        let Some(l) = self.layout(s, size, wt, 4096.0, 40.0, Al::L, false) else { return 0.0 };
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = l.GetMetrics(&mut m);
        }
        m.widthIncludingTrailingWhitespace
    }

    pub fn bitmap(&self, p: &Pixels) -> Option<ID2D1Bitmap> {
        let f = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let s = D2D_SIZE_U { width: p.w, height: p.h };
        unsafe { self.rt.as_ref()?.0.CreateBitmap(s, Some(p.data.as_ptr() as _), p.w * 4, &f).ok() }
    }
    pub fn image(&self, b: &ID2D1Bitmap, q: R, alpha: f32) {
        unsafe { self.t().DrawBitmap(b, Some(&q.d2d()), alpha, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None) }
    }
    /// Image that fills a rounded frame, cropping the excess.
    pub fn cover(&self, b: &ID2D1Bitmap, q: R, rad: f32) {
        unsafe {
            let s = b.GetSize();
            let k = (q.w / s.width).max(q.h / s.height);
            let Ok(br) = self.t().CreateBitmapBrush(b, None, None) else { return };
            br.SetInterpolationMode(D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
            br.SetTransform(&windows_numerics::Matrix3x2 {
                M11: k,
                M12: 0.0,
                M21: 0.0,
                M22: k,
                M31: q.x + (q.w - s.width * k) / 2.0,
                M32: q.y + (q.h - s.height * k) / 2.0,
            });
            self.t().FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: q.d2d(), radiusX: rad, radiusY: rad }, &br);
        }
    }
}
