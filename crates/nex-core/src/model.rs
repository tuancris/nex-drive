use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};
use unicode_normalization::UnicodeNormalization;

pub type Id = String;

/// Size of one part sent over the network; also the read unit when downloading.
pub const WIRE_CHUNK: u64 = 512 * 1024;
/// Size of the XChaCha20-Poly1305 tag in each encrypted part.
pub const TAG: u64 = 16;

pub fn plain_chunk(enc: bool) -> u64 {
    if enc { WIRE_CHUNK - TAG } else { WIRE_CHUNK }
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

pub fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("the OS could not provide random numbers");
    b
}
pub fn new_id() -> Id {
    B64.encode(random::<12>())
}
pub fn random_i64() -> i64 {
    i64::from_le_bytes(random())
}

/// An operation on the folder tree. Every operation can be replayed any number of times with the same result.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "o")]
pub enum Op {
    #[serde(rename = "mk")]
    Mkdir { id: Id, name: String, parent: Id, ts: i64 },
    #[serde(rename = "mv")]
    Move { ids: Vec<Id>, parent: Id },
    #[serde(rename = "rn")]
    Rename { id: Id, name: String },
    #[serde(rename = "st")]
    Star { ids: Vec<Id>, on: bool },
    /// `ts == 0` means restore.
    #[serde(rename = "tr")]
    Trash { ids: Vec<Id>, ts: i64 },
    #[serde(rename = "rm")]
    Purge { ids: Vec<Id> },
    #[serde(rename = "am")]
    Album { id: Id, name: String, ts: i64 },
    #[serde(rename = "ad")]
    AlbumDel { id: Id },
    #[serde(rename = "ai")]
    AlbumItems { id: Id, ids: Vec<Id>, on: bool },
    #[serde(rename = "key")]
    Key(KeyInfo),
    /// Message `msg` holds small copies of these files, sealed with the vault key if `enc`. See [`crate::previews`].
    #[serde(rename = "pv")]
    Previews { msg: i32, enc: bool, items: Vec<Prev> },
    /// Files whose key does not come from the vault key, because they were saved from somebody's share.
    #[serde(rename = "fk")]
    FileKeys { keys: Vec<(Id, String)> },
    /// Creates or replaces a share.
    #[serde(rename = "sh")]
    Share(Box<Share>),
    #[serde(rename = "sd")]
    ShareDel { id: Id },
    /// An operation from a newer version: skipped instead of breaking the whole journal.
    #[serde(other)]
    Unknown,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareKind {
    /// A channel anybody can look at in a Telegram app.
    #[serde(rename = "a")]
    Album,
    /// Encrypted files that open in NexDrive.
    #[serde(rename = "l")]
    Link,
    /// Somebody else's link, opened by this account.
    #[serde(rename = "g")]
    Guest,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Share {
    pub id: Id,
    pub kind: ShareKind,
    pub name: String,
    /// ID and access hash of its channel.
    pub chan: (i64, i64),
    pub link: String,
    /// Opens the list of files; empty for an album.
    #[serde(default)]
    pub key: String,
    pub ts: i64,
    #[serde(default)]
    pub locked: bool,
    /// Nobody can join after this time. 0: no limit.
    #[serde(default)]
    pub until: i64,
    #[serde(default)]
    pub ask: bool,
    #[serde(default)]
    pub files: u32,
    #[serde(default)]
    pub bytes: u64,
    /// Files that could not be shared.
    #[serde(default)]
    pub skipped: u32,
    /// Everything is in the channel.
    #[serde(default)]
    pub ready: bool,
    /// Album: original pictures instead of screen-sized copies.
    #[serde(default)]
    pub full: bool,
}

/// Where the small copies of one file are inside a pack: (file, offset and length of the thumbnail, offset and
/// length of the larger copy). A length of 0 means there is none.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Prev(pub Id, pub u32, pub u32, pub u32, pub u32);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct KeyInfo {
    pub salt: String,
    pub check: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Journal {
    pub j: Id,
    pub ops: Vec<Op>,
}

/// Stored in the caption of every message that carries a file.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FileMeta {
    pub id: Id,
    pub name: String,
    pub parent: Id,
    pub size: u64,
    pub mtime: i64,
    pub ts: i64,
    #[serde(default)]
    pub hash: String,
    #[serde(default)]
    pub enc: bool,
    /// Part index and total number of parts.
    pub i: u32,
    pub n: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SnapMeta {
    pub upto: i32,
    pub key: Option<KeyInfo>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
#[repr(u8)]
pub enum Cat {
    Folder,
    Image,
    Video,
    Audio,
    Doc,
    Archive,
    Code,
    Other,
}

impl Cat {
    pub fn from_u8(v: u8) -> Cat {
        [Cat::Folder, Cat::Image, Cat::Video, Cat::Audio, Cat::Doc, Cat::Archive, Cat::Code]
            .get(v as usize)
            .copied()
            .unwrap_or(Cat::Other)
    }
    pub fn of(name: &str) -> Cat {
        match ext(name).as_str() {
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "heic" | "heif" | "avif" | "tif" | "tiff" | "ico"
            | "jxl" | "dng" | "cr2" | "nef" | "arw" => Cat::Image,
            "mp4" | "mkv" | "mov" | "avi" | "webm" | "m4v" | "wmv" | "flv" | "ts" | "3gp" | "mpg" | "mpeg" => {
                Cat::Video
            }
            "mp3" | "flac" | "wav" | "m4a" | "aac" | "ogg" | "opus" | "wma" => Cat::Audio,
            "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "rtf" | "odt" | "ods"
            | "csv" | "epub" => Cat::Doc,
            "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "zst" | "bz2" | "iso" => Cat::Archive,
            "rs" | "js" | "tsx" | "jsx" | "py" | "java" | "kt" | "go" | "c" | "h" | "cpp" | "cs" | "php" | "html"
            | "css" | "json" | "toml" | "yaml" | "yml" | "xml" | "sql" | "sh" | "ps1" => Cat::Code,
            _ => Cat::Other,
        }
    }
}

pub fn ext(name: &str) -> String {
    name.rsplit_once('.').map_or(String::new(), |(_, e)| e.to_lowercase())
}

pub fn mime(name: &str) -> &'static str {
    match ext(name).as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "ogg" | "opus" => "audio/ogg",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: Id,
    pub parent: Id,
    pub cat: Cat,
    pub name: String,
    pub size: u64,
    pub mtime: i64,
    pub created: i64,
    pub starred: bool,
    pub trashed: i64,
    pub enc: bool,
}
impl Item {
    pub fn is_folder(&self) -> bool {
        self.cat == Cat::Folder
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum View {
    Folder(Id),
    Photos,
    Recent,
    Starred,
    Album(Id),
    Trash,
    Search(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortBy {
    Name,
    /// When the item arrived in the library.
    Date,
    Size,
    Kind,
    /// When the file itself was last changed.
    Modified,
}
impl SortBy {
    /// Their numbers are saved in settings, so new ones go at the end.
    pub const ALL: [SortBy; 5] = [SortBy::Name, SortBy::Date, SortBy::Size, SortBy::Kind, SortBy::Modified];
    /// Newest and largest first is what people look for; names and types read better from the start.
    pub fn starts_desc(self) -> bool {
        matches!(self, SortBy::Date | SortBy::Size | SortBy::Modified)
    }
}

#[derive(Clone, Debug)]
pub struct Album {
    pub id: Id,
    pub name: String,
    pub count: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub files: u64,
    pub bytes: u64,
    /// Size per [`Cat`].
    pub by_cat: [u64; 8],
}

#[derive(Clone, Debug)]
pub struct Backup {
    pub id: i64,
    pub path: String,
    pub folder: Id,
    pub last: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum TState {
    Queued,
    Running,
    Paused,
    Done,
    Failed,
}
impl TState {
    pub fn from_u8(v: u8) -> TState {
        [TState::Queued, TState::Running, TState::Paused, TState::Done].get(v as usize).copied().unwrap_or(TState::Failed)
    }
}

#[derive(Clone, Debug)]
pub struct Transfer {
    pub id: i64,
    pub up: bool,
    pub name: String,
    pub size: u64,
    pub done: u64,
    pub speed: u64,
    pub state: TState,
    pub error: String,
    /// Time of the last change of state: when a finished transfer finished. 0 if unknown.
    pub at: i64,
}

#[derive(Clone, Debug, Default)]
pub struct TransferList {
    pub rows: Vec<Transfer>,
    pub active: u32,
    pub queued: u32,
    pub paused: u32,
    pub failed: u32,
    pub done: u32,
    pub flood_secs: i64,
}

/// The name of a file on disk. macOS often stores "ế" as three characters and does not care about the difference;
/// everywhere else it would be another name than the one that was typed.
pub fn disk_name(n: &std::ffi::OsStr) -> String {
    let s = n.to_string_lossy();
    if cfg!(target_os = "macos") { s.nfc().collect() } else { s.into_owned() }
}
/// What Finder keeps next to the user's files for itself: view settings, and attributes on foreign disks.
pub fn litter(n: &std::ffi::OsStr) -> bool {
    let n = n.as_encoded_bytes();
    cfg!(target_os = "macos")
        && (n.starts_with(b"._") || [&b".DS_Store"[..], b".localized", b"Icon\r", b".Trashes", b".Spotlight-V100", b".fseventsd", b".TemporaryItems"].contains(&n))
}

/// Lowercase without diacritics, so "cafe" finds "Café".
pub fn fold(s: &str) -> String {
    s.nfd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .map(|c| if c == 'đ' { 'd' } else { c })
        .collect()
}

/// Explorer-style name comparison: "photo 2" comes before "photo 10".
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering::Equal;
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Equal,
            (None, _) => return std::cmp::Ordering::Less,
            (_, None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = it.next_if(char::is_ascii_digit) {
                        s.push(c);
                    }
                    let t = s.trim_start_matches('0').to_string();
                    (t.len(), t)
                };
                let o = take(&mut a).cmp(&take(&mut b));
                if o != Equal {
                    return o;
                }
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(&y);
                }
                a.next();
                b.next();
            }
        }
    }
}

/// Names from the channel are untrusted: they must not escape the destination folder.
pub fn safe_name(name: &str) -> String {
    let mut s: String =
        name.chars().map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { '_' } else { c }).take(200).collect();
    s = s.trim().trim_end_matches(['.', ' ']).to_string();
    // Linux and Android limit names to 255 bytes, and a partial download adds a suffix.
    if cfg!(unix) && s.len() > 240 {
        let e = s.rfind('.').filter(|i| s.len() - i <= 16).map_or(String::new(), |i| s[i..].to_string());
        let mut n = 240 - e.len();
        while !s.is_char_boundary(n) {
            n -= 1;
        }
        s = s[..n].to_string() + &e;
    }
    let stem = s.split('.').next().unwrap_or("").trim().to_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.chars().count() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| c.is_ascii_digit()));
    if s.is_empty() || reserved { format!("_{s}") } else { s }
}

pub fn human(n: u64) -> String {
    let mut v = n as f64;
    for u in ["B", "KB", "MB", "GB"] {
        if v < 1024.0 {
            return if u == "B" || v >= 100.0 { format!("{v:.0} {u}") } else { format!("{v:.1} {u}") };
        }
        v /= 1024.0;
    }
    format!("{v:.2} TB")
}
