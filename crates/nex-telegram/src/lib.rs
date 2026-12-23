//! Connects NexDrive to Telegram through grammers.
mod login;
mod session;
mod vault;

pub use login::{Account, LoginIn, LoginOut, run_login};
pub use session::Protect;
pub use vault::Vault;

use anyhow::Result;
use grammers_client::Client;
use grammers_mtsender::{ConnectionParams, InvocationError, NoRetries, SenderPool, SenderPoolHandle};
use grammers_session::Session as _;
use grammers_session::updates::UpdatesLike;
use grammers_tl_types as tl;
use nex_core::remote::RemoteErr;
use session::FileSession;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::mpsc;

/// Number of parallel TCP connections to one DC; the whole group shares one auth key.
const CONNS: usize = 3;
const TIMEOUT: Duration = Duration::from_secs(45);

/// Shown in the list of devices in Telegram.
static DEVICE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
pub fn set_device(name: &str) {
    let _ = DEVICE.set(name.into());
}

struct Conn {
    client: Client,
    handle: SenderPoolHandle,
}

/// An open MTProto session, possibly not signed in yet.
pub struct Tg {
    conns: Vec<Conn>,
    next: AtomicUsize,
    pub(crate) session: Arc<FileSession>,
    pub(crate) api_id: i32,
    pub(crate) api_hash: String,
    /// DCs other than the home DC where the connections are already authorized.
    imported: tokio::sync::Mutex<Vec<(usize, i32)>>,
}

impl Tg {
    /// Must be called inside a tokio runtime.
    pub fn open(file: &Path, api_id: i32, api_hash: &str, protect: Protect) -> Result<(Arc<Tg>, mpsc::Receiver<UpdatesLike>)> {
        let session = Arc::new(FileSession::open(file, protect));
        let mut conns = vec![];
        let mut updates = None;
        for i in 0..CONNS {
            let params = ConnectionParams {
                device_model: DEVICE.get().map_or("NexDrive", |s| s).into(),
                app_version: env!("CARGO_PKG_VERSION").into(),
                retry_policy: Box::new(NoRetries),
                ..Default::default()
            };
            let SenderPool { runner, handle, updates: mut rx } =
                SenderPool::with_configuration(session.clone(), api_id, params);
            tokio::spawn(runner.run());
            conns.push(Conn { handle: handle.thin.clone(), client: Client::new(handle) });
            if i == 0 {
                updates = Some(rx);
            } else {
                tokio::spawn(async move { while rx.recv().await.is_some() {} });
            }
        }
        let tg = Tg { conns, next: 0.into(), session, api_id, api_hash: api_hash.into(), imported: Default::default() };
        Ok((Arc::new(tg), updates.unwrap()))
    }

    pub(crate) fn home(&self) -> i32 {
        self.session.home_dc_id().unwrap_or(2)
    }
    pub(crate) fn client(&self) -> &Client {
        &self.conns[0].client
    }

    async fn on<R: tl::RemoteCall>(&self, i: usize, dc: i32, req: &R) -> Result<R::Return, InvocationError> {
        let c = &self.conns[i];
        match tokio::time::timeout(TIMEOUT, c.client.invoke_in_dc(dc, req)).await {
            Ok(r) => r,
            Err(_) => {
                // The connection hangs: drop it so the next attempt opens a new one.
                c.handle.disconnect_from_dc(dc);
                Err(InvocationError::Io(std::io::ErrorKind::TimedOut.into()))
            }
        }
    }

    pub(crate) async fn call<R: tl::RemoteCall>(&self, req: &R) -> Result<R::Return, InvocationError> {
        self.on(0, self.home(), req).await
    }

    /// Data transfer request: spread over the connections, requesting authorization on other DCs as needed.
    pub(crate) async fn bulk<R: tl::RemoteCall>(&self, dc: i32, req: &R) -> Result<R::Return, InvocationError> {
        let home = self.home();
        let i = self.next.fetch_add(1, Ordering::Relaxed) % CONNS;
        if dc == home {
            return self.on(i, dc, req).await;
        }
        // The first connection creates the key for a foreign DC; use only that one so connections do not overwrite each other's key.
        for again in [true, false] {
            match self.on(0, dc, req).await {
                Err(e) if again && e.is("AUTH_KEY_UNREGISTERED") => {
                    let mut done = self.imported.lock().await;
                    if !done.contains(&(0, dc)) {
                        let tl::enums::auth::ExportedAuthorization::Authorization(a) =
                            self.call(&tl::functions::auth::ExportAuthorization { dc_id: dc }).await?;
                        self.on(0, dc, &tl::functions::auth::ImportAuthorization { id: a.id, bytes: a.bytes }).await?;
                        done.push((0, dc));
                    }
                }
                r => return r,
            }
        }
        unreachable!()
    }

    pub(crate) async fn switch_home(&self, dc: i32) {
        let old = self.home();
        for c in &self.conns {
            c.handle.disconnect_from_dc(old);
        }
        let _ = self.session.set_home_dc_id(dc).await;
    }

    pub async fn ping(&self) -> Result<()> {
        self.call(&tl::functions::Ping { ping_id: 1 }).await?;
        Ok(())
    }

    /// Moves the session file, once the account it belongs to is known.
    pub fn relocate(&self, to: &Path) -> std::io::Result<()> {
        self.session.relocate(to)
    }

    /// Revokes the session on Telegram and deletes it from this PC.
    pub async fn logout(&self) {
        let _ = self.call(&tl::functions::auth::LogOut {}).await;
        self.session.forget();
        self.close();
    }

    /// Drops connections that probably died while the phone was asleep or changed networks. Requests retry on new ones.
    pub fn reconnect(&self) {
        for c in &self.conns {
            c.handle.disconnect_from_dc(self.home());
        }
    }

    pub fn close(&self) {
        for c in &self.conns {
            c.handle.quit();
        }
    }
}

impl Drop for Tg {
    fn drop(&mut self) {
        self.close();
    }
}

pub(crate) fn err(e: InvocationError) -> RemoteErr {
    match &e {
        InvocationError::Rpc(r) => match r.code {
            420 => RemoteErr::Flood(r.value.unwrap_or(30) as u64),
            401 => RemoteErr::Auth,
            _ if r.is("FILE_PART*") || r.is("FILE_ID_INVALID") || r.is("FILE_REFERENCE_*") => RemoteErr::PartsExpired,
            _ if r.is("RANDOM_ID_DUPLICATE") => RemoteErr::Duplicate,
            c if c < 0 || c >= 500 => RemoteErr::Net(r.to_string()),
            _ => RemoteErr::Other(r.to_string()),
        },
        InvocationError::Deserialize(_) | InvocationError::InvalidDc | InvocationError::Session(_) => {
            RemoteErr::Other(e.to_string())
        }
        _ => RemoteErr::Net(e.to_string()),
    }
}
