//! LXMF store-and-forward messaging over channel.reticulum (SPEC/features/protocol-lxmf.md).

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};

use crate::canonical::{
    bytes_to_hex, canonical_bytes, canonical_json, hex_to_bytes, parse_json, JsonValue,
};
use crate::crypto::{self, Algorithm, ED25519};
use crate::crypto_box;
use crate::error::{Error, Result};

pub const LXMF_AAD: &[u8] = b"protocol.lxmf.envelope";
pub const LXMF_RECEIPT_DOMAIN: &[u8] = b"protocol.lxmf.receipt";
pub const LXMF_STAMP_DOMAIN: &[u8] = b"protocol.lxmf.stamp";
pub const MAX_TITLE_BYTES: usize = 128;
pub const MAX_CONTENT_BYTES: usize = 4096;
pub const MAX_STAMP_DIFFICULTY: u32 = 24;
pub const DEFAULT_PROPAGATION_CAPACITY: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LxmfEnvelope {
    pub ciphertext: String,
    pub destination: String,
    pub digest: String,
    pub sender_box_pub: String,
    pub sender_sign_pub: String,
    pub signature: String,
    pub source: String,
    pub stamp: u64,
    pub stamp_difficulty: u32,
    pub timestamp: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LxmfInner {
    pub content: String,
    pub source: String,
    pub timestamp: i64,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LxmfReceipt {
    pub delivered_at: i64,
    pub destination: String,
    pub digest: String,
    pub recipient_sign_pub: String,
    pub signature: String,
}

fn is_lower_hex(s: &str, expected_len: Option<usize>) -> bool {
    if let Some(n) = expected_len {
        if s.len() != n {
            return false;
        }
    } else if s.is_empty() || s.len() % 2 != 0 {
        return false;
    }
    s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn leading_zero_bits(data: &[u8]) -> u32 {
    let mut bits = 0u32;
    for &byte in data {
        if byte == 0 {
            bits += 8;
        } else {
            bits += byte.leading_zeros();
            break;
        }
    }
    bits
}

pub fn stamp_hash(digest_hex: &str, stamp: u64) -> Result<[u8; 32]> {
    if !is_lower_hex(digest_hex, Some(64)) {
        return Err(Error::protocol("digest must be 64 lowercase hex"));
    }
    let mut hasher = Sha256::new();
    hasher.update(LXMF_STAMP_DOMAIN);
    hasher.update(b":");
    hasher.update(digest_hex.as_bytes());
    hasher.update(b":");
    hasher.update(stamp.to_string().as_bytes());
    Ok(hasher.finalize().into())
}

pub fn verify_stamp(digest_hex: &str, stamp: u64, difficulty: u32) -> bool {
    if !is_lower_hex(digest_hex, Some(64)) || difficulty > MAX_STAMP_DIFFICULTY {
        return false;
    }
    if difficulty == 0 {
        return true;
    }
    match stamp_hash(digest_hex, stamp) {
        Ok(h) => leading_zero_bits(&h) >= difficulty,
        Err(_) => false,
    }
}

pub fn mine_stamp(digest_hex: &str, difficulty: u32, max_iters: u64) -> Result<u64> {
    if !is_lower_hex(digest_hex, Some(64)) {
        return Err(Error::protocol("digest must be 64 lowercase hex"));
    }
    if difficulty > MAX_STAMP_DIFFICULTY {
        return Err(Error::protocol("invalid stamp difficulty"));
    }
    if difficulty == 0 {
        return Ok(0);
    }
    for nonce in 0..max_iters {
        let h = stamp_hash(digest_hex, nonce)?;
        if leading_zero_bits(&h) >= difficulty {
            return Ok(nonce);
        }
    }
    Err(Error::protocol("stamp mining exceeded max_iters"))
}

pub fn compute_digest(
    source: &str,
    destination: &str,
    timestamp: i64,
    sender_sign_pub: &str,
    sender_box_pub: &str,
    ciphertext: &str,
) -> Result<String> {
    let mut map = BTreeMap::new();
    map.insert("ciphertext".into(), JsonValue::String(ciphertext.into()));
    map.insert("destination".into(), JsonValue::String(destination.into()));
    map.insert(
        "sender_box_pub".into(),
        JsonValue::String(sender_box_pub.into()),
    );
    map.insert(
        "sender_sign_pub".into(),
        JsonValue::String(sender_sign_pub.into()),
    );
    map.insert("source".into(), JsonValue::String(source.into()));
    map.insert("timestamp".into(), JsonValue::Number(timestamp));
    let raw = canonical_bytes(&JsonValue::Object(map))?;
    Ok(bytes_to_hex(&Sha256::digest(&raw)))
}

#[allow(clippy::too_many_arguments)]
pub fn seal_lxmf(
    source: &str,
    destination: &str,
    title: &str,
    content: &str,
    timestamp: i64,
    nonce: &[u8],
    sender_sign_sec: &[u8],
    sender_box_sec: &[u8],
    recipient_box_pub: &[u8],
    stamp_difficulty: u32,
) -> Result<LxmfEnvelope> {
    if !is_lower_hex(source, Some(32)) {
        return Err(Error::protocol("source must be 32 lowercase hex"));
    }
    if !is_lower_hex(destination, Some(32)) {
        return Err(Error::protocol("destination must be 32 lowercase hex"));
    }
    if title.len() > MAX_TITLE_BYTES {
        return Err(Error::protocol("title exceeds MAX_TITLE_BYTES"));
    }
    if content.len() > MAX_CONTENT_BYTES {
        return Err(Error::protocol("content exceeds MAX_CONTENT_BYTES"));
    }
    if timestamp < 0 {
        return Err(Error::protocol("timestamp must be non-negative"));
    }
    if stamp_difficulty > MAX_STAMP_DIFFICULTY {
        return Err(Error::protocol("invalid stamp_difficulty"));
    }

    let mut inner_map = BTreeMap::new();
    inner_map.insert("content".into(), JsonValue::String(content.into()));
    inner_map.insert("source".into(), JsonValue::String(source.into()));
    inner_map.insert("timestamp".into(), JsonValue::Number(timestamp));
    inner_map.insert("title".into(), JsonValue::String(title.into()));
    let inner_bytes = canonical_bytes(&JsonValue::Object(inner_map))?;

    let sealed = crypto_box::seal(
        &inner_bytes,
        nonce,
        recipient_box_pub,
        sender_box_sec,
        LXMF_AAD,
    )
    .map_err(Error::protocol)?;
    let ciphertext = bytes_to_hex(&sealed);
    let sender_box_pub =
        bytes_to_hex(&crypto_box::public_key(sender_box_sec).map_err(Error::protocol)?);
    let sender_sign_pub =
        crypto::public_key_hex(Algorithm::Ed25519, sender_sign_sec).map_err(Error::protocol)?;
    let digest = compute_digest(
        source,
        destination,
        timestamp,
        &sender_sign_pub,
        &sender_box_pub,
        &ciphertext,
    )?;
    let digest_bytes = hex_to_bytes(&digest)?;
    let sig = crypto::sign(Algorithm::Ed25519, &digest_bytes, sender_sign_sec, None)
        .map_err(Error::protocol)?;
    let stamp = mine_stamp(&digest, stamp_difficulty, 1_000_000)?;

    Ok(LxmfEnvelope {
        ciphertext,
        destination: destination.into(),
        digest,
        sender_box_pub,
        sender_sign_pub,
        signature: bytes_to_hex(&sig.signature),
        source: source.into(),
        stamp,
        stamp_difficulty,
        timestamp,
    })
}

pub fn verify_lxmf(envelope: &LxmfEnvelope, min_difficulty: u32) -> bool {
    if !is_lower_hex(&envelope.source, Some(32))
        || !is_lower_hex(&envelope.destination, Some(32))
        || !is_lower_hex(&envelope.digest, Some(64))
        || !is_lower_hex(&envelope.sender_sign_pub, Some(64))
        || !is_lower_hex(&envelope.sender_box_pub, Some(64))
        || !is_lower_hex(&envelope.signature, Some(128))
        || !is_lower_hex(&envelope.ciphertext, None)
    {
        return false;
    }
    if envelope.timestamp < 0
        || envelope.stamp_difficulty > MAX_STAMP_DIFFICULTY
        || envelope.stamp_difficulty < min_difficulty
    {
        return false;
    }
    let expected = match compute_digest(
        &envelope.source,
        &envelope.destination,
        envelope.timestamp,
        &envelope.sender_sign_pub,
        &envelope.sender_box_pub,
        &envelope.ciphertext,
    ) {
        Ok(d) => d,
        Err(_) => return false,
    };
    if expected != envelope.digest {
        return false;
    }
    let (digest_bytes, sig_bytes, pub_bytes) = match (
        hex_to_bytes(&envelope.digest),
        hex_to_bytes(&envelope.signature),
        hex_to_bytes(&envelope.sender_sign_pub),
    ) {
        (Ok(d), Ok(s), Ok(p)) => (d, s, p),
        _ => return false,
    };
    if !crypto::verify(ED25519, &digest_bytes, &sig_bytes, &pub_bytes) {
        return false;
    }
    verify_stamp(&envelope.digest, envelope.stamp, envelope.stamp_difficulty)
}

pub fn open_lxmf(
    envelope: &LxmfEnvelope,
    recipient_box_sec: &[u8],
    min_difficulty: u32,
) -> Option<LxmfInner> {
    if !verify_lxmf(envelope, min_difficulty) {
        return None;
    }
    let sealed = hex_to_bytes(&envelope.ciphertext).ok()?;
    let sender_box_pub = hex_to_bytes(&envelope.sender_box_pub).ok()?;
    let plain = crypto_box::open_box(&sealed, &sender_box_pub, recipient_box_sec, LXMF_AAD).ok()?;
    let text = std::str::from_utf8(&plain).ok()?;
    let val = parse_json(text).ok()?;
    if canonical_json(&val).ok()? != text {
        return None;
    }
    let obj = match val {
        JsonValue::Object(m) => m,
        _ => return None,
    };
    if obj.len() != 4 {
        return None;
    }
    let content = match obj.get("content") {
        Some(JsonValue::String(s)) if s.len() <= MAX_CONTENT_BYTES => s.clone(),
        _ => return None,
    };
    let source = match obj.get("source") {
        Some(JsonValue::String(s)) if s == &envelope.source => s.clone(),
        _ => return None,
    };
    let timestamp = match obj.get("timestamp") {
        Some(JsonValue::Number(t)) if *t == envelope.timestamp => *t,
        _ => return None,
    };
    let title = match obj.get("title") {
        Some(JsonValue::String(s)) if s.len() <= MAX_TITLE_BYTES => s.clone(),
        _ => return None,
    };
    Some(LxmfInner {
        content,
        source,
        timestamp,
        title,
    })
}

fn receipt_hash(digest_hex: &str, destination: &str, delivered_at: i64) -> Result<[u8; 32]> {
    let mut map = BTreeMap::new();
    map.insert("delivered_at".into(), JsonValue::Number(delivered_at));
    map.insert("destination".into(), JsonValue::String(destination.into()));
    map.insert("digest".into(), JsonValue::String(digest_hex.into()));
    let body = canonical_bytes(&JsonValue::Object(map))?;
    let mut hasher = Sha256::new();
    hasher.update(LXMF_RECEIPT_DOMAIN);
    hasher.update(b":");
    hasher.update(&body);
    Ok(hasher.finalize().into())
}

pub fn create_receipt(
    digest_hex: &str,
    destination: &str,
    recipient_sign_sec: &[u8],
    delivered_at: i64,
) -> Result<LxmfReceipt> {
    if !is_lower_hex(digest_hex, Some(64)) {
        return Err(Error::protocol("digest must be 64 lowercase hex"));
    }
    if !is_lower_hex(destination, Some(32)) {
        return Err(Error::protocol("destination must be 32 lowercase hex"));
    }
    if delivered_at < 0 {
        return Err(Error::protocol("delivered_at must be non-negative"));
    }
    let msg32 = receipt_hash(digest_hex, destination, delivered_at)?;
    let sig = crypto::sign(Algorithm::Ed25519, &msg32, recipient_sign_sec, None)
        .map_err(Error::protocol)?;
    Ok(LxmfReceipt {
        delivered_at,
        destination: destination.into(),
        digest: digest_hex.into(),
        recipient_sign_pub: bytes_to_hex(&sig.public_key),
        signature: bytes_to_hex(&sig.signature),
    })
}

pub fn verify_receipt(
    receipt: &LxmfReceipt,
    expected_digest: &str,
    expected_destination: &str,
    expected_sign_pub: &str,
) -> bool {
    if receipt.digest != expected_digest
        || receipt.destination != expected_destination
        || receipt.recipient_sign_pub != expected_sign_pub
    {
        return false;
    }
    if !is_lower_hex(&receipt.digest, Some(64))
        || !is_lower_hex(&receipt.destination, Some(32))
        || !is_lower_hex(&receipt.recipient_sign_pub, Some(64))
        || !is_lower_hex(&receipt.signature, Some(128))
        || receipt.delivered_at < 0
    {
        return false;
    }
    let msg32 = match receipt_hash(&receipt.digest, &receipt.destination, receipt.delivered_at) {
        Ok(m) => m,
        Err(_) => return false,
    };
    let (sig_bytes, pub_bytes) = match (
        hex_to_bytes(&receipt.signature),
        hex_to_bytes(&receipt.recipient_sign_pub),
    ) {
        (Ok(s), Ok(p)) => (s, p),
        _ => return false,
    };
    crypto::verify(ED25519, &msg32, &sig_bytes, &pub_bytes)
}

pub struct PropagationNode {
    pub min_difficulty: u32,
    pub capacity: usize,
    order: Vec<String>,
    by_digest: BTreeMap<String, LxmfEnvelope>,
    receipts: BTreeMap<String, LxmfReceipt>,
}

impl PropagationNode {
    pub fn new(min_difficulty: u32, capacity: usize) -> Result<Self> {
        if min_difficulty > MAX_STAMP_DIFFICULTY {
            return Err(Error::protocol("invalid min_difficulty"));
        }
        if capacity < 1 {
            return Err(Error::protocol("capacity must be at least 1"));
        }
        Ok(Self {
            min_difficulty,
            capacity,
            order: Vec::new(),
            by_digest: BTreeMap::new(),
            receipts: BTreeMap::new(),
        })
    }

    pub fn store(&mut self, envelope: LxmfEnvelope) -> Result<&'static str> {
        if !verify_lxmf(&envelope, self.min_difficulty) {
            return Err(Error::protocol(
                "invalid LXMF envelope or insufficient stamp",
            ));
        }
        if self.by_digest.contains_key(&envelope.digest) {
            return Ok("duplicate");
        }
        if self.order.len() >= self.capacity {
            let evicted = self.order.remove(0);
            self.by_digest.remove(&evicted);
        }
        let digest = envelope.digest.clone();
        self.order.push(digest.clone());
        self.by_digest.insert(digest, envelope);
        Ok("stored")
    }

    pub fn pending_count(&self, destination: Option<&str>) -> usize {
        match destination {
            None => self.by_digest.len(),
            Some(dest) => self
                .by_digest
                .values()
                .filter(|e| e.destination == dest)
                .count(),
        }
    }

    pub fn peek(&self, destination: &str) -> Result<Vec<LxmfEnvelope>> {
        if !is_lower_hex(destination, Some(32)) {
            return Err(Error::protocol("destination must be 32 lowercase hex"));
        }
        let mut items: Vec<LxmfEnvelope> = self
            .by_digest
            .values()
            .filter(|e| e.destination == destination)
            .cloned()
            .collect();
        items.sort_by(|a, b| a.timestamp.cmp(&b.timestamp).then(a.digest.cmp(&b.digest)));
        Ok(items)
    }

    pub fn sync(&mut self, destination: &str) -> Result<Vec<LxmfEnvelope>> {
        let items = self.peek(destination)?;
        if !items.is_empty() {
            for item in &items {
                self.by_digest.remove(&item.digest);
            }
            self.order.retain(|d| self.by_digest.contains_key(d));
        }
        Ok(items)
    }

    pub fn record_receipt(&mut self, receipt: LxmfReceipt) -> bool {
        if !verify_receipt(
            &receipt,
            &receipt.digest,
            &receipt.destination,
            &receipt.recipient_sign_pub,
        ) {
            return false;
        }
        self.receipts.insert(receipt.digest.clone(), receipt);
        true
    }

    pub fn get_receipt(&self, digest_hex: &str) -> Option<LxmfReceipt> {
        self.receipts.get(digest_hex).cloned()
    }
}
