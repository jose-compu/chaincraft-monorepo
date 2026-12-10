//! Topic pub/sub — SPEC/features/protocol-pubsub.md.

use std::collections::{BTreeMap, BTreeSet};

use crate::canonical::{JsonValue, MAX_SAFE_INT};
use crate::object::Protocol;

pub const WIRE_TYPE: &str = "app.topic";
pub const MAX_TOPICS: usize = 32;
pub const MAX_SUBSCRIBERS: usize = 32;
pub const MAX_POSTS: usize = 64;
pub const MAX_TEXT: usize = 1024;

const MIN_BOX: usize = 12 + 16 + 1;
const MAX_BOX: usize = 12 + 16 + MAX_TEXT;

#[derive(Clone)]
enum PostPayload {
    Text(String),
    Box(String),
}

struct Topic {
    subscribers: BTreeSet<String>,
    keys: BTreeMap<String, String>,
    posts: BTreeMap<(String, i64), PostPayload>,
}

pub struct TopicGroup {
    topics: BTreeMap<String, Topic>,
}

pub fn relay_targets(
    mode: &str,
    topic: &str,
    subscribers: &BTreeMap<String, Vec<String>>,
    peers: &[String],
) -> Vec<String> {
    let mut ordered = peers.to_vec();
    ordered.sort();
    if mode == "flood" {
        return ordered;
    }
    if mode == "scoped" {
        let want: BTreeSet<String> = subscribers
            .get(topic)
            .map(|list| list.iter().cloned().collect())
            .unwrap_or_default();
        return ordered
            .into_iter()
            .filter(|peer| want.contains(peer))
            .collect();
    }
    Vec::new()
}

impl TopicGroup {
    pub fn new() -> Self {
        Self {
            topics: BTreeMap::new(),
        }
    }

    pub fn state_value(&self) -> JsonValue {
        JsonValue::object([("topics".into(), JsonValue::Array(self.topic_list()))])
    }

    pub fn subscriber_map(&self) -> BTreeMap<String, Vec<String>> {
        self.topics
            .iter()
            .map(|(name, topic)| (name.clone(), topic.subscribers.iter().cloned().collect()))
            .collect()
    }

    fn topic_list(&self) -> Vec<JsonValue> {
        self.topics
            .iter()
            .map(|(name, topic)| {
                let mut posts: Vec<(String, i64, PostPayload)> = topic
                    .posts
                    .iter()
                    .map(|((peer, seq), payload)| (peer.clone(), *seq, payload.clone()))
                    .collect();
                posts.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
                let mut keys = Vec::new();
                if !topic.keys.is_empty() {
                    keys = topic
                        .keys
                        .iter()
                        .map(|(peer, pk)| {
                            JsonValue::object([
                                ("peer".into(), JsonValue::String(peer.clone())),
                                ("pk".into(), JsonValue::String(pk.clone())),
                            ])
                        })
                        .collect();
                }
                let mut obj = vec![
                    ("name".into(), JsonValue::String(name.clone())),
                    (
                        "subscribers".into(),
                        JsonValue::Array(
                            topic
                                .subscribers
                                .iter()
                                .cloned()
                                .map(JsonValue::String)
                                .collect(),
                        ),
                    ),
                    (
                        "posts".into(),
                        JsonValue::Array(
                            posts
                                .into_iter()
                                .map(|(peer, seq, payload)| match payload {
                                    PostPayload::Text(text) => JsonValue::object([
                                        ("peer".into(), JsonValue::String(peer)),
                                        ("seq".into(), JsonValue::Number(seq)),
                                        ("text".into(), JsonValue::String(text)),
                                    ]),
                                    PostPayload::Box(value) => JsonValue::object([
                                        ("peer".into(), JsonValue::String(peer)),
                                        ("seq".into(), JsonValue::Number(seq)),
                                        ("box".into(), JsonValue::String(value)),
                                    ]),
                                })
                                .collect(),
                        ),
                    ),
                ];
                if !keys.is_empty() {
                    obj.push(("keys".into(), JsonValue::Array(keys)));
                }
                JsonValue::object(obj)
            })
            .collect()
    }

