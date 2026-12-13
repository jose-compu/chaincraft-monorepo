//! Kademlia-style DHT table — SPEC/features/protocol-dht.md.

use std::collections::BTreeMap;

use crate::canonical::JsonValue;
use crate::error::{Error, Result};
use crate::object::Protocol;

pub const K: usize = 4;
pub const MAX_VALUES: usize = 32;
pub const MAX_VALUE_BYTES: usize = 256;
pub const ID_HEX: usize = 64;
pub const WIRE_TYPE: &str = "app.dht";

fn parse_id(value: Option<&JsonValue>) -> Option<[u8; 32]> {
    let text = value.and_then(JsonValue::as_str)?;
    if text.len() != ID_HEX
        || !text
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return None;
    }
    let raw = hex::decode(text).ok()?;
    if raw.len() != 32 {
        return None;
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&raw);
    Some(out)
}

fn id_hex(raw: &[u8; 32]) -> String {
    hex::encode(raw)
}

fn xor_id(a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
    let mut out = [0u8; 32];
    for i in 0..32 {
        out[i] = a[i] ^ b[i];
    }
    out
}

fn bucket_index(xored: &[u8; 32]) -> Option<u32> {
    if xored.iter().all(|b| *b == 0) {
        return None;
    }
    for (i, byte) in xored.iter().enumerate() {
        if *byte != 0 {
            let zeros = byte.leading_zeros();
            return Some(255 - (i as u32 * 8 + zeros));
        }
    }
    None
}

fn parse_hex_value(value: Option<&JsonValue>) -> Option<Vec<u8>> {
    let text = value.and_then(JsonValue::as_str)?;
    if text.is_empty() || text.len() % 2 != 0 {
        return None;
    }
    if !text
        .bytes()
        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return None;
    }
    let raw = hex::decode(text).ok()?;
    if !(1..=MAX_VALUE_BYTES).contains(&raw.len()) {
        return None;
    }
    Some(raw)
}

#[derive(Clone, Debug)]
enum Last {
    Ping { from: String },
    Store { key: String },
    FindNode { target: String, nodes: Vec<String> },
    FindValueHit { key: String, value: String },
    FindValueMiss { key: String, nodes: Vec<String> },
}

pub struct DhtTable {
    self_id: [u8; 32],
    self_hex: String,
    buckets: BTreeMap<u32, Vec<String>>,
    values: BTreeMap<String, String>,
    last: Option<Last>,
}

impl DhtTable {
    pub fn new(self_id: &str) -> Result<Self> {
        let raw = parse_id_from_str(self_id)?;
        Ok(Self {
            self_id: raw,
            self_hex: self_id.to_owned(),
            buckets: BTreeMap::new(),
            values: BTreeMap::new(),
            last: None,
        })
    }

    pub fn state_value(&self) -> JsonValue {
        let buckets: Vec<JsonValue> = self
            .buckets
            .iter()
            .filter(|(_, ids)| !ids.is_empty())
            .map(|(index, ids)| {
                let id_values: Vec<JsonValue> =
                    ids.iter().map(|id| JsonValue::String(id.clone())).collect();
                JsonValue::object([
                    ("index".into(), JsonValue::Number(i64::from(*index))),
                    ("ids".into(), JsonValue::Array(id_values)),
                ])
            })
            .collect();
        let values: Vec<JsonValue> = self
            .values
            .iter()
            .map(|(key, value)| {
                JsonValue::object([
                    ("key".into(), JsonValue::String(key.clone())),
                    ("value".into(), JsonValue::String(value.clone())),
                ])
            })
            .collect();
        let last = match &self.last {
            None => JsonValue::Null,
            Some(Last::Ping { from }) => JsonValue::object([
                ("op".into(), JsonValue::String("ping".into())),
                ("from".into(), JsonValue::String(from.clone())),
            ]),
            Some(Last::Store { key }) => JsonValue::object([
                ("op".into(), JsonValue::String("store".into())),
                ("key".into(), JsonValue::String(key.clone())),
            ]),
            Some(Last::FindNode { target, nodes }) => JsonValue::object([
                ("op".into(), JsonValue::String("find_node".into())),
                ("target".into(), JsonValue::String(target.clone())),
                (
                    "nodes".into(),
                    JsonValue::Array(nodes.iter().map(|n| JsonValue::String(n.clone())).collect()),
                ),
            ]),
            Some(Last::FindValueHit { key, value }) => JsonValue::object([
                ("op".into(), JsonValue::String("find_value".into())),
                ("key".into(), JsonValue::String(key.clone())),
                ("value".into(), JsonValue::String(value.clone())),
            ]),
            Some(Last::FindValueMiss { key, nodes }) => JsonValue::object([
                ("op".into(), JsonValue::String("find_value".into())),
                ("key".into(), JsonValue::String(key.clone())),
                (
                    "nodes".into(),
                    JsonValue::Array(nodes.iter().map(|n| JsonValue::String(n.clone())).collect()),
                ),
            ]),
        };
        JsonValue::object([
            ("self".into(), JsonValue::String(self.self_hex.clone())),
            ("buckets".into(), JsonValue::Array(buckets)),
            ("values".into(), JsonValue::Array(values)),
            ("last".into(), last),
        ])
    }

