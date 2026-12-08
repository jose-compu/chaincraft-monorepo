//! Chat groups — SPEC/features/protocol-chat.md.

use std::collections::{BTreeMap, BTreeSet};

use crate::canonical::{JsonValue, MAX_SAFE_INT};
use crate::object::Protocol;

pub const WIRE_TYPE: &str = "app.chat";
pub const MAX_GROUPS: usize = 32;
pub const MAX_MEMBERS: usize = 32;
pub const MAX_POSTS: usize = 64;
pub const MAX_TEXT: usize = 1024;

struct Group {
    members: BTreeSet<String>,
    posts: BTreeMap<(String, i64), String>,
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
                let mut posts: Vec<(&String, i64, &String)> = group
                    .posts
                    .iter()
                    .map(|((author, seq), text)| (author, *seq, text))
                    .collect();
                posts.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(b.0)));
                JsonValue::object([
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
                                .map(|(author, seq, text)| {
                                    JsonValue::object([
                                        ("author".into(), JsonValue::String(author.clone())),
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
                Some(Op::Join {
                    group: group.to_owned(),
                    author: author.to_owned(),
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
                let text = obj.get("text")?.as_str()?;
                let seq = obj.get("seq")?.as_i64()?;
                let scalars = text.chars().count();
                if !(1..=MAX_TEXT).contains(&scalars) || !(0..=MAX_SAFE_INT).contains(&seq) {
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
                    text: text.to_owned(),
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
    },
    Leave {
        group: String,
        author: String,
    },
    Post {
        group: String,
        author: String,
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

impl Protocol for ChatGroup {
    fn accept(&self, message: &JsonValue) -> bool {
        self.parse(message).is_some()
    }

    fn receive(&mut self, message: &JsonValue) {
        if let Some(op) = self.parse(message) {
            match op {
                Op::Join { group, author } => {
                    self.groups
                        .entry(group)
                        .or_insert_with(|| Group {
                            members: BTreeSet::new(),
                            posts: BTreeMap::new(),
                        })
                        .members
                        .insert(author);
                }
                Op::Leave { group, author } => {
                    if let Some(existing) = self.groups.get_mut(&group) {
                        existing.members.remove(&author);
                        if existing.members.is_empty() && existing.posts.is_empty() {
                            self.groups.remove(&group);
                        }
                    }
                }
                Op::Post {
                    group,
                    author,
                    text,
                    seq,
                } => {
                    if let Some(existing) = self.groups.get_mut(&group) {
                        existing.posts.insert((author, seq), text);
                    }
                }
            }
        }
    }
}
