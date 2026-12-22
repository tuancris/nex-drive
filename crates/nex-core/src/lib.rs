//! Lõi NexDrive: mô hình dữ liệu, kho SQLite, đồng bộ nhật ký, truyền file.
//! Không biết gì về Telegram hay Win32; Telegram nằm sau trait [`remote::Remote`].
pub mod crypto;
pub mod engine;
pub mod lang;
pub mod local;
pub mod model;
pub mod remote;
pub mod store;
pub mod stream;
mod sync;
mod transfer;

pub use engine::{Cmd, Engine, Event, Hooks, Purpose};
pub use model::*;
pub use remote::{Remote, RemoteErr};
