//! Tendermint object — SPEC/features/consensus-tendermint.md.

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
pub struct Decided {
    pub digest: String,
    pub height: i64,
    pub round: i64,
}

#[derive(Debug)]
pub struct Tendermint {
    replicas: Vec<String>,
    n: usize,
    quorum: usize,
    height: i64,
    round: i64,
    locked_round: i64,
    locked_digest: String,
    proposal: Option<(String, String)>,
    prevotes: HashMap<String, String>,
    precommits: HashMap<String, String>,
    decided: Vec<Decided>,
}

impl Tendermint {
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
            height: 1,
            round: 0,
            locked_round: -1,
            locked_digest: String::new(),
            proposal: None,
            prevotes: HashMap::new(),
            precommits: HashMap::new(),
            decided: Vec::new(),
        })
    }

    pub fn default_set() -> Self {
        Self::new(DEFAULT_REPLICAS).expect("defaults")
    }

    pub fn quorum_size(&self) -> usize {
        self.quorum
    }

    pub fn proposer_for(&self, height: i64, round: i64) -> &str {
        let n = self.n as u64;
        let h = ((height - 1) as u64) % n;
        let r = (round as u64) % n;
        &self.replicas[((h + r) % n) as usize]
    }

    pub fn state_snapshot(&self) -> TendermintState {
        let stored = self
            .proposal
            .as_ref()
            .map(|(digest, _)| digest.as_str())
            .unwrap_or("");
        let count = |votes: &HashMap<String, String>| {
            if stored.is_empty() {
                0
            } else {
                votes.values().filter(|d| *d == stored).count()
            }
        };
        TendermintState {
            decided: self
                .decided
                .iter()
                .map(|item| Decided {
                    digest: item.digest.clone(),
                    height: item.height,
                    round: item.round,
                })
                .collect(),
            height: self.height,
            locked_digest: self.locked_digest.clone(),
            locked_round: self.locked_round,
            precommits: count(&self.precommits),
            prevotes: count(&self.prevotes),
            round: self.round,
        }
    }

    fn parse<'a>(&self, message: &'a JsonValue) -> Option<Parsed<'a>> {
        let obj = message.as_object()?;
        if obj.get("consensus").and_then(JsonValue::as_str) != Some("tendermint") {
            return None;
        }
        let phase = obj.get("phase").and_then(JsonValue::as_str)?;
        let height = obj.get("height").and_then(JsonValue::as_i64)?;
        let round = obj.get("round").and_then(JsonValue::as_i64)?;
        if height < 1 || round < 0 {
            return None;
        }
        if phase == "tick" {
            return Some(Parsed::Tick { height, round });
        }
        if !matches!(phase, "propose" | "prevote" | "precommit") {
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
        if phase == "propose" {
            let value = obj.get("value").and_then(JsonValue::as_str)?;
            let want = merkle_digest(&JsonValue::String(value.to_owned())).expect("canonical");
            if digest != want || replica != self.proposer_for(height, round) {
                return None;
            }
            return Some(Parsed::Vote {
                height,
                round,
                phase,
                digest,
                replica,
                value: Some(value),
            });
        }
        Some(Parsed::Vote {
            height,
            round,
            phase,
            digest,
            replica,
            value: None,
        })
    }
}

#[derive(Clone, Debug)]
pub struct TendermintState {
    pub decided: Vec<Decided>,
    pub height: i64,
    pub locked_digest: String,
    pub locked_round: i64,
    pub precommits: usize,
    pub prevotes: usize,
    pub round: i64,
}

enum Parsed<'a> {
    Tick {
        height: i64,
        round: i64,
    },
    Vote {
        height: i64,
        round: i64,
        phase: &'a str,
        digest: &'a str,
        replica: &'a str,
        value: Option<&'a str>,
    },
}

impl ApplicationObject for Tendermint {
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
            Parsed::Tick { height, round } => {
                if height == self.height && round == self.round {
                    self.round += 1;
                    self.proposal = None;
                    self.prevotes.clear();
                    self.precommits.clear();
                }
            }
            Parsed::Vote {
                height,
                round,
                phase,
                digest,
                replica,
                value,
            } => {
                if height != self.height || round != self.round {
                    return Some(self.emit_state_memento());
                }
                match phase {
                    "propose" => {
                        if self.proposal.is_some() {
                            return Some(self.emit_state_memento());
                        }
                        if !self.locked_digest.is_empty() && digest != self.locked_digest {
                            return Some(self.emit_state_memento());
                        }
                        self.proposal = Some((digest.to_owned(), value.unwrap_or("").to_owned()));
                    }
                    "prevote" => {
                        if self.proposal.is_none() || digest != self.proposal.as_ref().unwrap().0 {
                            return Some(self.emit_state_memento());
                        }
                        self.prevotes
                            .entry(replica.to_owned())
                            .or_insert_with(|| digest.to_owned());
                        let digest = self.proposal.as_ref().unwrap().0.clone();
                        if self.prevotes.values().filter(|d| *d == &digest).count() >= self.quorum {
                            self.locked_digest = digest;
                            self.locked_round = self.round;
                        }
                    }
                    "precommit" => {
                        if self.proposal.is_none()
                            || self.locked_digest != self.proposal.as_ref().unwrap().0
                            || self.locked_round != self.round
                        {
                            return Some(self.emit_state_memento());
                        }
                        if digest != self.proposal.as_ref().unwrap().0 {
                            return Some(self.emit_state_memento());
                        }
                        self.precommits
                            .entry(replica.to_owned())
                            .or_insert_with(|| digest.to_owned());
                        let digest = self.proposal.as_ref().unwrap().0.clone();
                        if self.precommits.values().filter(|d| *d == &digest).count() >= self.quorum
                        {
                            self.decided.push(Decided {
                                digest: digest.clone(),
                                height: self.height,
                                round: self.round,
                            });
                            self.height += 1;
                            self.round = 0;
                            self.proposal = None;
                            self.prevotes.clear();
                            self.precommits.clear();
                            self.locked_round = -1;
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
            ("height".into(), JsonValue::Number(self.height)),
            ("v".into(), JsonValue::Number(1)),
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
