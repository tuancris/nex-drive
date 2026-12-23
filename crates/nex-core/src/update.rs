//! The signed manifest that announces new versions. Nothing is trusted except its Ed25519 signature.
use anyhow::{Context as _, Result, anyhow};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use serde::{Deserialize, Serialize};

/// Public half of the release key. The private half never leaves the release machine (see tools/release.ps1).
pub const KEY: &str = include_str!("../../../assets/update.pub");

#[derive(Serialize, Deserialize)]
struct Signed {
    /// JSON text of [`Manifest`], signed byte for byte.
    payload: String,
    sig: String,
}
#[derive(Serialize, Deserialize, Clone)]
pub struct Manifest {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

pub fn parse(v: &str) -> Option<[u32; 3]> {
    let mut p = v.split('.').map(|x| x.parse().ok());
    let r = [p.next()??, p.next()??, p.next()??];
    p.next().is_none().then_some(r)
}

pub fn verify(raw: &[u8], key: &str) -> Result<Manifest> {
    let s: Signed = serde_json::from_slice(raw)?;
    let key: [u8; 32] = B64.decode(key.trim())?.try_into().map_err(|_| anyhow!("public key"))?;
    let sig: [u8; 64] = B64.decode(&s.sig)?.try_into().map_err(|_| anyhow!("signature"))?;
    ed25519_dalek::VerifyingKey::from_bytes(&key)?
        .verify_strict(s.payload.as_bytes(), &ed25519_dalek::Signature::from_bytes(&sig))
        .context("the update is not signed by the NexDrive release key")?;
    let m: Manifest = serde_json::from_str(&s.payload)?;
    // The version becomes part of a file name.
    parse(&m.version).ok_or_else(|| anyhow!("version"))?;
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn signed(k: &SigningKey, version: &str) -> Vec<u8> {
        let m = Manifest { version: version.into(), url: "https://x/y".into(), sha256: "00".into(), size: 1 };
        let payload = serde_json::to_string(&m).unwrap();
        let sig = B64.encode(k.sign(payload.as_bytes()).to_bytes());
        serde_json::to_vec(&Signed { payload, sig }).unwrap()
    }

    #[test]
    fn only_the_release_key_is_accepted() {
        let (k, other) = (SigningKey::from_bytes(&[7; 32]), SigningKey::from_bytes(&[8; 32]));
        let public = B64.encode(k.verifying_key().to_bytes());
        assert_eq!(verify(&signed(&k, "1.2.3"), &public).unwrap().version, "1.2.3");
        assert!(verify(&signed(&other, "1.2.3"), &public).is_err());
        let changed = String::from_utf8(signed(&k, "1.2.3")).unwrap().replace("1.2.3", "9.9.9");
        assert!(verify(changed.as_bytes(), &public).is_err());
        assert!(verify(&signed(&k, "1.2.3/../x"), &public).is_err(), "the version is used in a file name");
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(parse("0.10.0") > parse("0.9.9"));
        assert!(parse("0.2.0") <= parse("0.2.0"));
        assert_eq!(parse("1.2"), None);
    }

    #[test]
    fn release_key_is_valid() {
        let k: [u8; 32] = B64.decode(KEY.trim()).unwrap().try_into().unwrap();
        ed25519_dalek::VerifyingKey::from_bytes(&k).unwrap();
    }
}
