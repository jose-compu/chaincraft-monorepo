//! HotStuff object — SPEC/features/consensus-hotstuff.md.

use std::any::Any;
use std::collections::HashMap;

use crate::canonical::JsonValue;
use crate::memento::StateMemento;
use crate::object::{merkle_digest, ApplicationObject};

pub const DEFAULT_REPLICAS: &[&str] = &["r0", "r1", "r2", "r3"];

fn is_hex64(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[derive(Clone, Debug)]
pub struct HotDecided {
    pub digest: String,
    pub view: i64,
}

#[derive(Clone, Debug)]
pub struct HotStuffState {
    pub commit: usize,
    pub commit_qc: Vec<String>,
    pub decide: usize,
    pub decided: Vec<HotDecided>,
    pub locked_digest: String,
    pub precommit: usize,
    pub precommit_qc: Vec<String>,
    pub prepare: usize,
    pub prepare_qc: Vec<String>,
    pub view: i64,
}

#[derive(Debug)]
pub struct HotStuff {
    replicas: Vec<String>,
    n: usize,
    quorum: usize,
    view: i64,
    locked_digest: String,
    proposal_digest: String,
    prepares: HashMap<String, String>,
    precommits: HashMap<String, String>,
    commits: HashMap<String, String>,
    decides: HashMap<String, String>,
    prepare_qc: Vec<String>,
    precommit_qc: Vec<String>,
    commit_qc: Vec<String>,
    decided: Vec<HotDecided>,
}

impl HotStuff {
    pub fn new(replicas: &[&str]) -> Result<Self, String> {
        if replicas.is_empty() {
            return Err("replicas must be unique non-empty ids".into());
        }
        let mut names: Vec<String> = replicas.iter().map(|s| (*s).to_owned()).collect();
        names.sort();
        if names.iter().any(|n| n.is_empty()) || names.windows(2).any(|w| w[0] == w[1]) {
            return Err("replicas must be unique non-empty ids".into());
        }
        let n = names.len();
        Ok(Self {
            replicas: names,
            n,
            quorum: (2 * n) / 3 + 1,
            view: 0,
            locked_digest: String::new(),
            proposal_digest: String::new(),
            prepares: HashMap::new(),
            precommits: HashMap::new(),
            commits: HashMap::new(),
            decides: HashMap::new(),
            prepare_qc: Vec::new(),
            precommit_qc: Vec::new(),
            commit_qc: Vec::new(),
            decided: Vec::new(),
        })
    }

    pub fn default_set() -> Self {
        Self::new(DEFAULT_REPLICAS).expect("defaults")
    }

    pub fn quorum_size(&self) -> usize {
        self.quorum
    }

    pub fn leader_for(&self, view: i64) -> &str {
        &self.replicas[(view as usize) % self.n]
    }

    fn count(&self, votes: &HashMap<String, String>) -> usize {
        if self.proposal_digest.is_empty() {
            0
        } else {
            votes
                .values()
                .filter(|d| *d == &self.proposal_digest)
                .count()
        }
    }

    pub fn state_snapshot(&self) -> HotStuffState {
        HotStuffState {
            commit: self.count(&self.commits),
            commit_qc: self.commit_qc.clone(),
            decide: self.count(&self.decides),
            decided: self.decided.clone(),
            locked_digest: self.locked_digest.clone(),
            precommit: self.count(&self.precommits),
            precommit_qc: self.precommit_qc.clone(),
            prepare: self.count(&self.prepares),
            prepare_qc: self.prepare_qc.clone(),
            view: self.view,
        }
    }

    fn parse<'a>(&self, message: &'a JsonValue) -> Option<Parsed<'a>> {
        let obj = message.as_object()?;
        if obj.get("consensus").and_then(JsonValue::as_str) != Some("hotstuff") {
            return None;
        }
        let phase = obj.get("phase").and_then(JsonValue::as_str)?;
        let view = obj.get("view").and_then(JsonValue::as_i64)?;
        if view < 0 {
            return None;
        }
        if phase == "tick" {
            return Some(Parsed::Tick { view });
        }
        if !matches!(phase, "prepare" | "pre-commit" | "commit" | "decide") {
            return None;
        }
        let digest = obj.get("digest").and_then(JsonValue::as_str)?;
        let replica = obj.get("replica").and_then(JsonValue::as_str)?;
        if !is_hex64(digest) {
            return None;
        }
        if !self.replicas.iter().any(|r| r == replica) {
            return None;
        }
        if obj.contains_key("value") {
            if phase != "prepare" {
                return None;
            }
            let value = obj.get("value").and_then(JsonValue::as_str)?;
            let want = merkle_digest(&JsonValue::String(value.to_owned())).expect("canonical");
            if digest != want || replica != self.leader_for(view) {
                return None;
            }
        } else if phase == "prepare" && replica == self.leader_for(view) {
            return None;
        }
        Some(Parsed::Vote {
            view,
            phase,
            digest,
            replica,
        })
    }
}

