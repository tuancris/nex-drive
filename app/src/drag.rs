//! Dragging files out of the app, to Explorer or any program that accepts dropped files.
//!
//! The files are "virtual": the target gets a list of names first and pulls the contents as streams, straight from
//! Telegram. The data object lives in the multithreaded apartment while the drag itself runs on the UI thread, so
//! the target's reads arrive on background threads and the window never freezes, however large the file is.
use nex_core::lang::t;
use nex_core::reader::Reader;
use nex_core::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::*;
use windows::core::*;

fn formats() -> (u16, u16) {
    static F: OnceLock<(u16, u16)> = OnceLock::new();
    *F.get_or_init(|| unsafe {
        (RegisterClipboardFormatW(CFSTR_FILEDESCRIPTORW) as u16, RegisterClipboardFormatW(CFSTR_FILECONTENTS) as u16)
    })
}
fn format(cf: u16, tymed: TYMED) -> FORMATETC {
    FORMATETC { cfFormat: cf, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: tymed.0 as u32 }
}

// `Agile = false` matters: an agile object would be used directly from the UI thread.
#[implement(IDataObject, IDataObjectAsyncCapability, Agile = false)]
struct Files {
    engine: Arc<Engine>,
    ids: Vec<Id>,
    tree: OnceLock<Vec<(String, Item)>>,
    background: AtomicBool,
    busy: AtomicBool,
}

impl Files {
    fn tree(&self) -> &[(String, Item)] {
        // Names longer than the descriptor allows cannot be represented.
        self.tree.get_or_init(|| {
            let mut v = self.engine.tree(&self.ids).unwrap_or_default();
            v.retain(|(p, _)| p.encode_utf16().count() < 260);
            v
        })
    }

    fn descriptor(&self) -> Result<STGMEDIUM> {
        let list = self.tree();
        let head = size_of::<u32>();
        let one = size_of::<FILEDESCRIPTORW>();
        unsafe {
            let m = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, head + one * list.len().max(1))?;
            let p = GlobalLock(m) as *mut u8;
            (p as *mut u32).write_unaligned(list.len() as u32);
            for (i, (path, it)) in list.iter().enumerate() {
                let mut d = FILEDESCRIPTORW {
                    dwFlags: (FD_ATTRIBUTES.0 | FD_PROGRESSUI.0 | FD_UNICODE.0) as u32,
                    dwFileAttributes: if it.is_folder() { FILE_ATTRIBUTE_DIRECTORY.0 } else { FILE_ATTRIBUTE_NORMAL.0 },
                    ..Default::default()
                };
                if !it.is_folder() {
                    d.dwFlags |= FD_FILESIZE.0 as u32;
                    d.nFileSizeHigh = (it.size >> 32) as u32;
                    d.nFileSizeLow = it.size as u32;
                }
                if it.mtime > 0 {
                    let t = (it.mtime as u64 + 11_644_473_600) * 10_000_000;
                    d.dwFlags |= FD_WRITESTIME.0 as u32;
                    d.ftLastWriteTime = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
                }
                let mut name = [0u16; 260];
                for (a, b) in name.iter_mut().zip(path.encode_utf16()) {
                    *a = b;
                }
                d.cFileName = name;
                (p.add(head + i * one) as *mut FILEDESCRIPTORW).write_unaligned(d);
            }
            let _ = GlobalUnlock(m);
            Ok(STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: m }, pUnkForRelease: Default::default() })
        }
    }

    fn check(&self, f: *const FORMATETC) -> HRESULT {
        let Some(f) = (unsafe { f.as_ref() }) else { return E_POINTER };
        let (list, contents) = formats();
        let need = if f.cfFormat == list {
            TYMED_HGLOBAL
        } else if f.cfFormat == contents {
            TYMED_ISTREAM
        } else {
            return DV_E_FORMATETC;
        };
        if f.tymed & need.0 as u32 == 0 { DV_E_TYMED } else { S_OK }
    }
}

