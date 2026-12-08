//! Topic pub/sub — SPEC/features/protocol-pubsub.md.

use std::collections::{BTreeMap, BTreeSet};

use crate::canonical::{JsonValue, MAX_SAFE_INT};
use crate::object::Protocol;

pub const WIRE_TYPE: &str = "app.topic";
pub const MAX_TOPICS: usize = 32;
pub const MAX_SUBSCRIBERS: usize = 32;
pub const MAX_POSTS: usize = 64;
pub const MAX_TEXT: usize = 1024;

struct Topic {
    subscribers: BTreeSet<String>,
    posts: BTreeMap<(String, i64), String>,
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
                let mut posts: Vec<(&String, i64, &String)> = topic
                    .posts
                    .iter()
                    .map(|((peer, seq), text)| (peer, *seq, text))
                    .collect();
                posts.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(b.0)));
                JsonValue::object([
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
                                .map(|(peer, seq, text)| {
                                    JsonValue::object([
                                        ("peer".into(), JsonValue::String(peer.clone())),
                                        ("seq".into(), JsonValue::Number(seq)),
                                        ("text".into(), JsonValue::String(text.clone())),
                                    ])
                                })
                                .collect(),
                        ),
                    ),
                ])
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
                Some(Op::Subscribe {
                    topic: topic.to_owned(),
                    peer: peer.to_owned(),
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
                let text = obj.get("text")?.as_str()?;
                let seq = obj.get("seq")?.as_i64()?;
                let scalars = text.chars().count();
                if !(1..=MAX_TEXT).contains(&scalars) || !(0..=MAX_SAFE_INT).contains(&seq) {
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
                    text: text.to_owned(),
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
    },
    Unsubscribe {
        topic: String,
        peer: String,
    },
    Publish {
        topic: String,
        peer: String,
        text: String,
        seq: i64,
    },
}

fn valid_name(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

impl Protocol for TopicGroup {
    fn accept(&self, message: &JsonValue) -> bool {
        self.parse(message).is_some()
    }

    fn receive(&mut self, message: &JsonValue) {
        if let Some(op) = self.parse(message) {
            match op {
                Op::Subscribe { topic, peer } => {
                    self.topics
                        .entry(topic)
                        .or_insert_with(|| Topic {
                            subscribers: BTreeSet::new(),
                            posts: BTreeMap::new(),
                        })
                        .subscribers
                        .insert(peer);
                }
                Op::Unsubscribe { topic, peer } => {
                    if let Some(existing) = self.topics.get_mut(&topic) {
                        existing.subscribers.remove(&peer);
                        if existing.subscribers.is_empty() && existing.posts.is_empty() {
                            self.topics.remove(&topic);
                        }
                    }
                }
                Op::Publish {
                    topic,
                    peer,
                    text,
                    seq,
                } => {
                    if let Some(existing) = self.topics.get_mut(&topic) {
                        existing.posts.insert((peer, seq), text);
                    }
                }
            }
        }
    }
}
