//! Extra consensus engine coverage: twin convergence, mementos, and rejections.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use chaincraft::canonical::{parse_json, JsonValue};
use chaincraft::consensus_avalanche::Avalanche;
use chaincraft::consensus_beacon::RandomnessBeacon;
use chaincraft::consensus_hotstuff::{HotDecided, HotStuff, HotStuffState};
use chaincraft::consensus_ouroboros::Ouroboros;
use chaincraft::consensus_pbft::Pbft;
use chaincraft::consensus_poa::ProofOfAuthority;
use chaincraft::consensus_poet::ProofOfElapsedTime;
use chaincraft::consensus_pos::ProofOfStake;
use chaincraft::consensus_pow::ProofOfWork;
use chaincraft::consensus_pox::ProofOfTransfer;
use chaincraft::consensus_tendermint::{Decided, Tendermint, TendermintState};
use chaincraft::object::{merkle_digest, ApplicationObject};
use serde_json::Value;

const ENGINE_VECTORS: &[(&str, &str)] = &[
    ("pow", "consensus-pow.json"),
    ("poa", "consensus-poa.json"),
    ("pos", "consensus-pos.json"),
    ("pbft", "consensus-pbft.json"),
    ("poet", "consensus-poet.json"),
    ("avalanche", "consensus-avalanche.json"),
    ("beacon", "consensus-beacon.json"),
    ("pox", "consensus-pox.json"),
    ("ouroboros", "consensus-ouroboros.json"),
    ("tendermint", "consensus-tendermint.json"),
    ("hotstuff", "consensus-hotstuff.json"),
];

fn vectors_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../conformance/vectors")
}

fn try_load(name: &str) -> Option<Value> {
    let path = vectors_dir().join(name);
    if !path.exists() {
        return None;
    }
    let text = fs::read_to_string(&path).ok()?;
    serde_json::from_str(&text).ok()
}

fn load(name: &str) -> Value {
    try_load(name).unwrap_or_else(|| panic!("missing vector {name}"))
}

enum ConsensusEngine {
    Pow(ProofOfWork),
    Poa(ProofOfAuthority),
    Pos(ProofOfStake),
    Pbft(Pbft),
    Poet(ProofOfElapsedTime),
    Avalanche(Avalanche),
    Beacon(RandomnessBeacon),
    Pox(ProofOfTransfer),
    Ouroboros(Ouroboros),
    Tendermint(Tendermint),
    HotStuff(HotStuff),
}

impl ConsensusEngine {
    fn is_valid(&self, message: &JsonValue) -> bool {
        match self {
            Self::Pow(o) => o.is_valid(message),
            Self::Poa(o) => o.is_valid(message),
            Self::Pos(o) => o.is_valid(message),
            Self::Pbft(o) => o.is_valid(message),
            Self::Poet(o) => o.is_valid(message),
            Self::Avalanche(o) => o.is_valid(message),
            Self::Beacon(o) => o.is_valid(message),
            Self::Pox(o) => o.is_valid(message),
            Self::Ouroboros(o) => o.is_valid(message),
            Self::Tendermint(o) => o.is_valid(message),
            Self::HotStuff(o) => o.is_valid(message),
        }
    }

    fn add_message(&mut self, message: &JsonValue) {
        match self {
            Self::Pow(o) => {
                o.add_message(message, None);
            }
            Self::Poa(o) => {
                o.add_message(message, None);
            }
            Self::Pos(o) => {
                o.add_message(message, None);
            }
            Self::Pbft(o) => {
                o.add_message(message, None);
            }
            Self::Poet(o) => {
                o.add_message(message, None);
            }
            Self::Avalanche(o) => {
                o.add_message(message, None);
            }
            Self::Beacon(o) => {
                o.add_message(message, None);
            }
            Self::Pox(o) => {
                o.add_message(message, None);
            }
            Self::Ouroboros(o) => {
                o.add_message(message, None);
            }
            Self::Tendermint(o) => {
                o.add_message(message, None);
            }
            Self::HotStuff(o) => {
                o.add_message(message, None);
            }
        }
    }

    fn memento_digest(&self) -> String {
        match self {
            Self::Pow(o) => o.emit_state_memento().canonical_digest,
            Self::Poa(o) => o.emit_state_memento().canonical_digest,
            Self::Pos(o) => o.emit_state_memento().canonical_digest,
            Self::Pbft(o) => o.emit_state_memento().canonical_digest,
            Self::Poet(o) => o.emit_state_memento().canonical_digest,
            Self::Avalanche(o) => o.emit_state_memento().canonical_digest,
            Self::Beacon(o) => o.emit_state_memento().canonical_digest,
            Self::Pox(o) => o.emit_state_memento().canonical_digest,
            Self::Ouroboros(o) => o.emit_state_memento().canonical_digest,
            Self::Tendermint(o) => o.emit_state_memento().canonical_digest,
            Self::HotStuff(o) => o.emit_state_memento().canonical_digest,
        }
    }