    fn parse(&self, message: &JsonValue) -> Option<Op> {
        let obj = message.as_object()?;
        if obj.get("app")?.as_str()? != "topic" {
            return None;
        }
        let op = obj.get("op")?.as_str()?;
        let topic = obj.get("topic")?.as_str()?;
        let peer = obj.get("peer")?.as_str()?;
        if !valid_name(topic) || !valid_name(peer) {
            return None;
        }
        match op {
            "subscribe" => {
                match self.topics.get(topic) {
                    None if self.topics.len() >= MAX_TOPICS => return None,
                    Some(existing)
                        if !existing.subscribers.contains(peer)
                            && existing.subscribers.len() >= MAX_SUBSCRIBERS =>
                    {
                        return None;
                    }
                    _ => {}
                }
                let pk = obj.get("pk").and_then(JsonValue::as_str);
                if let Some(pk) = pk {
                    if !valid_pk(pk) {
                        return None;
                    }
                }
                Some(Op::Subscribe {
                    topic: topic.to_owned(),
                    peer: peer.to_owned(),
                    pk: pk.map(str::to_owned),
                })
            }
            "unsubscribe" => {
                let existing = self.topics.get(topic)?;
                if !existing.subscribers.contains(peer) {
                    return None;
                }
                Some(Op::Unsubscribe {
                    topic: topic.to_owned(),
                    peer: peer.to_owned(),
                })
            }
            "publish" => {
                let payload = post_payload(obj)?;
                let seq = obj.get("seq")?.as_i64()?;
                if !(0..=MAX_SAFE_INT).contains(&seq) {
                    return None;
                }
                let existing = self.topics.get(topic)?;
                if !existing.subscribers.contains(peer) {
                    return None;
                }
                if existing.posts.contains_key(&(peer.to_owned(), seq))
                    || existing.posts.len() >= MAX_POSTS
                {
                    return None;
                }
                Some(Op::Publish {
                    topic: topic.to_owned(),
                    peer: peer.to_owned(),
                    payload,
                    seq,
                })
            }
            _ => None,
        }
    }
}

impl Default for TopicGroup {
    fn default() -> Self {
        Self::new()
    }
}

enum Op {
    Subscribe {
        topic: String,
        peer: String,
        pk: Option<String>,
    },
    Unsubscribe {
        topic: String,
        peer: String,
    },
    Publish {
        topic: String,
        peer: String,
        payload: PostPayload,
        seq: i64,
    },
}

fn valid_name(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn valid_pk(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn valid_box(value: &str) -> bool {
    if value.is_empty()
        || !value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return false;
    }
    if value.len() % 2 != 0 {
        return false;
    }
    let raw = value.len() / 2;
    (MIN_BOX..=MAX_BOX).contains(&raw)
}

fn post_payload(obj: &BTreeMap<String, JsonValue>) -> Option<PostPayload> {
    let has_text = obj.contains_key("text");
    let has_box = obj.contains_key("box");
    if has_text == has_box {
        return None;
    }
    if has_text {
        let text = obj.get("text")?.as_str()?;
        let scalars = text.chars().count();
        if !(1..=MAX_TEXT).contains(&scalars) {
            return None;
        }
        return Some(PostPayload::Text(text.to_owned()));
    }
    let value = obj.get("box")?.as_str()?;
    if !valid_box(value) {
        return None;
    }
    Some(PostPayload::Box(value.to_owned()))
}

impl Protocol for TopicGroup {
    fn accept(&self, message: &JsonValue) -> bool {
        self.parse(message).is_some()
    }

    fn receive(&mut self, message: &JsonValue) {
        if let Some(op) = self.parse(message) {
            match op {
                Op::Subscribe { topic, peer, pk } => {
                    let entry = self.topics.entry(topic).or_insert_with(|| Topic {
                        subscribers: BTreeSet::new(),
                        keys: BTreeMap::new(),
                        posts: BTreeMap::new(),
                    });
                    entry.subscribers.insert(peer.clone());
                    if let Some(pk) = pk {
                        entry.keys.insert(peer, pk);
                    }
                }
                Op::Unsubscribe { topic, peer } => {
                    if let Some(existing) = self.topics.get_mut(&topic) {
                        existing.subscribers.remove(&peer);
                        existing.keys.remove(&peer);
                        if existing.subscribers.is_empty() && existing.posts.is_empty() {
                            self.topics.remove(&topic);
                        }
                    }
                }
                Op::Publish {
                    topic,
                    peer,
                    payload,
                    seq,
                } => {
                    if let Some(existing) = self.topics.get_mut(&topic) {
                        existing.posts.insert((peer, seq), payload);
                    }
                }
            }
        }
    }
}