impl IDataObject_Impl for Files_Impl {
    fn GetData(&self, f: *const FORMATETC) -> Result<STGMEDIUM> {
        self.check(f).ok()?;
        let f = unsafe { &*f };
        if f.cfFormat == formats().0 {
            return self.descriptor();
        }
        let (_, it) = self.tree().get(f.lindex.max(0) as usize).filter(|x| !x.1.is_folder()).ok_or(DV_E_LINDEX)?;
        let r = self.engine.reader(&it.id).map_err(|e| Error::new(STG_E_READFAULT, e.to_string()))?;
        let s: IStream = Stream { r: Mutex::new((r, 0)), engine: self.engine.clone(), id: it.id.clone() }.into();
        let u = STGMEDIUM_0 { pstm: std::mem::ManuallyDrop::new(Some(s)) };
        Ok(STGMEDIUM { tymed: TYMED_ISTREAM.0 as u32, u, pUnkForRelease: Default::default() })
    }
    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn QueryGetData(&self, f: *const FORMATETC) -> HRESULT {
        self.check(f)
    }
    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, out: *mut FORMATETC) -> HRESULT {
        unsafe {
            if let Some(o) = out.as_mut() {
                o.ptd = std::ptr::null_mut();
            }
        }
        DATA_S_SAMEFORMATETC
    }
    fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn EnumFormatEtc(&self, dir: u32) -> Result<IEnumFORMATETC> {
        if dir != DATADIR_GET.0 as u32 {
            return Err(E_NOTIMPL.into());
        }
        let (a, b) = formats();
        unsafe { SHCreateStdEnumFmtEtc(&[format(a, TYMED_HGLOBAL), format(b, TYMED_ISTREAM)]) }
    }
    fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> Result<u32> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn DUnadvise(&self, _: u32) -> Result<()> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
}

/// Lets Explorer copy on its own thread, with its usual progress window, after the drop has finished.
impl IDataObjectAsyncCapability_Impl for Files_Impl {
    fn SetAsyncMode(&self, on: BOOL) -> Result<()> {
        self.background.store(on.as_bool(), Ordering::Relaxed);
        Ok(())
    }
    fn GetAsyncMode(&self) -> Result<BOOL> {
        Ok(self.background.load(Ordering::Relaxed).into())
    }
    fn StartOperation(&self, _: Ref<IBindCtx>) -> Result<()> {
        self.busy.store(true, Ordering::Relaxed);
        Ok(())
    }
    fn InOperation(&self) -> Result<BOOL> {
        Ok(self.busy.load(Ordering::Relaxed).into())
    }
    fn EndOperation(&self, _: HRESULT, _: Ref<IBindCtx>, _: u32) -> Result<()> {
        self.busy.store(false, Ordering::Relaxed);
        Ok(())
    }
}

