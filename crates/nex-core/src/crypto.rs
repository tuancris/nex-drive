//! Optional end-to-end encryption. The master key is derived from the password with Argon2id and never leaves the PC.
use crate::model::{KeyInfo, random};
use anyhow::{Result, anyhow};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use chacha20poly1305::{Key, KeyInit, XChaCha20Poly1305, XNonce, aead::Aead};

pub type Master = [u8; 32];
const CHECK: &[u8] = b"nexdrive-key-v1";

fn derive(pass: &str, salt: &[u8]) -> Result<Master> {
    let p = argon2::Params::new(64 * 1024, 3, 1, Some(32)).map_err(|e| anyhow!("{e}"))?;
    let mut out = [0; 32];
    argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, p)
        .hash_password_into(pass.as_bytes(), salt, &mut out)
        .map_err(|e| anyhow!("{e}"))?;
    Ok(out)
}

pub fn create(pass: &str) -> Result<(Master, KeyInfo)> {
    let salt = random::<16>();
    let m = derive(pass, &salt)?;
    Ok((m, KeyInfo { salt: B64.encode(salt), check: B64.encode(seal(&m, CHECK)) }))
}

/// `None` when the password is wrong.
pub fn unlock(pass: &str, info: &KeyInfo) -> Result<Option<Master>> {
    let m = derive(pass, &B64.decode(&info.salt)?)?;
    Ok(matches(&m, info).then_some(m))
}
pub fn matches(m: &Master, info: &KeyInfo) -> bool {
    B64.decode(&info.check).ok().and_then(|c| open(m, &c)).is_some_and(|p| p == CHECK)
}

/// Small data (captions, journal, snapshots): a random nonce is stored at the front.
pub fn seal(m: &Master, data: &[u8]) -> Vec<u8> {
    let n = random::<24>();
    let mut out = n.to_vec();
    let c = XChaCha20Poly1305::new(Key::from_slice(m));
    out.extend(c.encrypt(XNonce::from_slice(&n), data).expect("in-memory encryption cannot fail"));
    out
}
pub fn open(m: &Master, data: &[u8]) -> Option<Vec<u8>> {
    let (n, ct) = data.split_at_checked(24)?;
    XChaCha20Poly1305::new(Key::from_slice(m)).decrypt(XNonce::from_slice(n), ct).ok()
}

/// Every file has its own key, so the part index is a sufficient nonce and never repeats.
/// Requirement: a file ID must only ever be used for one content.
pub struct FileCipher(XChaCha20Poly1305);
/// The key of one file. It opens that file and nothing else, so it can be given away.
pub fn file_key(m: &Master, file: &str) -> Master {
    let mut h = blake3::Hasher::new_derive_key("nexdrive 2026 file key v1");
    h.update(m).update(file.as_bytes());
    *h.finalize().as_bytes()
}
/// The key of a shared file that is not encrypted in the vault.
pub fn shared_file_key(share: &Master, file: &str) -> Master {
    let mut h = blake3::Hasher::new_derive_key("nexdrive 2026 shared file key v1");
    h.update(share).update(file.as_bytes());
    *h.finalize().as_bytes()
}
/// The key of a share: the secret from its link and, if there is one, its password.
pub fn share_key(secret: &Master, pass: Option<&str>) -> Result<Master> {
    let mut h = blake3::Hasher::new_derive_key("nexdrive 2026 share key v1");
    h.update(secret);
    if let Some(p) = pass {
        h.update(&derive(p, secret)?);
    }
    Ok(*h.finalize().as_bytes())
}
/// Tells a wrong share password from the right one without asking Telegram.
pub fn share_check(key: &Master) -> [u8; 4] {
    let h = blake3::derive_key("nexdrive 2026 share check v1", key);
    [h[0], h[1], h[2], h[3]]
}

impl FileCipher {
    pub fn new(m: &Master, file: &str) -> Self {
        Self::from_key(&file_key(m, file))
    }
    pub fn from_key(k: &Master) -> Self {
        FileCipher(XChaCha20Poly1305::new(Key::from_slice(k)))
    }
    fn nonce(i: u64) -> [u8; 24] {
        let mut n = [0; 24];
        n[..8].copy_from_slice(&i.to_le_bytes());
        n
    }
    pub fn seal(&self, i: u64, data: &[u8]) -> Vec<u8> {
        self.0.encrypt(XNonce::from_slice(&Self::nonce(i)), data).expect("in-memory encryption cannot fail")
    }
    pub fn open(&self, i: u64, data: &[u8]) -> Option<Vec<u8>> {
        self.0.decrypt(XNonce::from_slice(&Self::nonce(i)), data).ok()
    }
}
