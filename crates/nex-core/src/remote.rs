use async_trait::async_trait;
use std::fmt;
use std::sync::Arc;

/// In the description of every share channel.
pub const SHARE_MARK: &str = "nexdrive-share-v1";

#[derive(Debug, Clone)]
pub enum RemoteErr {
    /// Must wait this many seconds.
    Flood(u64),
    /// The session is no longer valid.
    Auth,
    /// The server dropped the unfinished upload parts.
    PartsExpired,
    /// A message with the same `random_id` was already sent.
    Duplicate,
    NotFound,
    Net(String),
    Other(String),
}
impl fmt::Display for RemoteErr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use crate::lang::t;
        match self {
            Self::Flood(s) => write!(f, "{} {s}s", t("Telegram bắt chờ", "Telegram asked to wait")),
            Self::Auth => f.write_str(t("Phiên đăng nhập đã hết hạn", "Session expired")),
            Self::PartsExpired => f.write_str(t("Phần tải dở đã hết hạn", "Partial upload expired")),
            Self::Duplicate => f.write_str("duplicate"),
            Self::NotFound => f.write_str(t("File không còn trên Telegram", "File no longer exists on Telegram")),
            Self::Net(e) => write!(f, "{}: {e}", t("Lỗi mạng", "Network error")),
            Self::Other(e) => f.write_str(e),
        }
    }
}
impl std::error::Error for RemoteErr {}
pub type RResult<T> = Result<T, RemoteErr>;

#[derive(Clone, Debug)]
pub struct RemoteMsg {
    pub id: i32,
    pub date: i64,
    pub text: String,
    /// Name and size if the message has a file.
    pub file: Option<(String, u64)>,
}

#[derive(Clone, Debug)]
pub struct Uploaded {
    pub file_id: i64,
    pub parts: i32,
    pub big: bool,
    pub name: String,
    pub mime: String,
    pub look: Look,
}

/// How Telegram apps show an upload.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Look {
    /// A plain file, kept byte for byte.
    #[default]
    File,
    /// A picture in the chat. Telegram may compress it again.
    Photo,
    /// A video that plays in the chat; the file stays as it is.
    Video { w: i32, h: i32, secs: f64 },
}

/// A finished upload that Telegram has turned into a document, not posted to the channel yet.
#[derive(Clone, Debug)]
pub struct Staged {
    pub id: i64,
    pub access_hash: i64,
    pub reference: Vec<u8>,
    pub photo: bool,
}

/// What came of following an invite link.
#[derive(Clone, Debug)]
pub enum Joined {
    In { chan: Chan, title: String },
    /// The owner has to approve first.
    Waiting,
}
/// ID and access hash of a channel.
pub type Chan = (i64, i64);

/// One message of a group send. Every file stays a separate message with its own caption.
#[derive(Clone, Debug)]
pub struct Outgoing {
    pub media: Staged,
    pub caption: String,
    pub random_id: i64,
}

/// Most files Telegram accepts in one group.
pub const GROUP_MAX: usize = 10;

/// A log-style storage channel: messages have increasing IDs and can only be appended or deleted.
#[async_trait]
pub trait Remote: Send + Sync + 'static {
    /// Up to 100 of the newest messages with `min_id < id < before` (`before == 0`: from the newest), in descending ID order.
    async fn history(&self, min_id: i32, before: i32) -> RResult<Vec<RemoteMsg>>;
    async fn send_text(&self, text: &str, random_id: i64) -> RResult<()>;
    async fn save_part(&self, file_id: i64, part: i32, total: i32, big: bool, bytes: Vec<u8>) -> RResult<()>;
    async fn send_file(&self, up: &Uploaded, caption: &str, thumb: Option<Vec<u8>>, random_id: i64) -> RResult<i32>;
    /// Turns uploaded parts into a document without posting it.
    async fn stage(&self, up: &Uploaded, thumb: Option<Vec<u8>>) -> RResult<Staged>;
    /// Posts up to [`GROUP_MAX`] documents in one request. The IDs match `items`; `None` means sent but the ID is unknown.
    async fn send_group(&self, items: &[Outgoing]) -> RResult<Vec<Option<i32>>>;
    /// `offset` is a multiple of 512 KiB; returns at most 512 KiB.
    async fn read(&self, msg: i32, offset: u64) -> RResult<Vec<u8>>;
    /// `offset` and `len` are multiples of 1 KiB, `len` is at most 512 KiB, and the range stays inside one MiB.
    async fn read_at(&self, msg: i32, offset: u64, len: u32) -> RResult<Vec<u8>>;
    async fn thumb(&self, msg: i32) -> RResult<Option<Vec<u8>>>;
    async fn delete(&self, msgs: &[i32]) -> RResult<()>;
    /// Maximum number of 512 KiB parts in one file.
    fn max_parts(&self) -> u32;
    async fn logout(&self) {}

    // ---- sharing: every share is a channel of its own ----

    /// The media of existing messages, ready to be posted again without uploading anything.
    async fn refer(&self, msgs: &[i32]) -> RResult<Vec<Option<Staged>>>;
    /// Creates a private channel for a share.
    async fn new_channel(&self, title: &str, about: &str) -> RResult<Chan>;
    /// Another channel of the same account.
    fn channel(&self, chan: Chan) -> Arc<dyn Remote>;
    /// A new invite link to this channel. `until`: nobody can join after this time (0: no limit).
    /// `ask`: the owner approves everyone who wants in.
    async fn invite(&self, until: i64, ask: bool) -> RResult<String>;
    /// Follows an invite link, given without its address.
    async fn join(&self, hash: &str) -> RResult<Joined>;
    /// Deletes this share channel for everyone. Refuses any channel that is not a share.
    async fn destroy(&self) -> RResult<()>;
    async fn leave(&self) -> RResult<()>;
}
