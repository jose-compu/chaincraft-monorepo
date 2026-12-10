//! Chat groups — SPEC/features/protocol-chat.md.

use std::collections::{BTreeMap, BTreeSet};

use crate::canonical::{JsonValue, MAX_SAFE_INT};
use crate::object::Protocol;

pub const WIRE_TYPE: &str = "app.chat";
pub const MAX_GROUPS: usize = 32;
pub const MAX_MEMBERS: usize = 32;
pub const MAX_POSTS: usize = 64;
pub const MAX_TEXT: usize = 1024;

const MIN_BOX: usize = 12 + 16 + 1;
const MAX_BOX: usize = 12 + 16 + MAX_TEXT;

#[derive(Clone)]
enum PostPayload {
    Text(String),
    Box(String),
}

struct Group {
    members: BTreeSet<String>,
    keys: BTreeMap<String, String>,
    posts: BTreeMap<(String, i64), PostPayload>,
}

pub struct ChatGroup {
    groups: BTreeMap<String, Group>,
}

impl ChatGroup {
    pub fn new() -> Self {
        Self {
            groups: BTreeMap::new(),
        }
    }

    pub fn state_value(&self) -> JsonValue {
        JsonValue::object([("groups".into(), JsonValue::Array(self.group_list()))])
    }

    fn group_list(&self) -> Vec<JsonValue> {
        self.groups
            .iter()
            .map(|(name, group)| {
                let mut posts: Vec<(String, i64, PostPayload)> = group
                    .posts
                    .iter()
                    .map(|((author, seq), payload)| (author.clone(), *seq, payload.clone()))
                    .collect();
                posts.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
                let mut keys = Vec::new();
                if !group.keys.is_empty() {
                    keys = group
                        .keys
                        .iter()
                        .map(|(author, pk)| {
                            JsonValue::object([
                                ("author".into(), JsonValue::String(author.clone())),
                                ("pk".into(), JsonValue::String(pk.clone())),
                            ])
                        })
                        .collect();
                }
                let mut obj = vec![
                    ("name".into(), JsonValue::String(name.clone())),
                    (
                        "members".into(),
                        JsonValue::Array(
                            group
                                .members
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
                                .map(|(author, seq, payload)| match payload {
                                    PostPayload::Text(text) => JsonValue::object([
                                        ("author".into(), JsonValue::String(author)),
                                        ("seq".into(), JsonValue::Number(seq)),
                                        ("text".into(), JsonValue::String(text)),
                                    ]),
                                    PostPayload::Box(value) => JsonValue::object([
                                        ("author".into(), JsonValue::String(author)),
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
        if obj.get("app")?.as_str()? != "chat" {
            return None;
        }
        let op = obj.get("op")?.as_str()?;
        let group = obj.get("group")?.as_str()?;
        let author = obj.get("author")?.as_str()?;
        if !valid_name(group) || !valid_name(author) {
            return None;
        }
        match op {
            "join" => {
                match self.groups.get(group) {
                    None if self.groups.len() >= MAX_GROUPS => return None,
                    Some(existing)
                        if !existing.members.contains(author)
                            && existing.members.len() >= MAX_MEMBERS =>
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
                Some(Op::Join {
                    group: group.to_owned(),
                    author: author.to_owned(),
                    pk: pk.map(str::to_owned),
                })
            }
            "leave" => {
                let existing = self.groups.get(group)?;
                if !existing.members.contains(author) {
                    return None;
                }
                Some(Op::Leave {
                    group: group.to_owned(),
                    author: author.to_owned(),
                })
            }
            "post" => {
                let payload = post_payload(obj)?;
                let seq = obj.get("seq")?.as_i64()?;
                if !(0..=MAX_SAFE_INT).contains(&seq) {
                    return None;
                }
                let existing = self.groups.get(group)?;
                if !existing.members.contains(author) {
                    return None;
                }
                if existing.posts.contains_key(&(author.to_owned(), seq))
                    || existing.posts.len() >= MAX_POSTS
                {
                    return None;
                }
                Some(Op::Post {
                    group: group.to_owned(),
                    author: author.to_owned(),
                    payload,
                    seq,
                })
            }
            _ => None,
        }
    }
}

impl Default for ChatGroup {
    fn default() -> Self {
        Self::new()
    }
}

enum Op {
    Join {
        group: String,
        author: String,
        pk: Option<String>,
    },
    Leave {
        group: String,
        author: String,
    },
    Post {
        group: String,
        author: String,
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

impl Protocol for ChatGroup {
    fn accept(&self, message: &JsonValue) -> bool {
        self.parse(message).is_some()
    }

    fn receive(&mut self, message: &JsonValue) {
        if let Some(op) = self.parse(message) {
            match op {
                Op::Join { group, author, pk } => {
                    let entry = self.groups.entry(group).or_insert_with(|| Group {
                        members: BTreeSet::new(),
                        keys: BTreeMap::new(),
                        posts: BTreeMap::new(),
                    });
                    entry.members.insert(author.clone());
                    if let Some(pk) = pk {
                        entry.keys.insert(author, pk);
                    }
                }
                Op::Leave { group, author } => {
                    if let Some(existing) = self.groups.get_mut(&group) {
                        existing.members.remove(&author);
                        existing.keys.remove(&author);
                        if existing.members.is_empty() && existing.posts.is_empty() {
                            self.groups.remove(&group);
                        }
                    }
                }
                Op::Post {
                    group,
                    author,
                    payload,
                    seq,
                } => {
                    if let Some(existing) = self.groups.get_mut(&group) {
                        existing.posts.insert((author, seq), payload);
                    }
                }
            }
        }
    }
}
