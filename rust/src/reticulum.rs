//! Reticulum-style channel — SPEC/features/channel-reticulum.md.

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

use crate::adapters::{AdapterBus, AdapterChannel};
use crate::canonical::{canonical_json, parse_json, JsonValue};
use crate::crypto_box;
use crate::error::{Error, Result};

pub const MAX_PACKET_BYTES: usize = 512;
pub const DEFAULT_MAX_CHUNKS: usize = 32;
pub const DEFAULT_MAX_FILE_BYTES: usize = 4096;
pub const MSG_AAD: &[u8] = b"channel.reticulum.msg";
pub const FILE_AAD: &[u8] = b"channel.reticulum.file";

const FRAGMENT_KEYS: &[&str] = &["count", "id", "index", "payload"];

pub fn reticulum_bus() -> AdapterBus {
    AdapterBus::new("reticulum", MAX_PACKET_BYTES)
}

pub type ReticulumChannel = AdapterChannel;

fn slice_cap(max_chunks: usize) -> Result<usize> {
    if max_chunks < 1 {
        return Err(Error::protocol("max_chunks must be at least 1"));
    }
    let digit_width = max_chunks.to_string().len();
    let overhead = 104 + 2 * digit_width;
    let cap = (MAX_PACKET_BYTES.saturating_sub(overhead)) / 2;
    if cap < 1 {
        return Err(Error::protocol("slice_cap must be at least 1"));
    }
    Ok(cap)
}

pub fn seal_message(
    plaintext: &[u8],
    nonce: &[u8],
    recipient_public: &[u8],
    sender_secret: &[u8],
) -> Result<Vec<u8>> {
    crypto_box::seal(plaintext, nonce, recipient_public, sender_secret, MSG_AAD)
        .map_err(Error::protocol)
}

pub fn open_message(
    sealed: &[u8],
    sender_public: &[u8],
    recipient_secret: &[u8],
) -> Result<Option<Vec<u8>>> {
    match crypto_box::open_box(sealed, sender_public, recipient_secret, MSG_AAD) {
        Ok(v) => Ok(Some(v)),
        Err(_) => Ok(None),
    }
}

pub fn open_file(
    sealed: &[u8],
    sender_public: &[u8],
    recipient_secret: &[u8],
) -> Result<Option<Vec<u8>>> {
    match crypto_box::open_box(sealed, sender_public, recipient_secret, FILE_AAD) {
        Ok(v) => Ok(Some(v)),
        Err(_) => Ok(None),
    }
}

pub fn split_file(
    file_body: &[u8],
    nonce: &[u8],
    recipient_public: &[u8],
    sender_secret: &[u8],
    max_chunks: usize,
    max_file: usize,
) -> Result<Vec<Vec<u8>>> {
    if max_file < 1 {
        return Err(Error::protocol("max_file must be at least 1"));
    }
    if file_body.is_empty() {
        return Err(Error::protocol("empty file"));
    }
    if file_body.len() > max_file {
        return Err(Error::protocol("file exceeds max_file"));
    }
    let slice_cap = slice_cap(max_chunks)?;
    let sealed = crypto_box::seal(file_body, nonce, recipient_public, sender_secret, FILE_AAD)
        .map_err(Error::protocol)?;
    let frag_id = hex::encode(Sha256::digest(&sealed));
    let n_frags = sealed.len().div_ceil(slice_cap);
    if n_frags > max_chunks {
        return Err(Error::protocol("file needs too many chunks"));
    }
    let mut out = Vec::with_capacity(n_frags);
    for index in 0..n_frags {
        let start = index * slice_cap;
        let chunk = &sealed[start..std::cmp::min(start + slice_cap, sealed.len())];
        let mut obj = BTreeMap::new();
        obj.insert("count".to_owned(), JsonValue::Number(n_frags as i64));
        obj.insert("id".to_owned(), JsonValue::String(frag_id.clone()));
        obj.insert("index".to_owned(), JsonValue::Number(index as i64));
        obj.insert(
            "payload".to_owned(),
            JsonValue::String(bytes_to_hex_lower(chunk)),
        );
        let text =
            canonical_json(&JsonValue::Object(obj)).map_err(|e| Error::protocol(e.to_string()))?;
        let raw = text.as_bytes();
        if raw.len() > MAX_PACKET_BYTES {
            return Err(Error::protocol("fragment datagram too large"));
        }
        out.push(raw.to_vec());
    }
    Ok(out)
}

