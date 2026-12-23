//! In-memory session, written to a file encrypted by the operating system.
use grammers_session::storages::{MemorySession, MemorySessionError};
use grammers_session::types::*;
use grammers_session::{BoxFuture, Session, SessionData};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use std::collections::HashMap;
use std::net::{SocketAddrV4, SocketAddrV6};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
pub struct Protect {
    pub seal: fn(&[u8]) -> Option<Vec<u8>>,
    pub open: fn(&[u8]) -> Option<Vec<u8>>,
}

#[derive(Serialize, Deserialize, Default)]
struct Disk {
    home: i32,
    dcs: HashMap<i32, DiskDc>,
}
#[derive(Serialize, Deserialize, PartialEq)]
struct DiskDc {
    v4: SocketAddrV4,
    v6: SocketAddrV6,
    auth_key: Option<String>,
}
impl DiskDc {
    fn from(o: &DcOption) -> Self {
        DiskDc { v4: o.ipv4, v6: o.ipv6, auth_key: o.auth_key.map(|k| B64.encode(k)) }
    }
    fn to(&self, id: i32) -> DcOption {
        let auth_key = self.auth_key.as_ref().and_then(|k| B64.decode(k).ok()?.try_into().ok());
        DcOption { id, ipv4: self.v4, ipv6: self.v6, auth_key }
    }
}

pub struct FileSession {
    mem: MemorySession,
    disk: Mutex<Disk>,
    path: Mutex<PathBuf>,
    protect: Protect,
}

impl FileSession {
    pub fn open(path: &Path, protect: Protect) -> Self {
        let mut data = SessionData::default();
        let disk: Option<Disk> = std::fs::read(path)
            .ok()
            .and_then(|b| (protect.open)(&b))
            .and_then(|b| serde_json::from_slice(&b).ok());
        if let Some(d) = &disk {
            data.home_dc = d.home;
            data.dc_options.extend(d.dcs.iter().map(|(id, o)| (*id, o.to(*id))));
        }
        let disk = disk.unwrap_or(Disk { home: data.home_dc, dcs: HashMap::new() });
        FileSession { mem: data.into(), disk: Mutex::new(disk), path: Mutex::new(path.into()), protect }
    }

    fn save(&self, d: &Disk) {
        // If encryption fails, asking for a new sign-in is better than writing the key in plaintext.
        let Some(b) = serde_json::to_vec(d).ok().and_then(|b| (self.protect.seal)(&b)) else { return };
        let path = self.path.lock();
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, b).is_ok() {
            let _ = std::fs::rename(&tmp, &*path);
        }
    }
    pub fn forget(&self) {
        let _d = self.disk.lock();
        let _ = std::fs::remove_file(&*self.path.lock());
    }
    /// Continues in another file; the old one is removed.
    pub fn relocate(&self, to: &Path) -> std::io::Result<()> {
        let _d = self.disk.lock();
        let mut path = self.path.lock();
        std::fs::rename(&*path, to)?;
        *path = to.into();
        Ok(())
    }
}

type R<'a, T> = BoxFuture<'a, Result<T, MemorySessionError>>;
impl Session for FileSession {
    type Error = MemorySessionError;
    fn home_dc_id(&self) -> Result<i32, MemorySessionError> {
        self.mem.home_dc_id()
    }
    fn set_home_dc_id(&self, dc: i32) -> R<'_, ()> {
        {
            let mut d = self.disk.lock();
            d.home = dc;
            self.save(&d);
        }
        self.mem.set_home_dc_id(dc)
    }
    fn dc_option(&self, dc: i32) -> Result<Option<DcOption>, MemorySessionError> {
        self.mem.dc_option(dc)
    }
    fn set_dc_option(&self, o: &DcOption) -> R<'_, ()> {
        {
            let mut d = self.disk.lock();
            let new = DiskDc::from(o);
            if d.dcs.get(&o.id) != Some(&new) {
                d.dcs.insert(o.id, new);
                self.save(&d);
            }
        }
        self.mem.set_dc_option(o)
    }
    fn peer(&self, p: PeerId) -> R<'_, Option<PeerInfo>> {
        self.mem.peer(p)
    }
    fn cache_peer(&self, p: PeerInfo) -> R<'_, ()> {
        self.mem.cache_peer(p)
    }
    fn updates_state(&self) -> R<'_, UpdatesState> {
        self.mem.updates_state()
    }
    fn set_update_state(&self, u: UpdateState) -> R<'_, ()> {
        self.mem.set_update_state(u)
    }
}