enum Parsed<'a> {
    Tick {
        view: i64,
    },
    Vote {
        view: i64,
        phase: &'a str,
        digest: &'a str,
        replica: &'a str,
    },
}

impl ApplicationObject for HotStuff {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn is_valid(&self, message: &JsonValue) -> bool {
        self.parse(message).is_some()
    }

    fn add_message(
        &mut self,
        message: &JsonValue,
        _frontier_state: Option<&StateMemento>,
    ) -> Option<StateMemento> {
        match self.parse(message)? {
            Parsed::Tick { view } => {
                if view == self.view {
                    self.view += 1;
                    self.proposal_digest.clear();
                    self.prepares.clear();
                    self.precommits.clear();
                    self.commits.clear();
                    self.decides.clear();
                    self.prepare_qc.clear();
                    self.precommit_qc.clear();
                    self.commit_qc.clear();
                }
            }
            Parsed::Vote {
                view,
                phase,
                digest,
                replica,
            } => {
                if view != self.view {
                    return Some(self.emit_state_memento());
                }
                match phase {
                    "prepare" => {
                        if self.proposal_digest.is_empty() {
                            if replica != self.leader_for(view) {
                                return Some(self.emit_state_memento());
                            }
                            if !self.locked_digest.is_empty() && digest != self.locked_digest {
                                return Some(self.emit_state_memento());
                            }
                            self.proposal_digest = digest.to_owned();
                            self.prepares
                                .entry(replica.to_owned())
                                .or_insert_with(|| digest.to_owned());
                        } else {
                            if digest != self.proposal_digest {
                                return Some(self.emit_state_memento());
                            }
                            self.prepares
                                .entry(replica.to_owned())
                                .or_insert_with(|| digest.to_owned());
                        }
                        if self.count(&self.prepares) >= self.quorum {
                            let mut keys: Vec<String> = self.prepares.keys().cloned().collect();
                            keys.sort();
                            self.prepare_qc = keys;
                        }
                    }
                    "pre-commit" => {
                        if self.prepare_qc.is_empty() || digest != self.proposal_digest {
                            return Some(self.emit_state_memento());
                        }
                        self.precommits
                            .entry(replica.to_owned())
                            .or_insert_with(|| digest.to_owned());
                        if self.count(&self.precommits) >= self.quorum {
                            let mut keys: Vec<String> = self.precommits.keys().cloned().collect();
                            keys.sort();
                            self.precommit_qc = keys;
                            self.locked_digest = self.proposal_digest.clone();
                        }
                    }
                    "commit" => {
                        if self.precommit_qc.is_empty() || digest != self.proposal_digest {
                            return Some(self.emit_state_memento());
                        }
                        self.commits
                            .entry(replica.to_owned())
                            .or_insert_with(|| digest.to_owned());
                        if self.count(&self.commits) >= self.quorum {
                            let mut keys: Vec<String> = self.commits.keys().cloned().collect();
                            keys.sort();
                            self.commit_qc = keys;
                        }
                    }
                    "decide" => {
                        if self.commit_qc.is_empty() || digest != self.proposal_digest {
                            return Some(self.emit_state_memento());
                        }
                        self.decides
                            .entry(replica.to_owned())
                            .or_insert_with(|| digest.to_owned());
                        if self.count(&self.decides) >= self.quorum {
                            self.decided.push(HotDecided {
                                digest: digest.to_owned(),
                                view: self.view,
                            });
                            self.view += 1;
                            self.proposal_digest.clear();
                            self.prepares.clear();
                            self.precommits.clear();
                            self.commits.clear();
                            self.decides.clear();
                            self.prepare_qc.clear();
                            self.precommit_qc.clear();
                            self.commit_qc.clear();
                            self.locked_digest.clear();
                        }
                    }
                    _ => {}
                }
            }
        }
        Some(self.emit_state_memento())
    }

    fn emit_state_memento(&self) -> StateMemento {
        let decided = JsonValue::Array(
            self.decided
                .iter()
                .map(|item| JsonValue::String(item.digest.clone()))
                .collect(),
        );
        let payload = JsonValue::object([
            ("decided".into(), decided),
            ("v".into(), JsonValue::Number(1)),
            ("view".into(), JsonValue::Number(self.view)),
        ]);
        let digest = merkle_digest(&payload).expect("canonical");
        StateMemento::normalize(&digest, &[])
    }

    fn get_state_digests(&self) -> Vec<String> {
        let head = self.emit_state_memento().canonical_digest;
        if head.is_empty() {
            Vec::new()
        } else {
            vec![head]
        }
    }

    fn is_merkelized(&self) -> bool {
        true
    }
}
