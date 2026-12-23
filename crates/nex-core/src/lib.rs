//! NexDrive core: data model, SQLite store, journal sync, file transfers.
//! Knows nothing about Telegram or Win32; Telegram sits behind the [`remote::Remote`] trait.
pub mod crypto;
pub mod engine;
pub mod lang;
pub mod local;
mod mail;
pub mod model;
pub mod reader;
pub mod remote;
pub mod store;
pub mod stream;
mod sync;
mod transfer;

pub use engine::{Cmd, Engine, Event, Hooks, Purpose};
pub use model::*;
pub use remote::{Remote, RemoteErr};
