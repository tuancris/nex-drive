//! Dragging files out of the app, to Finder or any program that accepts dropped files.
//!
//! The files are promises: the target gets their names first and says where they should go once the user lets go.
//! They are then written there straight from Telegram on a background queue, so the window never freezes.
use crate::account::{Msg, Post, root};
use nex_core::lang::t;
use nex_core::*;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{AnyThread, DefinedClass, Message as _, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_uniform_type_identifiers::{UTType, UTTypeData, UTTypeFolder};
use std::cell::Cell;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// Files and folders as the user sees them: a path below the target, folders before what is in them.
type Tree = Vec<(String, Item)>;

/// One entry per dragged file or folder, with everything inside.
fn roots(all: Tree) -> Vec<Tree> {
    let mut v: Vec<Tree> = vec![];
    for (p, i) in all {
        match p.split_once('\\') {
            None => v.push(vec![(p, i)]),
            Some((top, _)) => {
                if let Some(t) = v.iter_mut().find(|t| t[0].0 == top) {
                    t.push((p, i));
                }
            }
        }
    }
    v
}

fn save(engine: &Engine, it: &Item, to: &Path) -> std::result::Result<(), String> {
    let run = || -> std::result::Result<(), String> {
        let mut r = engine.reader(&it.id).map_err(|e| e.to_string())?;
        let mut f = std::fs::File::create(to).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; 256 << 10];
        let mut pos = 0;
        loop {
            let n = r.read(pos, &mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            pos += n as u64;
        }
        if pos != r.size() {
            return Err(t("File tải về bị thiếu", "The download is incomplete").into());
        }
        if it.mtime > 0 {
            let _ = f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(it.mtime as u64));
        }
        Ok(())
    };
    run().inspect_err(|_| drop(std::fs::remove_file(to)))
}
/// Writes a dragged file or folder. `to` stands for the root of the tree.
fn write(engine: &Engine, tree: &Tree, to: &Path) -> std::result::Result<(), String> {
    for (p, it) in tree {
        let to = p.split('\\').skip(1).fold(to.to_path_buf(), |d, s| d.join(s));
        if it.is_folder() {
            std::fs::create_dir_all(&to).map_err(|e| e.to_string())?;
        } else {
            save(engine, it, &to)?;
        }
    }
    Ok(())
}

struct Files {
    engine: Arc<Engine>,
    roots: Vec<Tree>,
    queue: Retained<NSOperationQueue>,
}
define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = AnyThread]
    #[name = "NexDrivePromises"]
    #[ivars = Files]
    struct Promises;

    unsafe impl NSObjectProtocol for Promises {}

    unsafe impl NSFilePromiseProviderDelegate for Promises {
        #[unsafe(method_id(filePromiseProvider:fileNameForType:))]
        fn name(&self, p: &NSFilePromiseProvider, _: &NSString) -> Retained<NSString> {
            NSString::from_str(self.name_of(p))
        }
        #[unsafe(method_id(operationQueueForFilePromiseProvider:))]
        fn queue(&self, _: &NSFilePromiseProvider) -> Retained<NSOperationQueue> {
            self.ivars().queue.clone()
        }
        #[unsafe(method(filePromiseProvider:writePromiseToURL:completionHandler:))]
        fn write(&self, p: &NSFilePromiseProvider, url: &NSURL, done: &block2::DynBlock<dyn Fn(*mut NSError)>) {
            match self.keep(p, url) {
                Ok(()) => done.call((std::ptr::null_mut(),)),
                Err(e) => {
                    let text = NSString::from_str(&e);
                    let info = NSDictionary::from_slices(&[unsafe { NSLocalizedDescriptionKey }], &[text.as_ref() as &AnyObject]);
                    let e = unsafe { NSError::errorWithDomain_code_userInfo(NSCocoaErrorDomain, 512, Some(&info)) };
                    done.call((Retained::as_ptr(&e) as *mut _,));
                }
            }
        }
    }
);
impl Promises {
    fn new(engine: Arc<Engine>, roots: Vec<Tree>) -> Retained<Self> {
        let queue = NSOperationQueue::new();
        queue.setMaxConcurrentOperationCount(2);
        let this = Self::alloc().set_ivars(Files { engine, roots, queue });
        unsafe { msg_send![super(this), init] }
    }
    fn name_of(&self, p: &NSFilePromiseProvider) -> &str {
        self.tree(p).map_or("file", |t| &t[0].0)
    }
    fn keep(&self, p: &NSFilePromiseProvider, url: &NSURL) -> std::result::Result<(), String> {
        match (self.tree(p), url.path()) {
            (Some(tree), Some(to)) => write(&self.ivars().engine, tree, Path::new(&to.to_string())),
            _ => Err("url".into()),
        }
    }
    fn tree(&self, p: &NSFilePromiseProvider) -> Option<&Tree> {
        let info = p.userInfo()?;
        self.ivars().roots.get(info.downcast_ref::<Ticket>()?.ivars().0)
    }
    fn providers(&self) -> Vec<Retained<NSFilePromiseProvider>> {
        let of = |(i, tree): (usize, &Tree)| {
            let kind = kind(&tree[0].1).identifier();
            let p = NSFilePromiseProvider::initWithFileType_delegate(NSFilePromiseProvider::alloc(), &kind, ProtocolObject::from_ref(self));
            // The provider only holds its delegate weakly; this keeps it for as long as the target may ask.
            let this = Ticket::alloc().set_ivars((i, self.retain()));
            let t: Retained<Ticket> = unsafe { msg_send![super(this), init] };
            unsafe { p.setUserInfo(Some(&t)) };
            p
        };
        self.ivars().roots.iter().enumerate().map(of).collect()
    }
}
define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = AnyThread]
    #[name = "NexDriveTicket"]
    #[ivars = (usize, Retained<Promises>)]
    struct Ticket;
    unsafe impl NSObjectProtocol for Ticket {}
);