#[implement(IStream, Agile = false)]
struct Stream {
    r: Mutex<(Reader, u64)>,
    engine: Arc<Engine>,
    id: Id,
}
impl ISequentialStream_Impl for Stream_Impl {
    fn Read(&self, out: *mut std::ffi::c_void, n: u32, got: *mut u32) -> HRESULT {
        let mut g = self.r.lock().unwrap_or_else(|e| e.into_inner());
        let (r, pos) = &mut *g;
        // Zeroed first: the caller's memory may be uninitialized.
        let buf = unsafe {
            std::ptr::write_bytes(out as *mut u8, 0, n as usize);
            std::slice::from_raw_parts_mut(out as *mut u8, n as usize)
        };
        match r.read(*pos, buf) {
            Ok(k) => {
                *pos += k as u64;
                if let Some(g) = unsafe { got.as_mut() } {
                    *g = k as u32;
                }
                if k < n as usize { S_FALSE } else { S_OK }
            }
            Err(_) => STG_E_READFAULT,
        }
    }
    fn Write(&self, _: *const std::ffi::c_void, _: u32, _: *mut u32) -> HRESULT {
        STG_E_ACCESSDENIED
    }
}
impl IStream_Impl for Stream_Impl {
    fn Seek(&self, by: i64, from: STREAM_SEEK, at: *mut u64) -> Result<()> {
        let mut g = self.r.lock().unwrap_or_else(|e| e.into_inner());
        let base = match from {
            STREAM_SEEK_SET => 0,
            STREAM_SEEK_CUR => g.1 as i64,
            STREAM_SEEK_END => g.0.size() as i64,
            _ => return Err(STG_E_INVALIDFUNCTION.into()),
        };
        let to = base.checked_add(by).filter(|v| *v >= 0).ok_or(STG_E_INVALIDFUNCTION)?;
        g.1 = to as u64;
        if let Some(p) = unsafe { at.as_mut() } {
            *p = g.1;
        }
        Ok(())
    }
    fn SetSize(&self, _: u64) -> Result<()> {
        Err(STG_E_ACCESSDENIED.into())
    }
    fn CopyTo(&self, to: Ref<IStream>, n: u64, read: *mut u64, written: *mut u64) -> Result<()> {
        let to = to.ok()?;
        let mut buf = vec![0u8; 256 << 10];
        let mut done = 0;
        while done < n {
            let want = (n - done).min(buf.len() as u64) as u32;
            let mut k = 0;
            self.Read(buf.as_mut_ptr() as _, want, &mut k).ok()?;
            if k == 0 {
                break;
            }
            let mut w = 0;
            unsafe { to.Write(buf.as_ptr() as _, k, Some(&mut w)).ok()? };
            done += k as u64;
            if w < k {
                return Err(STG_E_MEDIUMFULL.into());
            }
        }
        for p in [read, written] {
            if let Some(p) = unsafe { p.as_mut() } {
                *p = done;
            }
        }
        Ok(())
    }
    fn Commit(&self, _: &STGC) -> Result<()> {
        Ok(())
    }
    fn Revert(&self) -> Result<()> {
        Ok(())
    }
    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> Result<()> {
        Err(STG_E_INVALIDFUNCTION.into())
    }
    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> Result<()> {
        Err(STG_E_INVALIDFUNCTION.into())
    }
    fn Stat(&self, s: *mut STATSTG, _: &STATFLAG) -> Result<()> {
        let size = self.r.lock().unwrap_or_else(|e| e.into_inner()).0.size();
        unsafe { s.write(STATSTG { r#type: STGTY_STREAM.0 as u32, cbSize: size, ..Default::default() }) };
        Ok(())
    }
    fn Clone(&self) -> Result<IStream> {
        let r = self.engine.reader(&self.id).map_err(|e| Error::new(STG_E_READFAULT, e.to_string()))?;
        let pos = self.r.lock().unwrap_or_else(|e| e.into_inner()).1;
        Ok(Stream { r: Mutex::new((r, pos)), engine: self.engine.clone(), id: self.id.clone() }.into())
    }
}

#[implement(IDropSource)]
struct Source;
impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, esc: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if esc.as_bool() {
            DRAGDROP_S_CANCEL
        } else if keys.0 & MK_LBUTTON.0 == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }
    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// The data object as seen from the calling (UI) thread: a proxy to an object in the multithreaded apartment.
pub fn object(engine: Arc<Engine>, ids: Vec<Id>) -> Result<IDataObject> {
    static MTA: OnceLock<bool> = OnceLock::new();
    // Keeps the multithreaded apartment alive for as long as the process runs.
    MTA.get_or_init(|| unsafe { CoIncrementMTAUsage().is_ok() });
    std::thread::spawn(move || {
        let o: IDataObject =
            Files { engine, ids, tree: OnceLock::new(), background: true.into(), busy: false.into() }.into();
        AgileReference::new(&o)
    })
    .join()
    .map_err(|_| Error::from(E_UNEXPECTED))??
    .resolve()
}

/// Runs until the user drops or cancels. Nothing may hold the UI state meanwhile: the window keeps getting messages.
pub fn run(engine: Arc<Engine>, ids: Vec<Id>) -> Result<()> {
    let data = object(engine, ids)?;
    let src: IDropSource = Source.into();
    let mut eff = DROPEFFECT_NONE;
    unsafe { DoDragDrop(&data, &src, DROPEFFECT_COPY, &mut eff) }.ok()
}

/// The same files on the clipboard, for pasting into Explorer. Returns what to tell the user.
pub fn copy(engine: Arc<Engine>, ids: Vec<Id>, _: crate::account::Post) -> std::result::Result<&'static str, String> {
    let put = || unsafe { OleSetClipboard(&object(engine, ids)?) };
    put().map_err(|e| e.message())?;
    Ok(t("Đã sao chép, dán vào một thư mục trên máy", "Copied. Paste it into a folder on this PC"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nex_core::local::LocalRemote;
    use std::time::{Duration, Instant};
    use windows::Win32::UI::WindowsAndMessaging::*;

    /// Hands the data object to the real Shell drop handler of a folder, which is what Explorer does on a drop.
    #[test]
    fn explorer_copies_files_and_folders() {
        let tmp = std::env::temp_dir().join(format!("nexdrive-drag-{}", std::process::id()));
        let (src, out) = (tmp.join("Trip"), tmp.join("out"));
        std::fs::create_dir_all(src.join("day 1")).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        let big: Vec<u8> = (0..3_000_000u32).map(|i| (i * 7 % 251) as u8).collect();
        std::fs::write(src.join("café.bin"), &big).unwrap();
        std::fs::write(src.join("day 1/note.txt"), b"hello").unwrap();

        let rt = tokio::runtime::Runtime::new().unwrap();
        let remote = Arc::new(LocalRemote::open(tmp.join("chan"), 4000).unwrap());
        let hooks = Hooks {
            emit: Box::new(|_| {}),
            thumb: Box::new(|_| None),
            preview: Box::new(|_| None),
            protect: |b| Some(b.to_vec()),
            unprotect: |b| Some(b.to_vec()),
            os: Default::default(),
        };
        let e = Arc::new(Engine::start(rt.handle(), &tmp.join("acc"), remote, hooks).unwrap());
        e.send(Cmd::Upload { paths: vec![src], parent: String::new() });
        let t = Instant::now();
        let find = |s: &str| e.inner.store.list(&View::Search(s.into()), SortBy::Name, false).unwrap().len() == 1;
        while !(find("cafe") && find("note")) {
            assert!(t.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(20));
        }
        let id = e.inner.store.list(&View::Folder(String::new()), SortBy::Name, false).unwrap()[0].id.clone();

        unsafe {
            OleInitialize(None).unwrap();
            let data = object(e.clone(), vec![id]).unwrap();
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(out.as_path()), None).unwrap();
            let target: IDropTarget = item.BindToHandler(None, &BHID_SFUIObject).unwrap();
            let mut eff = DROPEFFECT_COPY;
            target.DragEnter(&data, MK_LBUTTON, POINTL::default(), &mut eff).unwrap();
            assert_eq!(eff, DROPEFFECT_COPY, "the folder accepts the files");
            target.Drop(&data, MODIFIERKEYS_FLAGS(0), POINTL::default(), &mut eff).unwrap();
            let done = || {
                std::fs::read(out.join("Trip/café.bin")).is_ok_and(|b| b == big)
                    && std::fs::read(out.join("Trip/day 1/note.txt")).is_ok_and(|b| b == b"hello")
            };
            let t = Instant::now();
            let mut m = MSG::default();
            while !done() {
                assert!(t.elapsed() < Duration::from_secs(30), "the Shell did not finish copying");
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            // Let the copy thread release its references before the runtime goes away.
            std::thread::sleep(Duration::from_millis(300));
        }
        drop(e);
        rt.shutdown_background();
        let _ = std::fs::remove_dir_all(tmp);
    }
}
