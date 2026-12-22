use async_trait::async_trait;
use std::fmt;

#[derive(Debug, Clone)]
pub enum RemoteErr {
    /// Phải chờ từng này giây.
    Flood(u64),
    /// Phiên đăng nhập không còn hiệu lực.
    Auth,
    /// Server đã bỏ các phần upload dở.
    PartsExpired,
    /// Message đã gửi trước đó với cùng `random_id`.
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
    /// Tên và dung lượng nếu message có file.
    pub file: Option<(String, u64)>,
}

#[derive(Clone, Debug)]
pub struct Uploaded {
    pub file_id: i64,
    pub parts: i32,
    pub big: bool,
    pub name: String,
    pub mime: String,
}

/// Một kênh lưu trữ dạng nhật ký: message có ID tăng dần, chỉ ghi thêm và xoá.
#[async_trait]
pub trait Remote: Send + Sync + 'static {
    /// Tối đa 100 message mới nhất có `min_id < id < before` (`before == 0`: từ mới nhất), giảm dần theo ID.
    async fn history(&self, min_id: i32, before: i32) -> RResult<Vec<RemoteMsg>>;
    async fn send_text(&self, text: &str, random_id: i64) -> RResult<()>;
    async fn save_part(&self, file_id: i64, part: i32, total: i32, big: bool, bytes: Vec<u8>) -> RResult<()>;
    async fn send_file(&self, up: &Uploaded, caption: &str, thumb: Option<Vec<u8>>, random_id: i64) -> RResult<i32>;
    /// `offset` là bội của 512 KiB; trả về tối đa 512 KiB.
    async fn read(&self, msg: i32, offset: u64) -> RResult<Vec<u8>>;
    async fn thumb(&self, msg: i32) -> RResult<Option<Vec<u8>>>;
    async fn delete(&self, msgs: &[i32]) -> RResult<()>;
    /// Số phần 512 KiB tối đa trong một file.
    fn max_parts(&self) -> u32;
    async fn logout(&self) {}
}