fn kind(it: &Item) -> Retained<UTType> {
    if it.is_folder() {
        return unsafe { UTTypeFolder }.into();
    }
    let e = nex_core::model::ext(&it.name);
    let t = if e.is_empty() { None } else { UTType::typeWithFilenameExtension(&NSString::from_str(&e)) };
    t.unwrap_or_else(|| unsafe { UTTypeData }.into())
}

type Done = Box<dyn FnOnce()>;
define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NexDriveDragSource"]
    #[ivars = Cell<Option<Done>>]
    struct Source;

    unsafe impl NSObjectProtocol for Source {}

    unsafe impl NSDraggingSource for Source {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn mask(&self, _: &NSDraggingSession, _: NSDraggingContext) -> NSDragOperation {
            NSDragOperation::Copy
        }
        #[unsafe(method(draggingSession:endedAtPoint:operation:))]
        fn ended(&self, _: &NSDraggingSession, _: NSPoint, _: NSDragOperation) {
            if let Some(f) = self.ivars().take() {
                f()
            }
        }
    }
);

/// Starts the drag and returns; `done` runs when the user drops or cancels.
pub fn run(view: &NSView, ev: &NSEvent, engine: Arc<Engine>, ids: Vec<Id>, done: impl FnOnce() + 'static) -> anyhow::Result<()> {
    let roots = roots(engine.tree(&ids)?);
    if roots.is_empty() {
        done();
        return Ok(());
    }
    let ws = NSWorkspace::sharedWorkspace();
    let at = view.convertPoint_fromView(ev.locationInWindow(), None);
    let icons: Vec<_> = roots.iter().map(|t| ws.iconForContentType(&kind(&t[0].1))).collect();
    let items: Vec<_> = Promises::new(engine, roots)
        .providers()
        .iter()
        .zip(icons)
        .enumerate()
        .map(|(i, (p, icon))| {
            let d = NSDraggingItem::initWithPasteboardWriter(NSDraggingItem::alloc(), ProtocolObject::from_ref(&**p));
            // A small pile under the pointer.
            let o = i.min(4) as f64 * 4.0;
            let frame = NSRect::new(NSPoint::new(at.x - 24.0 + o, at.y - 24.0 + o), NSSize::new(48.0, 48.0));
            unsafe { d.setDraggingFrame_contents(frame, Some(&icon)) };
            d
        })
        .collect();
    let this = Source::alloc(view.mtm()).set_ivars(Cell::new(Some(Box::new(done) as Done)));
    let source: Retained<Source> = unsafe { msg_send![super(this), init] };
    let s = view.beginDraggingSessionWithItems_event_source(&NSArray::from_retained_slice(&items), ev, ProtocolObject::from_ref(&*source));
    s.setAnimatesToStartingPositionsOnCancelOrFail(false);
    // The session does not say that it keeps its source.
    thread_local!(static LAST: Cell<Option<Retained<Source>>> = const { Cell::new(None) });
    LAST.set(Some(source));
    Ok(())
}