    fn validate(&self, message: &JsonValue) -> Option<Parsed> {
        let obj = message.as_object()?;
        if obj.get("app").and_then(JsonValue::as_str) != Some("dht") {
            return None;
        }
        let from = parse_id(obj.get("from"))?;
        if from == self.self_id {
            return None;
        }
        let from_hex = id_hex(&from);
        let op = obj.get("op").and_then(JsonValue::as_str)?.to_owned();
        match op.as_str() {
            "ping" => {
                let to = parse_id(obj.get("to"))?;
                if to != self.self_id {
                    return None;
                }
                Some(Parsed {
                    from_hex,
                    op,
                    store: None,
                    target: None,
                    key: None,
                })
            }
            "store" => {
                let key = parse_id(obj.get("key"))?;
                let value_raw = parse_hex_value(obj.get("value"))?;
                let key_hex = id_hex(&key);
                let value_hex = hex::encode(value_raw);
                if !self.values.contains_key(&key_hex) && self.values.len() >= MAX_VALUES {
                    return None;
                }
                Some(Parsed {
                    from_hex,
                    op,
                    store: Some((key_hex, value_hex)),
                    target: None,
                    key: None,
                })
            }
            "find_node" => {
                let target = parse_id(obj.get("target"))?;
                Some(Parsed {
                    from_hex,
                    op,
                    store: None,
                    target: Some(id_hex(&target)),
                    key: None,
                })
            }
            "find_value" => {
                let key = parse_id(obj.get("key"))?;
                Some(Parsed {
                    from_hex,
                    op,
                    store: None,
                    target: None,
                    key: Some(id_hex(&key)),
                })
            }
            _ => None,
        }
    }

    fn maybe_insert(&mut self, from_hex: &str) {
        let from = match parse_id_from_str(from_hex) {
            Ok(id) => id,
            Err(_) => return,
        };
        let xored = xor_id(&self.self_id, &from);
        let Some(index) = bucket_index(&xored) else {
            return;
        };
        let bucket = self.buckets.entry(index).or_default();
        if bucket.contains(&from_hex.to_owned()) || bucket.len() >= K {
            return;
        }
        bucket.push(from_hex.to_owned());
    }

    fn closest(&self, target_hex: &str) -> Vec<String> {
        let Ok(target) = parse_id_from_str(target_hex) else {
            return Vec::new();
        };
        let mut candidates: Vec<([u8; 32], String)> = Vec::new();
        for ids in self.buckets.values() {
            for node_hex in ids {
                let Ok(node) = parse_id_from_str(node_hex) else {
                    continue;
                };
                if node == self.self_id {
                    continue;
                }
                candidates.push((xor_id(&target, &node), node_hex.clone()));
            }
        }
        candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        candidates
            .into_iter()
            .take(K)
            .map(|(_, id)| id)
            .collect::<Vec<_>>()
    }
}

struct Parsed {
    from_hex: String,
    op: String,
    store: Option<(String, String)>,
    target: Option<String>,
    key: Option<String>,
}

fn parse_id_from_str(text: &str) -> Result<[u8; 32]> {
    parse_id(Some(&JsonValue::String(text.to_owned())))
        .ok_or_else(|| Error::Protocol("invalid self id".into()))
}

impl Protocol for DhtTable {
    fn accept(&self, message: &JsonValue) -> bool {
        self.validate(message).is_some()
    }

    fn receive(&mut self, message: &JsonValue) {
        let Some(parsed) = self.validate(message) else {
            return;
        };
        let from_hex = parsed.from_hex.clone();
        let op = parsed.op.clone();
        self.maybe_insert(&from_hex);
        match op.as_str() {
            "ping" => {
                self.last = Some(Last::Ping { from: from_hex });
            }
            "store" => {
                let Some((key, value)) = parsed.store else {
                    return;
                };
                self.values.insert(key.clone(), value);
                self.last = Some(Last::Store { key });
            }
            "find_node" => {
                let Some(target) = parsed.target else {
                    return;
                };
                let nodes = self.closest(&target);
                self.last = Some(Last::FindNode { target, nodes });
            }
            "find_value" => {
                let Some(key) = parsed.key else {
                    return;
                };
                if let Some(value) = self.values.get(&key) {
                    self.last = Some(Last::FindValueHit {
                        key,
                        value: value.clone(),
                    });
                } else {
                    let nodes = self.closest(&key);
                    self.last = Some(Last::FindValueMiss { key, nodes });
                }
            }
            _ => {}
        }
    }
}
