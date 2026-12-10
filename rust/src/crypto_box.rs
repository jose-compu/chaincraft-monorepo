//! X25519 sealed box — SPEC/features/crypto-box.md.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::ChaCha20Poly1305;
use x25519_dalek::{PublicKey, StaticSecret};

const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;

fn require_len(name: &str, data: &[u8], size: usize) -> Result<(), String> {
    if data.len() == size {
        Ok(())
    } else {
        Err(format!("{name} must be {size} bytes"))
    }
}

fn shared(sender_secret: &[u8; 32], recipient_public: &[u8; 32]) -> Result<[u8; 32], String> {
    let secret = StaticSecret::from(*sender_secret);
    let public = PublicKey::from(*recipient_public);
    let bytes = secret.diffie_hellman(&public).to_bytes();
    if bytes == [0u8; KEY_LEN] {
        return Err("zero shared secret".into());
    }
    Ok(bytes)
}

fn parse_key32(data: &[u8], name: &str) -> Result<[u8; 32], String> {
    require_len(name, data, KEY_LEN)?;
    let mut out = [0u8; KEY_LEN];
    out.copy_from_slice(data);
    Ok(out)
}

pub fn public_key(secret: &[u8]) -> Result<[u8; 32], String> {
    let sk = parse_key32(secret, "secret")?;
    let secret = StaticSecret::from(sk);
    Ok(PublicKey::from(&secret).to_bytes())
}

pub fn seal(
    plaintext: &[u8],
    nonce: &[u8],
    recipient_public: &[u8],
    sender_secret: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>, String> {
    let sk = parse_key32(sender_secret, "sender secret")?;
    let pk = parse_key32(recipient_public, "recipient public")?;
    require_len("nonce", nonce, NONCE_LEN)?;
    let key = shared(&sk, &pk)?;
    let cipher = ChaCha20Poly1305::new_from_slice(&key).map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(NONCE_LEN + plaintext.len() + TAG_LEN);
    out.extend_from_slice(nonce);
    let ciphertext = cipher
        .encrypt(
            nonce.into(),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|e| e.to_string())?;
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

pub fn open_box(
    box_bytes: &[u8],
    sender_public: &[u8],
    recipient_secret: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>, String> {
    let sk = parse_key32(recipient_secret, "recipient secret")?;
    let pk = parse_key32(sender_public, "sender public")?;
    if box_bytes.len() < NONCE_LEN + TAG_LEN {
        return Err("box too short".into());
    }
    let (nonce, payload) = box_bytes.split_at(NONCE_LEN);
    let key = shared(&sk, &pk)?;
    let cipher = ChaCha20Poly1305::new_from_slice(&key).map_err(|e| e.to_string())?;
    cipher
        .decrypt(nonce.into(), Payload { msg: payload, aad })
        .map_err(|_| "authentication failed".into())
}