    fn is_merkelized(&self) -> bool {
        match self {
            Self::Pow(o) => o.is_merkelized(),
            Self::Poa(o) => o.is_merkelized(),
            Self::Pos(o) => o.is_merkelized(),
            Self::Pbft(o) => o.is_merkelized(),
            Self::Poet(o) => o.is_merkelized(),
            Self::Avalanche(o) => o.is_merkelized(),
            Self::Beacon(o) => o.is_merkelized(),
            Self::Pox(o) => o.is_merkelized(),
            Self::Ouroboros(o) => o.is_merkelized(),
            Self::Tendermint(o) => o.is_merkelized(),
            Self::HotStuff(o) => o.is_merkelized(),
        }
    }

    fn same_state(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Pow(a), Self::Pow(b)) => a.state() == b.state(),
            (Self::Poa(a), Self::Poa(b)) => a.state() == b.state(),
            (Self::Pos(a), Self::Pos(b)) => a.state() == b.state(),
            (Self::Pbft(a), Self::Pbft(b)) => a.state() == b.state(),
            (Self::Poet(a), Self::Poet(b)) => a.state() == b.state(),
            (Self::Avalanche(a), Self::Avalanche(b)) => a.state_value() == b.state_value(),
            (Self::Beacon(a), Self::Beacon(b)) => a.state() == b.state(),
            (Self::Pox(a), Self::Pox(b)) => a.state() == b.state(),
            (Self::Ouroboros(a), Self::Ouroboros(b)) => a.state() == b.state(),
            (Self::Tendermint(a), Self::Tendermint(b)) => {
                tendermint_state_eq(&a.state_snapshot(), &b.state_snapshot())
            }
            (Self::HotStuff(a), Self::HotStuff(b)) => {
                hotstuff_state_eq(&a.state_snapshot(), &b.state_snapshot())
            }
            _ => false,
        }
    }
}

fn tendermint_state_eq(a: &TendermintState, b: &TendermintState) -> bool {
    a.height == b.height
        && a.round == b.round
        && a.locked_round == b.locked_round
        && a.locked_digest == b.locked_digest
        && a.prevotes == b.prevotes
        && a.precommits == b.precommits
        && decided_eq(&a.decided, &b.decided)
}

fn decided_eq(a: &[Decided], b: &[Decided]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(x, y)| x.digest == y.digest && x.height == y.height && x.round == y.round)
}

fn hotstuff_state_eq(a: &HotStuffState, b: &HotStuffState) -> bool {
    a.view == b.view
        && a.locked_digest == b.locked_digest
        && a.prepare == b.prepare
        && a.precommit == b.precommit
        && a.commit == b.commit
        && a.decide == b.decide
        && a.prepare_qc == b.prepare_qc
        && a.precommit_qc == b.precommit_qc
        && a.commit_qc == b.commit_qc
        && hot_decided_eq(&a.decided, &b.decided)
}

fn hot_decided_eq(a: &[HotDecided], b: &[HotDecided]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(x, y)| x.digest == y.digest && x.view == y.view)
}