pub fn split_file_default(
    file_body: &[u8],
    nonce: &[u8],
    recipient_public: &[u8],
    sender_secret: &[u8],
) -> Result<Vec<Vec<u8>>> {
    split_file(
        file_body,
        nonce,
        recipient_public,
        sender_secret,
        DEFAULT_MAX_CHUNKS,
        DEFAULT_MAX_FILE_BYTES,
    )
}

pub struct ParsedFragment {
    pub count: usize,
    pub id: String,
    pub index: usize,
    pub payload: String,
}

pub fn parse_fragment(datagram: &[u8]) -> Result<ParsedFragment> {
    if datagram.len() > MAX_PACKET_BYTES {
        return Err(Error::protocol("datagram too large"));
    }
    let text =
        std::str::from_utf8(datagram).map_err(|_| Error::protocol("datagram is not UTF-8"))?;
    if text.chars().any(|ch| ch.is_whitespace()) {
        return Err(Error::protocol("datagram contains whitespace"));
    }
    let value = parse_json(text).map_err(|e| Error::protocol(e.to_string()))?;
    let encoded = canonical_json(&value).map_err(|e| Error::protocol(e.to_string()))?;
    if encoded != text {
        return Err(Error::protocol("datagram is not canonical JSON"));
    }
    let obj = value
        .as_object()
        .ok_or_else(|| Error::protocol("fragment must be a JSON object"))?;
    let keys: BTreeSet<&String> = obj.keys().collect();
    let expected: BTreeSet<&str> = FRAGMENT_KEYS.iter().copied().collect();
    let got: BTreeSet<&str> = keys.iter().map(|s| s.as_str()).collect();
    if got != expected {
        return Err(Error::protocol(
            "fragment keys must be count, id, index, payload",
        ));
    }
    let count = parse_nonneg_int(
        obj.get("count").ok_or_else(|| Error::protocol("count"))?,
        "count",
    )?;
    if count < 1 {
        return Err(Error::protocol("count must be at least 1"));
    }
    let index = parse_nonneg_int(
        obj.get("index").ok_or_else(|| Error::protocol("index"))?,
        "index",
    )?;
    let frag_id = obj
        .get("id")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| Error::protocol("id must be 64 lowercase hex characters"))?;
    if !valid_hex64(frag_id) {
        return Err(Error::protocol("id must be 64 lowercase hex characters"));
    }
    let payload = obj
        .get("payload")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| Error::protocol("payload must be non-empty lowercase hex"))?;
    if payload.is_empty() || !valid_hex(payload) || payload.len() % 2 != 0 {
        return Err(Error::protocol("payload must be non-empty lowercase hex"));
    }
    if index >= count {
        return Err(Error::protocol("index out of range"));
    }
    Ok(ParsedFragment {
        count,
        id: frag_id.to_owned(),
        index,
        payload: payload.to_owned(),
    })
}

fn parse_nonneg_int(value: &JsonValue, field: &str) -> Result<usize> {
    match value {
        JsonValue::Number(n) if *n >= 0 => Ok(*n as usize),
        _ => Err(Error::protocol(format!("{field} must be an integer"))),
    }
}

