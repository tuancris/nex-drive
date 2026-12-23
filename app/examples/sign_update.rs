//! Release tool for the update manifest. Called by tools/release.ps1.
//!   sign_update keygen <private key file> <public key file>
//!   sign_update sign <private key file> <version> <setup exe> <url> <output json>
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use ed25519_dalek::{Signer, SigningKey};

fn key(p: &str) -> SigningKey {
    let b = std::fs::read_to_string(p).expect("private key file");
    SigningKey::from_bytes(&B64.decode(b.trim()).expect("base64").try_into().expect("32 bytes"))
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["keygen", private, public] => {
            assert!(!std::path::Path::new(private).exists(), "{private} already exists");
            let mut b = [0u8; 32];
            getrandom::fill(&mut b).unwrap();
            std::fs::write(private, B64.encode(b)).unwrap();
            std::fs::write(public, B64.encode(SigningKey::from_bytes(&b).verifying_key().to_bytes()) + "\n").unwrap();
        }
        ["sign", private, version, setup, url, out] => {
            let exe = std::fs::read(setup).unwrap();
            let sum = std::env::var("SETUP_SHA256").expect("SETUP_SHA256");
            let payload =
                serde_json::json!({ "version": version, "url": url, "sha256": sum, "size": exe.len() }).to_string();
            let k = key(private);
            let public = include_str!("../../assets/update.pub").trim();
            assert_eq!(B64.encode(k.verifying_key().to_bytes()), public, "this is not the key the app trusts");
            let sig = B64.encode(k.sign(payload.as_bytes()).to_bytes());
            std::fs::write(out, serde_json::json!({ "payload": payload, "sig": sig }).to_string()).unwrap();
        }
        _ => panic!("see the top of this file for usage"),
    }
}