fn make_engine(engine: &str, doc_cache: &mut BTreeMap<String, Value>) -> ConsensusEngine {
    match engine {
        "pow" => {
            let doc = doc_cache
                .entry("consensus-pow.json".into())
                .or_insert_with(|| load("consensus-pow.json"));
            let difficulty = doc["difficulty"].as_u64().unwrap() as u32;
            ConsensusEngine::Pow(ProofOfWork::new(difficulty).unwrap())
        }
        "poa" => {
            let doc = doc_cache
                .entry("consensus-poa.json".into())
                .or_insert_with(|| load("consensus-poa.json"));
            let authorities: Vec<String> = doc["authorities"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect();
            ConsensusEngine::Poa(ProofOfAuthority::new(&authorities).unwrap())
        }
        "pos" => ConsensusEngine::Pos(ProofOfStake::default_set()),
        "pbft" => ConsensusEngine::Pbft(Pbft::default_set()),
        "poet" => {
            let doc = doc_cache
                .entry("consensus-poet.json".into())
                .or_insert_with(|| load("consensus-poet.json"));
            let seed = doc["seed"].as_str().unwrap();
            ConsensusEngine::Poet(ProofOfElapsedTime::new(seed).unwrap())
        }
        "avalanche" => ConsensusEngine::Avalanche(Avalanche::new("snowball").unwrap()),
        "beacon" => ConsensusEngine::Beacon(RandomnessBeacon::new()),
        "pox" => {
            let doc = doc_cache
                .entry("consensus-pox.json".into())
                .or_insert_with(|| load("consensus-pox.json"));
            let stackers: Vec<(String, i64)> = doc["stackers"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| {
                    (
                        s["locker"].as_str().unwrap().to_owned(),
                        s["amount"].as_i64().unwrap(),
                    )
                })
                .collect();
            ConsensusEngine::Pox(
                ProofOfTransfer::new(
                    doc["seed"].as_str().unwrap(),
                    doc["cycle_length"].as_i64().unwrap(),
                    &stackers,
                )
                .unwrap(),
            )
        }
        "ouroboros" => {
            let doc = doc_cache
                .entry("consensus-ouroboros.json".into())
                .or_insert_with(|| load("consensus-ouroboros.json"));
            let stakeholders: Vec<(String, i64, String)> = doc["stakeholders"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| {
                    (
                        s["id"].as_str().unwrap().to_owned(),
                        s["stake"].as_i64().unwrap(),
                        s["pk"].as_str().unwrap().to_owned(),
                    )
                })
                .collect();
            ConsensusEngine::Ouroboros(
                Ouroboros::new(
                    doc["nonce"].as_str().unwrap(),
                    doc["epoch_length"].as_i64().unwrap(),
                    &stakeholders,
                )
                .unwrap(),
            )
        }
        "tendermint" => ConsensusEngine::Tendermint(Tendermint::default_set()),
        "hotstuff" => ConsensusEngine::HotStuff(HotStuff::default_set()),
        other => panic!("unknown engine {other}"),
    }
}

fn make_avalanche_for_case(case: &Value) -> ConsensusEngine {
    let phase = case["steps"][0]["phase"].as_str().unwrap();
    ConsensusEngine::Avalanche(Avalanche::new(phase).unwrap())
}

fn replay_twin(steps: &[Value], factory: &mut dyn FnMut() -> ConsensusEngine) {
    let mut left = factory();
    let mut right = factory();
    assert_eq!(left.memento_digest(), right.memento_digest());
    for (index, step) in steps.iter().enumerate() {
        let parsed = parse_json(step["message_json"].as_str().unwrap());
        let accepted = match &parsed {
            Ok(message) => left.is_valid(message),
            Err(_) => false,
        };
        assert_eq!(
            accepted,
            step["accepted"].as_bool().unwrap(),
            "step {index}"
        );
        if let Ok(message) = &parsed {
            assert_eq!(right.is_valid(message), accepted);
        }
        if accepted {
            let message = parsed.unwrap();
            left.add_message(&message);
            right.add_message(&message);
        }
        assert!(left.same_state(&right), "step {index} state");
        assert_eq!(
            left.memento_digest(),
            right.memento_digest(),
            "step {index}"
        );
    }
}

#[test]
fn replay_twin_convergence_all_engines() {
    let mut doc_cache = BTreeMap::new();
    for (engine, vector) in ENGINE_VECTORS {
        let Some(doc) = try_load(vector) else {
            continue;
        };
        let replay = doc["replay"].as_array().unwrap();
        for case in replay {
            let name = case.get("name").and_then(Value::as_str).unwrap_or("case");
            let steps = case["steps"].as_array().unwrap();
            if *engine == "avalanche" {
                let mut factory = || make_avalanche_for_case(case);
                replay_twin(steps, &mut factory);
            } else {
                let engine_name = *engine;
                let mut factory = || make_engine(engine_name, &mut doc_cache);
                replay_twin(steps, &mut factory);
            }
            let _ = name;
        }
    }
}

#[test]
fn empty_memento_matches_pair_all_engines() {
    let mut doc_cache = BTreeMap::new();
    for (engine, _) in ENGINE_VECTORS {
        let a = make_engine(engine, &mut doc_cache);
        let b = make_engine(engine, &mut doc_cache);
        let da = a.memento_digest();
        let db = b.memento_digest();
        assert_eq!(da, db, "{engine}");
        if *engine != "pos" {
            assert!(!da.is_empty(), "{engine}");
        }
        assert!(a.is_merkelized(), "{engine}");
    }
}

#[test]
fn rejects_non_object_all_engines() {
    let mut doc_cache = BTreeMap::new();
    let bad_values = [
        JsonValue::Null,
        JsonValue::Array(Vec::new()),
        JsonValue::String(String::new()),
        JsonValue::Number(1),
        JsonValue::Bool(true),
    ];
    for (engine, _) in ENGINE_VECTORS {
        let obj = make_engine(engine, &mut doc_cache);
        for bad in &bad_values {
            assert!(!obj.is_valid(bad), "{engine}");
        }
    }
}

#[test]
fn rejects_wrong_consensus_tag_all_engines() {
    let mut doc_cache = BTreeMap::new();
    let bad = JsonValue::object([
        (
            "consensus".into(),
            JsonValue::String("not-a-real-engine".into()),
        ),
        ("phase".into(), JsonValue::String("x".into())),
    ]);
    for (engine, _) in ENGINE_VECTORS {
        let obj = make_engine(engine, &mut doc_cache);
        assert!(!obj.is_valid(&bad), "{engine}");
    }
}

#[test]
fn pbft_duplicate_prepare_does_not_double_count() {
    let mut obj = Pbft::default_set();
    let digest = merkle_digest(&JsonValue::String("hello".into())).unwrap();
    let base = JsonValue::object([
        ("consensus".into(), JsonValue::String("pbft".into())),
        ("digest".into(), JsonValue::String(digest.clone())),
        ("sequence".into(), JsonValue::Number(1)),
        ("view".into(), JsonValue::Number(0)),
    ]);
    let mut pre = base.clone();
    if let JsonValue::Object(ref mut map) = pre {
        map.insert("phase".into(), JsonValue::String("pre-prepare".into()));
        map.insert("replica".into(), JsonValue::String("r0".into()));
        map.insert("value".into(), JsonValue::String("hello".into()));
    }
    let mut prep = base;
    if let JsonValue::Object(ref mut map) = prep {
        map.insert("phase".into(), JsonValue::String("prepare".into()));
        map.insert("replica".into(), JsonValue::String("r0".into()));
    }
    assert!(obj.is_valid(&pre));
    obj.add_message(&pre, None);
    assert!(obj.is_valid(&prep));
    obj.add_message(&prep, None);
    assert!(obj.is_valid(&prep));
    obj.add_message(&prep, None);
    let (_, _, prepares, _, _) = obj.state();
    assert_eq!(prepares, 1);
}

#[test]
fn pbft_unknown_replica_rejected() {
    let obj = Pbft::default_set();
    let digest = merkle_digest(&JsonValue::String("v".into())).unwrap();
    let msg = JsonValue::object([
        ("consensus".into(), JsonValue::String("pbft".into())),
        ("phase".into(), JsonValue::String("prepare".into())),
        ("replica".into(), JsonValue::String("r9".into())),
        ("sequence".into(), JsonValue::Number(1)),
        ("view".into(), JsonValue::Number(0)),
        ("digest".into(), JsonValue::String(digest)),
    ]);
    assert!(!obj.is_valid(&msg));
}

#[test]
fn tendermint_wrong_height_round_ignored() {
    let mut obj = Tendermint::default_set();
    let digest = merkle_digest(&JsonValue::String("v".into())).unwrap();
    let msg = JsonValue::object([
        ("consensus".into(), JsonValue::String("tendermint".into())),
        ("phase".into(), JsonValue::String("prevote".into())),
        ("replica".into(), JsonValue::String("r0".into())),
        ("height".into(), JsonValue::Number(9)),
        ("round".into(), JsonValue::Number(0)),
        ("digest".into(), JsonValue::String(digest)),
    ]);
    assert!(obj.is_valid(&msg));
    let before = obj.state_snapshot();
    obj.add_message(&msg, None);
    assert!(tendermint_state_eq(&obj.state_snapshot(), &before));
}

#[test]
fn pow_rejects_bad_work() {
    let obj = ProofOfWork::new(4).unwrap();
    let msg = JsonValue::object([
        ("consensus".into(), JsonValue::String("pow".into())),
        ("height".into(), JsonValue::Number(1)),
        ("id".into(), JsonValue::String("f".repeat(64))),
        ("miner".into(), JsonValue::String("alice".into())),
        ("nonce".into(), JsonValue::Number(0)),
        ("parent".into(), JsonValue::String(String::new())),
        ("payload".into(), JsonValue::String("x".into())),
    ]);
    assert!(!obj.is_valid(&msg));
}

#[test]
fn avalanche_constructor_bounds() {
    assert!(Avalanche::new("nope").is_err());
    assert!(Avalanche::with_params("slush", 0, 2, 2).is_err());
    assert!(Avalanche::with_params("slush", 2, 1, 2).is_err());
}

#[test]
fn hotstuff_empty_merkle_head_stable() {
    let a = HotStuff::default_set();
    let b = HotStuff::default_set();
    assert_eq!(a.get_state_digests(), b.get_state_digests());
}
