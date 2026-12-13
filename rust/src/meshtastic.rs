//! Meshtastic LoRa channel and envelope fragments — SPEC/features/channel-meshtastic.md.

use std::collections::{BTreeMap, BTreeSet};

use crate::adapters::{AdapterBus, AdapterChannel};
use crate::canonical::{canonical_json, parse_json, JsonValue};
use crate::envelope::Envelope;
use crate::error::{Error, Result};

pub const DATA_PAYLOAD_LEN: usize = 237;
pub const MESHTASTIC_PORTNUM: u32 = 256;
pub const DEFAULT_MAX_FRAGMENTS: usize = 16;
pub const DEFAULT_MAX_ENVELOPE_BYTES: usize = 1024;

const FRAGMENT_KEYS: &[&str] = &["count", "id", "index", "payload"];

pub fn meshtastic_bus() -> AdapterBus {
    AdapterBus::new("meshtastic", DATA_PAYLOAD_LEN)
}

pub type MeshtasticChannel = AdapterChannel;

fn slice_cap(max_count: usize) -> Result<usize> {
    if max_count < 1 {
        return Err(Error::protocol("max_count must be at least 1"));
    }
    let digit_width = max_count.to_string().len();
    let overhead = 104 + 2 * digit_width;
    let cap = (DATA_PAYLOAD_LEN.saturating_sub(overhead)) / 2;
    if cap < 1 {
        return Err(Error::protocol("slice_cap must be at least 1"));
    }
    Ok(cap)
}

pub fn split_envelope(body: &[u8], max_count: usize, max_envelope: usize) -> Result<Vec<Vec<u8>>> {
    if max_envelope < 1 {
        return Err(Error::protocol("max_envelope must be at least 1"));
    }
    let slice_cap = slice_cap(max_count)?;
    if body.is_empty() {
        return Err(Error::protocol("empty envelope body"));
    }
    let env = Envelope::parse_bytes(body, Some(0))
        .map_err(|_| Error::protocol("body is not an envelope"))?;
    if body.len() > max_envelope {
        return Err(Error::protocol("envelope exceeds max_envelope"));
    }
    let n_frags = body.len().div_ceil(slice_cap);
    if n_frags > max_count {
        return Err(Error::protocol("envelope needs too many fragments"));
    }
    let mut out = Vec::with_capacity(n_frags);
    for index in 0..n_frags {
        let start = index * slice_cap;
        let chunk = &body[start..std::cmp::min(start + slice_cap, body.len())];
        let mut obj = BTreeMap::new();
        obj.insert("count".to_owned(), JsonValue::Number(n_frags as i64));
        obj.insert("id".to_owned(), JsonValue::String(env.id.clone()));
        obj.insert("index".to_owned(), JsonValue::Number(index as i64));
        obj.insert(
            "payload".to_owned(),
            JsonValue::String(bytes_to_hex_lower(chunk)),
        );
        let text =
            canonical_json(&JsonValue::Object(obj)).map_err(|e| Error::protocol(e.to_string()))?;
        let raw = text.as_bytes();
        if raw.len() > DATA_PAYLOAD_LEN {
            return Err(Error::protocol("fragment datagram too large"));
        }
        out.push(raw.to_vec());
    }
    Ok(out)
}

pub fn split_envelope_default(body: &[u8]) -> Result<Vec<Vec<u8>>> {
    split_envelope(body, DEFAULT_MAX_FRAGMENTS, DEFAULT_MAX_ENVELOPE_BYTES)
}

fn bytes_to_hex_lower(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(s, "{b:02x}");
    }
    s
}

pub struct ParsedFragment {
    pub count: usize,
    pub id: String,
    pub index: usize,
    pub payload: String,
}

pub fn parse_fragment(datagram: &[u8]) -> Result<ParsedFragment> {
    if datagram.len() > DATA_PAYLOAD_LEN {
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

fn valid_hex(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

struct FragmentSet {
    count: usize,
    parts: BTreeMap<usize, Vec<u8>>,
}

pub struct FragmentBuffer {
    sets: BTreeMap<String, FragmentSet>,
}

impl FragmentBuffer {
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
        let env = match Envelope::parse_bytes(&body, Some(0)) {
            Ok(e) => e,
            Err(_) => return Ok(None),
        };
        if env.id != frag.id {
            return Ok(None);
        }
        Ok(Some(body))
    }
}

impl Default for FragmentBuffer {
    fn default() -> Self {
        Self::new()
    }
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