const LIMIT: u64 = 4 << 30;
/// Folders and large selections on the clipboard, for pasting into Finder. It wants real files, unlike Explorer, so
/// they are fetched into the cache first. Returns what to tell the user meanwhile.
pub fn copy(engine: Arc<Engine>, ids: Vec<Id>, post: Post) -> std::result::Result<&'static str, String> {
    let roots = roots(engine.tree(&ids).map_err(|e| e.to_string())?);
    if roots.iter().flatten().filter(|(_, i)| !i.is_folder()).map(|(_, i)| i.size).sum::<u64>() > LIMIT {
        return Err(t("Quá nhiều để sao chép. Hãy kéo ra Finder hoặc bấm Tải xuống.", "Too much to copy. Drag it to Finder or click Download.").into());
    }
    std::thread::spawn(move || {
        let say = |ok, text: String| post.send(Msg::Core(Event::Toast { ok, text }));
        match fetch(&engine, &roots) {
            Ok(v) => dispatch2::DispatchQueue::main().exec_async(move || {
                let ok = crate::win::copy_files(&v);
                let s = if ok { t("Đã sao chép, dán vào một thư mục trong Finder", "Copied. Paste it into a folder in Finder") } else { t("Không sao chép được", "Could not copy") };
                post.send(Msg::Core(Event::Toast { ok, text: s.into() }));
            }),
            Err(Some(e)) => say(false, e),
            Err(None) => {}
        }
    });
    Ok(t("Đang chuẩn bị file để dán…", "Getting the files ready to paste…"))
}
/// `Err(None)`: a newer copy took over.
fn fetch(engine: &Engine, roots: &[Tree]) -> std::result::Result<Vec<PathBuf>, Option<String>> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static TURN: AtomicU64 = AtomicU64::new(0);
    let turn = TURN.fetch_add(1, Ordering::SeqCst) + 1;
    let base = root().join("clipboard");
    let dir = base.join(format!("{}-{turn}", std::process::id()));
    // What was copied before is no longer on the clipboard.
    for d in std::fs::read_dir(&base).into_iter().flatten().flatten() {
        let _ = std::fs::remove_dir_all(d.path());
    }
    std::fs::create_dir_all(&dir).map_err(|e| Some(e.to_string()))?;
    let mut out = vec![];
    for tree in roots {
        let to = dir.join(&tree[0].0);
        let r = write(engine, tree, &to);
        if TURN.load(Ordering::SeqCst) != turn {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(None);
        }
        r.map_err(Some)?;
        out.push(to);
    }
    Ok(out)
}


#[cfg(test)]
mod tests {
    use super::*;
    use nex_core::local::LocalRemote;
    use std::time::Instant;

    /// Asks the promises for their files the way Finder does after a drop.
    #[test]
    fn finder_gets_files_and_folders() {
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
        let find = |s: &str| e.inner.store.list(&View::Search(s.into()), SortBy::Name, false).unwrap();
        while find("cafe").len() != 1 || find("note").len() != 1 {
            assert!(t.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(20));
        }
        let trip = e.inner.store.list(&View::Folder(String::new()), SortBy::Name, false).unwrap()[0].id.clone();
        let all = roots(e.tree(&[trip, find("note")[0].id.clone()]).unwrap());
        assert_eq!(all.iter().map(|t| t[0].0.as_str()).collect::<Vec<_>>(), ["Trip", "note.txt"]);

        let promises = Promises::new(e.clone(), all);
        let list = promises.providers();
        assert_eq!(list[0].fileType().to_string(), "public.folder");
        assert_eq!(list[1].fileType().to_string(), "public.plain-text");
        for p in &list {
            let to = out.join(promises.name_of(p));
            promises.keep(p, &NSURL::fileURLWithPath(&NSString::from_str(to.to_str().unwrap()))).unwrap();
        }
        assert!(std::fs::read(out.join("Trip/café.bin")).unwrap() == big);
        assert_eq!(std::fs::read(out.join("Trip/day 1/note.txt")).unwrap(), b"hello");
        assert_eq!(std::fs::read(out.join("note.txt")).unwrap(), b"hello");
        drop((list, promises, e));
        rt.shutdown_background();
        let _ = std::fs::remove_dir_all(tmp);
    }
}
