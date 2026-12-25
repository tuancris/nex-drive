//! NexDrive core: data model, SQLite store, journal sync, file transfers.
//! Knows nothing about Telegram or Win32; Telegram sits behind the [`remote::Remote`] trait.
pub mod crypto;
pub mod engine;
pub mod lang;
pub mod local;
mod mail;
mod mp4;
pub mod model;
mod previews;
mod share;
pub mod reader;
pub mod remote;
pub mod store;
pub mod stream;
mod sync;
mod transfer;
pub mod update;
mod verify;

pub use engine::{Cmd, DocIn, Engine, Event, Hooks, Os, Purpose};
pub use model::*;
pub use remote::{Remote, RemoteErr};
pub use share::{ShareInfo, ShareLink, ShareOpts};
pub use verify::Check;