fn valid_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn valid_hex32(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn valid_hex(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

struct FragmentSet {
    count: usize,
    parts: BTreeMap<usize, Vec<u8>>,
}

pub struct FileBuffer {
    sets: BTreeMap<String, FragmentSet>,
}

impl FileBuffer {
    pub fn new() -> Self {
        Self {
            sets: BTreeMap::new(),
        }
    }

    pub fn push(&mut self, datagram: &[u8]) -> Result<Option<Vec<u8>>> {
        let frag = parse_fragment(datagram)?;
        let slice_bytes = hex_to_bytes(&frag.payload)?;
        let state = self
            .sets
            .entry(frag.id.clone())
            .or_insert_with(|| FragmentSet {
                count: frag.count,
                parts: BTreeMap::new(),
            });
        if state.count != frag.count {
            return Err(Error::protocol("conflicting fragment count for id"));
        }
        if let Some(existing) = state.parts.get(&frag.index) {
            if existing == &slice_bytes {
                return Ok(None);
            }
            return Err(Error::protocol("conflicting fragment payload for index"));
        }
        state.parts.insert(frag.index, slice_bytes);
        if state.parts.len() < frag.count {
            return Ok(None);
        }
        let set = self.sets.remove(&frag.id).expect("set");
        let mut body = Vec::new();
        for i in 0..frag.count {
            body.extend_from_slice(set.parts.get(&i).expect("part"));
        }
        let digest = hex::encode(Sha256::digest(&body));
        if digest != frag.id {
            return Ok(None);
        }
        Ok(Some(body))
    }
}

impl Default for FileBuffer {
    fn default() -> Self {
        Self::new()
    }
}

pub struct Announcement {
    pub destination: String,
    pub public: String,
}

pub struct AutoDirectory {
    auto: BTreeMap<String, String>,
    rnode: BTreeMap<String, String>,
}

impl AutoDirectory {
    pub fn new() -> Self {
        Self {
            auto: BTreeMap::new(),
            rnode: BTreeMap::new(),
        }
    }

    pub fn announce(
        &mut self,
        segment: &str,
        destination_hex: &str,
        public_hex: &str,
    ) -> Result<()> {
        let map = match segment {
            "auto" => &mut self.auto,
            "rnode" => &mut self.rnode,
            _ => return Err(Error::protocol("segment must be auto or rnode")),
        };
        if !valid_hex32(destination_hex) {
            return Err(Error::protocol("destination must be 32 lowercase hex"));
        }
        if !valid_hex64(public_hex) {
            return Err(Error::protocol("public must be 64 lowercase hex"));
        }
        map.insert(destination_hex.to_owned(), public_hex.to_owned());
        Ok(())
    }

    pub fn discover(&self, segment: &str) -> Result<Vec<Announcement>> {
        let map = match segment {
            "auto" => &self.auto,
            "rnode" => &self.rnode,
            _ => return Err(Error::protocol("segment must be auto or rnode")),
        };
        Ok(map
            .iter()
            .map(|(dest, pub_hex)| Announcement {
                destination: dest.clone(),
                public: pub_hex.clone(),
            })
            .collect())
    }

    fn segment_map(&self, segment: &str) -> Result<&BTreeMap<String, String>> {
        match segment {
            "auto" => Ok(&self.auto),
            "rnode" => Ok(&self.rnode),
            _ => Err(Error::protocol("segment must be auto or rnode")),
        }
    }
}

impl Default for AutoDirectory {
    fn default() -> Self {
        Self::new()
    }
}

pub struct RouteResult {
    pub mode: String,
    pub via: String,
}

pub fn route(
    directory: &AutoDirectory,
    origin_segment: &str,
    dest_hex: &str,
) -> Result<RouteResult> {
    directory.segment_map(origin_segment)?;
    if !valid_hex32(dest_hex) {
        return Err(Error::protocol("destination must be 32 lowercase hex"));
    }
    if directory
        .segment_map(origin_segment)?
        .contains_key(dest_hex)
    {
        return Ok(RouteResult {
            mode: "direct".to_owned(),
            via: String::new(),
        });
    }
    let other = if origin_segment == "auto" {
        "rnode"
    } else {
        "auto"
    };
    if !directory.segment_map(other)?.contains_key(dest_hex) {
        return Ok(RouteResult {
            mode: "none".to_owned(),
            via: String::new(),
        });
    }
    let mut relay_candidates: Vec<String> = Vec::new();
    for (relay_hash, auto_pub) in &directory.auto {
        if relay_hash == dest_hex {
            continue;
        }
        let Some(rnode_pub) = directory.rnode.get(relay_hash) else {
            continue;
        };
        if rnode_pub != auto_pub {
            continue;
        }
        relay_candidates.push(relay_hash.clone());
    }
    if relay_candidates.is_empty() {
        return Ok(RouteResult {
            mode: "none".to_owned(),
            via: String::new(),
        });
    }
    let via = relay_candidates.into_iter().min().unwrap();
    Ok(RouteResult {
        mode: "hop".to_owned(),
        via,
    })
}

fn bytes_to_hex_lower(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn hex_to_bytes(hex: &str) -> Result<Vec<u8>> {
    if hex.len() % 2 != 0 {
        return Err(Error::protocol("payload hex length must be even"));
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    let bytes = hex.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let hi = from_hex(bytes[i])?;
        let lo = from_hex(bytes[i + 1])?;
        out.push((hi << 4) | lo);
        i += 2;
    }
    Ok(out)
}

fn from_hex(b: u8) -> Result<u8> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        _ => Err(Error::protocol("payload must be non-empty lowercase hex")),
    }
}
