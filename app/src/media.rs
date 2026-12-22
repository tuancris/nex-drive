//! Ảnh thu nhỏ qua Shell (có cả video, PDF, Office), giải mã qua WIC, bọc khoá bằng DPAPI.
use crate::gfx::Pixels;
use std::path::Path;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{DeleteObject, HPALETTE};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::core::*;

fn com() {
    // Gọi lại nhiều lần trên cùng luồng là vô hại.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}
fn wic() -> Result<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

/// JPEG cạnh dài tối đa 320px, hoặc `None` nếu Windows không biết xem trước loại file này.
pub fn thumbnail(p: &Path) -> Option<Vec<u8>> {
    com();
    // Shell không nhận đường dẫn có dấu `/`.
    let p = &std::path::absolute(p).ok()?;
    let run = || -> Result<Vec<u8>> {
        unsafe {
            let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(p.as_path()), None)?;
            let hb = item.GetImage(SIZE { cx: 320, cy: 320 }, SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK)?;
            let f = wic()?;
            let bmp = f.CreateBitmapFromHBITMAP(hb, HPALETTE::default(), WICBitmapIgnoreAlpha);
            let _ = DeleteObject(hb.into());
            let bmp = bmp?;
            let (mut w, mut h) = (0, 0);
            bmp.GetSize(&mut w, &mut h)?;
            let k = (320.0 / w.max(h).max(1) as f32).min(1.0);
            let (w, h) = (((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1));
            let sc = f.CreateBitmapScaler()?;
            sc.Initialize(&bmp, w, h, WICBitmapInterpolationModeFant)?;
            let conv = f.CreateFormatConverter()?;
            conv.Initialize(&sc, &GUID_WICPixelFormat24bppBGR, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
            let mem = SHCreateMemStream(None).ok_or_else(Error::from_thread)?;
            let enc = f.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
            enc.Initialize(&mem, WICBitmapEncoderNoCache)?;
            let (mut fr, mut bag) = (None, None);
            enc.CreateNewFrame(&mut fr, &mut bag)?;
            let fr = fr.unwrap();
            fr.Initialize(bag.as_ref())?;
            fr.SetSize(w, h)?;
            let mut fmt = GUID_WICPixelFormat24bppBGR;
            fr.SetPixelFormat(&mut fmt)?;
            fr.WriteSource(&conv, std::ptr::null())?;
            fr.Commit()?;
            enc.Commit()?;
            let mut end = 0;
            mem.Seek(0, STREAM_SEEK_CUR, Some(&mut end))?;
            mem.Seek(0, STREAM_SEEK_SET, None)?;
            let mut v = vec![0u8; end as usize];
            let mut n = 0;
            mem.Read(v.as_mut_ptr() as _, v.len() as u32, Some(&mut n)).ok()?;
            v.truncate(n as usize);
            Ok(v)
        }
    };
    run().ok().filter(|v| !v.is_empty())
}

/// Giải mã ảnh, xoay theo EXIF, thu về cạnh dài `max`.
pub fn decode(p: &Path, max: u32) -> Option<Pixels> {
    com();
    let run = || -> Result<Pixels> {
        unsafe {
            let f = wic()?;
            let d = f.CreateDecoderFromFilename(&HSTRING::from(p), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
            let fr = d.GetFrame(0)?;
            let (mut w, mut h) = (0, 0);
            fr.GetSize(&mut w, &mut h)?;
            let k = (max as f64 / w.max(h).max(1) as f64).min(1.0);
            let (w, h) = (((w as f64 * k) as u32).max(1), ((h as f64 * k) as u32).max(1));
            let sc = f.CreateBitmapScaler()?;
            sc.Initialize(&fr, w, h, WICBitmapInterpolationModeFant)?;
            let conv = f.CreateFormatConverter()?;
            conv.Initialize(&sc, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
            let turn = orientation(&fr).unwrap_or(WICBitmapTransformRotate0);
            // Bộ xoay đọc nguồn theo thứ tự ngẫu nhiên nên cần ảnh nằm sẵn trong bộ nhớ.
            let mem = f.CreateBitmapFromSource(&conv, WICBitmapCacheOnLoad)?;
            let rot = f.CreateBitmapFlipRotator()?;
            rot.Initialize(&mem, turn)?;
            let (mut w, mut h) = (0, 0);
            rot.GetSize(&mut w, &mut h)?;
            let mut data = vec![0u8; w as usize * h as usize * 4];
            rot.CopyPixels(std::ptr::null(), w * 4, &mut data)?;
            Ok(Pixels { w, h, data })
        }
    };
    run().ok()
}

unsafe fn orientation(f: &IWICBitmapFrameDecode) -> Option<WICBitmapTransformOptions> {
    unsafe {
        let q = f.GetMetadataQueryReader().ok()?;
        let mut v = Default::default();
        q.GetMetadataByName(w!("/app1/ifd/{ushort=274}"), &mut v).ok()?;
        let n = u16::try_from(&v).ok()?;
        Some(match n {
            2 => WICBitmapTransformFlipHorizontal,
            3 => WICBitmapTransformRotate180,
            4 => WICBitmapTransformFlipVertical,
            5 => WICBitmapTransformOptions(WICBitmapTransformRotate90.0 | WICBitmapTransformFlipHorizontal.0),
            6 => WICBitmapTransformRotate90,
            7 => WICBitmapTransformOptions(WICBitmapTransformRotate270.0 | WICBitmapTransformFlipHorizontal.0),
            8 => WICBitmapTransformRotate270,
            _ => WICBitmapTransformRotate0,
        })
    }
}

fn dpapi(data: &[u8], seal: bool) -> Option<Vec<u8>> {
    unsafe {
        let i = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut o = CRYPT_INTEGER_BLOB::default();
        if seal {
            CryptProtectData(&i, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut o).ok()?;
        } else {
            CryptUnprotectData(&i, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut o).ok()?;
        }
        let v = std::slice::from_raw_parts(o.pbData, o.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(o.pbData as _)));
        Some(v)
    }
}
pub fn protect(d: &[u8]) -> Option<Vec<u8>> {
    dpapi(d, true)
}
pub fn unprotect(d: &[u8]) -> Option<Vec<u8>> {
    dpapi(d, false)
}

#[cfg(test)]
mod tests {
    #[test]
    fn dpapi_roundtrip() {
        let s = super::protect(b"khoa").unwrap();
        assert!(!s.windows(4).any(|w| w == b"khoa"));
        assert_eq!(super::unprotect(&s).unwrap(), b"khoa");
        assert!(super::unprotect(b"rac").is_none());
    }
}
#[cfg(test)]
mod thumb_tests {
    #[test]
    fn makes_and_reads_thumbnail() {
        let dir = std::env::temp_dir().join(format!("nexdrive-thumb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("ảnh.png");
        std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../assets/nexdrive.png"), &src).unwrap();
        let jpg = super::thumbnail(&src).expect("thumbnail");
        assert!(jpg.starts_with(&[0xFF, 0xD8]));
        let out = dir.join("t.jpg");
        std::fs::write(&out, jpg).unwrap();
        let p = super::decode(&out, 100).expect("decode");
        assert_eq!(p.w.max(p.h), 100);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
