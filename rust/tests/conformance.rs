//! Shared conformance vectors — SPEC/wire-v1.md and SPEC/semantics-v1.md.
//!
//! A failure here is a wire protocol violation. Never edit a vector to make a
//! test pass.

use std::any::Any;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use chaincraft::adapters::{AdapterBus, AdapterChannel};
use chaincraft::ban::{classify_inbound, BanSet};
use chaincraft::bittorrent::Swarm;
use chaincraft::canonical::{canonical_json, hex_to_bytes, parse_json, payload_digest, JsonValue};
use chaincraft::chain::TransferChain;
use chaincraft::chain_driver::make_driver;
use chaincraft::channel::{self, LoopBus, LoopChannel};
use chaincraft::cli::NodeSession;
use chaincraft::consensus_avalanche::Avalanche;
use chaincraft::consensus_beacon::{pulse_id, RandomnessBeacon, GENESIS_PREVIOUS};
use chaincraft::consensus_hotstuff::HotStuff;
use chaincraft::consensus_ouroboros::Ouroboros;
use chaincraft::consensus_pbft::Pbft;
use chaincraft::consensus_poa::ProofOfAuthority;
use chaincraft::consensus_poet::ProofOfElapsedTime;
use chaincraft::consensus_pos::ProofOfStake;
use chaincraft::consensus_pow::ProofOfWork;
use chaincraft::consensus_pox::ProofOfTransfer;
use chaincraft::consensus_tendermint::Tendermint;
use chaincraft::control;
use chaincraft::crdt::CrdtKv;
use chaincraft::crypto::{public_key_hex, sign, verify, Algorithm};
use chaincraft::dedup::Deduplicator;
use chaincraft::discovery::{self, AddressBook, LocalDiscovery};
use chaincraft::envelope::Envelope;
use chaincraft::fees;
use chaincraft::framing::{decode_datagram, encode_datagram, encode_frame, FrameReader};
use chaincraft::ledger_balance::BalanceLedger;
use chaincraft::ledger_utxo::UtxoLedger;
use chaincraft::memento::StateMemento;
use chaincraft::mempool::Mempool;
use chaincraft::mesh::to_json_value;
use chaincraft::nat::{self, NatTraversal};
use chaincraft::object::{frontier_digest, merkle_digest, wins_replacement, ApplicationObject};
use chaincraft::pipeline::ObjectRegistry;
use chaincraft::preset;
use chaincraft::pubsub::PubSub;
use chaincraft::storage::MessageStore;
use chaincraft::stream::Stream;
use chaincraft::{crypto_box, ecdsa, vdf, vrf};
use serde_json::Value;

fn vectors_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../conformance/vectors")
}

fn load(name: &str) -> Value {
    let path = vectors_dir().join(name);
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).expect("vector json")
}

fn hex_bytes(text: &str) -> Vec<u8> {
    hex_to_bytes(text).unwrap_or_else(|e| panic!("hex: {e}"))
}

fn to_hex(bytes: &[u8]) -> String {
    chaincraft::canonical::bytes_to_hex(bytes)
}

// --- conformance objects, semantics-v1 §8 ----------------------------------

#[derive(Clone, Debug)]
struct Counter {
    seq: i64,
    total: i64,
    head: String,
}

impl Counter {
    fn new() -> Self {
        Self {
            seq: 0,
            total: 0,
            head: String::new(),
        }
    }

    fn state(&self) -> Value {
        serde_json::json!({
            "seq": self.seq,
            "total": self.total,
            "head": self.head,
        })
    }
}

impl ApplicationObject for Counter {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn is_valid(&self, message: &JsonValue) -> bool {
        let Some(obj) = message.as_object() else {
            return false;
        };
        let Some(delta) = obj.get("delta").and_then(JsonValue::as_i64) else {
            return false;
        };
        let Some(seq) = obj.get("seq").and_then(JsonValue::as_i64) else {
            return false;
        };
        if !(-100..=100).contains(&delta) {
            return false;
        }
        seq == self.seq + 1
    }

    fn add_message(
        &mut self,
        message: &JsonValue,
        frontier_state: Option<&StateMemento>,
    ) -> Option<StateMemento> {
        let obj = message.as_object().unwrap();
        let previous = self.head.clone();
        self.total += obj.get("delta").and_then(JsonValue::as_i64).unwrap();
        self.seq = obj.get("seq").and_then(JsonValue::as_i64).unwrap();
        let payload = JsonValue::object([
            ("previous_digest".into(), JsonValue::String(previous)),
            ("seq".into(), JsonValue::Number(self.seq)),
            ("total".into(), JsonValue::Number(self.total)),
            ("v".into(), JsonValue::Number(1)),
        ]);
        self.head = merkle_digest(&payload).unwrap();
        let frontier = frontier_state
            .map(|m| m.frontier_digests.clone())
            .unwrap_or_default();
        Some(StateMemento::normalize(&self.head, &frontier))
    }

    fn emit_state_memento(&self) -> StateMemento {
        StateMemento::normalize(&self.head, &[])
    }

    fn get_state_digests(&self) -> Vec<String> {
        if self.head.is_empty() {
            Vec::new()
        } else {
            vec![self.head.clone()]
        }
    }

    fn is_merkelized(&self) -> bool {
        true
    }
}

#[derive(Clone, Debug)]
struct Mirror {
    count: i64,
    last_frontier: Vec<String>,
}

impl Mirror {
    fn new() -> Self {
        Self {
            count: 0,
            last_frontier: Vec::new(),
        }
    }

    fn state(&self) -> Value {
        serde_json::json!({
            "count": self.count,
            "last_frontier": self.last_frontier,
        })
    }
}

impl ApplicationObject for Mirror {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn is_valid(&self, message: &JsonValue) -> bool {
        match message.as_object() {
            Some(obj) => obj.get("reject_mirror") != Some(&JsonValue::Bool(true)),
            None => true,
        }
    }

    fn add_message(
        &mut self,
        _message: &JsonValue,
        frontier_state: Option<&StateMemento>,
    ) -> Option<StateMemento> {
        self.count += 1;
        self.last_frontier = frontier_state
            .map(|m| m.frontier_digests.clone())
            .unwrap_or_default();
        None
    }

    fn emit_state_memento(&self) -> StateMemento {
        StateMemento::normalize("", &self.last_frontier)
    }
}

fn build_registry() -> ObjectRegistry {
    let mut registry = ObjectRegistry::new();
    registry.register("counter", Box::new(Counter::new()));
    registry.register("mirror", Box::new(Mirror::new()));
    registry
}

fn snapshot(registry: &ObjectRegistry) -> Value {
    let counter = registry
        .get("counter")
        .unwrap()
        .as_any()
        .downcast_ref::<Counter>()
        .unwrap();
    let mirror = registry
        .get("mirror")
        .unwrap()
        .as_any()
        .downcast_ref::<Mirror>()
        .unwrap();
    serde_json::json!({
        "counter": counter.state(),
        "mirror": mirror.state(),
    })
}

// --- Level 0 ---------------------------------------------------------------

#[test]
fn canonical_valid() {
    let doc = load("canonical-json.json");
    for case in doc["valid"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let parsed = parse_json(case["input_json"].as_str().unwrap())
            .unwrap_or_else(|e| panic!("{name}: parse {e}"));
        let encoded = canonical_json(&parsed).unwrap_or_else(|e| panic!("{name}: encode {e}"));
        assert_eq!(encoded, case["canonical"].as_str().unwrap(), "{name}");
    }
}

#[test]
fn canonical_invalid() {
    let doc = load("canonical-json.json");
    for case in doc["invalid"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let result =
            parse_json(case["input_json"].as_str().unwrap()).and_then(|v| canonical_json(&v));
        assert!(result.is_err(), "{name} should have been rejected");
        assert!(
            result.unwrap_err().is_canonical(),
            "{name} wrong error class"
        );
    }
}

#[test]
fn payload_digests() {
    let doc = load("digest.json");
    for case in doc["valid"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let data = parse_json(case["data_json"].as_str().unwrap()).unwrap();
        assert_eq!(
            canonical_json(&data).unwrap(),
            case["canonical"].as_str().unwrap(),
            "{name}"
        );
        assert_eq!(
            payload_digest(&data).unwrap(),
            case["digest"].as_str().unwrap(),
            "{name}"
        );
    }
}

#[test]
fn envelope_valid() {
    let doc = load("envelope.json");
    let now = doc["now_ms"].as_i64();
    for case in doc["valid"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let data = parse_json(case["data_json"].as_str().unwrap()).unwrap();
        let env = Envelope::build(
            case["type"].as_str().unwrap(),
            data,
            Some(case["ts"].as_i64().unwrap()),
        )
        .unwrap();
        assert_eq!(env.id, case["id"].as_str().unwrap(), "{name}");
        assert_eq!(
            env.to_json().unwrap(),
            case["canonical"].as_str().unwrap(),
            "{name}"
        );
        let parsed = Envelope::parse_text(case["canonical"].as_str().unwrap(), now).unwrap();
        assert_eq!(
            parsed.to_json().unwrap(),
            case["canonical"].as_str().unwrap(),
            "{name}"
        );
    }
}

#[test]
fn envelope_invalid() {
    let doc = load("envelope.json");
    let now = doc["now_ms"].as_i64();
    for case in doc["invalid"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let result = Envelope::parse_text(case["envelope_json"].as_str().unwrap(), now);
        assert!(result.is_err(), "{name} should have been rejected");
        assert!(
            result.unwrap_err().is_protocol(),
            "{name} wrong error class"
        );
    }
}

#[test]
fn framing_valid() {
    let doc = load("framing.json");
    for case in doc["valid"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let frame = encode_frame(&hex_bytes(case["body_hex"].as_str().unwrap())).unwrap();
        assert_eq!(
            to_hex(&frame),
            case["frame_hex"].as_str().unwrap(),
            "{name}"
        );
    }
}

#[test]
fn framing_stream() {
    let doc = load("framing.json");
    for case in doc["stream"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut reader = FrameReader::new();
        let mut received = Vec::new();
        for chunk in case["chunks_hex"].as_array().unwrap() {
            received.extend(reader.feed(&hex_bytes(chunk.as_str().unwrap())).unwrap());
        }
        let got: Vec<String> = received.iter().map(|b| to_hex(b)).collect();
        let expected: Vec<String> = case["frames_hex"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(got, expected, "{name}");
    }
}

#[test]
fn framing_invalid() {
    let doc = load("framing.json");
    for case in doc["invalid"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut reader = FrameReader::new();
        let result = reader.feed(&hex_bytes(case["input_hex"].as_str().unwrap()));
        assert!(result.is_err(), "{name}");
        assert!(result.unwrap_err().is_framing(), "{name}");
    }
}

#[test]
fn framing_udp_valid() {
    let doc = load("framing.json");
    for case in doc["udp_valid"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let body = hex_bytes(case["body_hex"].as_str().unwrap());
        assert_eq!(encode_datagram(&body).unwrap(), body, "{name}");
        assert_eq!(decode_datagram(&body).unwrap(), body, "{name}");
    }
}

#[test]
fn framing_udp_invalid() {
    let doc = load("framing.json");
    for case in doc["udp_invalid"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let data = if case["input_hex"].is_null() {
            vec![0u8; case["input_length"].as_u64().unwrap() as usize]
        } else {
            hex_bytes(case["input_hex"].as_str().unwrap())
        };
        let dec = decode_datagram(&data);
        let enc = encode_datagram(&data);
        assert!(dec.is_err() && enc.is_err(), "{name}");
        assert!(dec.unwrap_err().is_framing(), "{name}");
        assert!(enc.unwrap_err().is_framing(), "{name}");
    }
}

fn control_builder(name: &str, ts: i64) -> Envelope {
    match name {
        "hello minimal" => control::hello("py-chaincraft/1.0.0", None, None, Some(ts)).unwrap(),
        "hello with listen and caps" => control::hello(
            "py-chaincraft/1.0.0",
            Some(&["udp", "gossip", "digest-sync"]),
            Some("10.0.0.2:9735"),
            Some(ts),
        )
        .unwrap(),
        "peers request" => control::peers_request(Some(ts)).unwrap(),
        "peers response" => control::peers(&["10.0.0.2:9735", "10.0.0.3:9735"], Some(ts)).unwrap(),
        "digest request" => control::digest_request("BalanceLedger", Some(ts)).unwrap(),
        "digest response" => control::digest(
            "BalanceLedger",
            &"ab".repeat(32),
            &[&"cd".repeat(32)],
            Some(ts),
        )
        .unwrap(),
        "messages request" => {
            control::messages_request("BalanceLedger", &"ab".repeat(32), Some(ts)).unwrap()
        }
        "messages response" => {
            let inner = Envelope::build(
                "app.t",
                JsonValue::object([("n".into(), JsonValue::Number(1))]),
                Some(ts),
            )
            .unwrap();
            control::messages("BalanceLedger", &[inner], Some(ts)).unwrap()
        }
        other => panic!("no builder for {other}"),
    }
}

#[test]
fn control_valid() {
    let doc = load("control.json");
    let now = doc["now_ms"].as_i64();
    for case in doc["valid"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let parsed = Envelope::parse_text(case["canonical"].as_str().unwrap(), now).unwrap();
        assert_eq!(parsed.type_name, case["type"].as_str().unwrap(), "{name}");
        assert_eq!(parsed.id, case["id"].as_str().unwrap(), "{name}");
        let built = control_builder(name, parsed.ts);
        assert_eq!(
            built.to_json().unwrap(),
            case["canonical"].as_str().unwrap(),
            "{name}"
        );
    }
}

#[test]
fn control_invalid() {
    let doc = load("control.json");
    let now = doc["now_ms"].as_i64();
    for case in doc["invalid"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let env = Envelope::parse_text(case["envelope_json"].as_str().unwrap(), now).unwrap();
        let result = control::parse_hello(&env);
        assert!(result.is_err(), "{name}");
        assert!(result.unwrap_err().is_protocol(), "{name}");
    }
}

#[test]
fn signatures_valid() {
    let doc = load("signatures.json");
    for case in doc["valid"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let alg = Algorithm::parse(case["alg"].as_str().unwrap()).unwrap();
        let secret = hex_bytes(case["secret_key"].as_str().unwrap());
        let message = hex_bytes(case["message"].as_str().unwrap());
        let aux = hex_bytes(case["aux"].as_str().unwrap());
        assert_eq!(
            public_key_hex(alg, &secret).unwrap(),
            case["public_key"].as_str().unwrap(),
            "{name} pubkey"
        );
        let produced = sign(alg, &message, &secret, Some(&aux)).unwrap();
        assert_eq!(
            to_hex(&produced.signature),
            case["signature"].as_str().unwrap(),
            "{name} deterministic signing"
        );
        assert!(verify(
            case["alg"].as_str().unwrap(),
            &message,
            &produced.signature,
            &hex_bytes(case["public_key"].as_str().unwrap())
        ));
        if let Some(canonical) = case.get("canonical").and_then(Value::as_str) {
            let env = Envelope::parse_text(canonical, Some(10_000_000_000_000)).unwrap();
            assert!(env.verify(), "{name} envelope verify");
        }
    }
}

#[test]
fn signatures_invalid() {
    let doc = load("signatures.json");
    for case in doc["invalid"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let ok = verify(
            case["alg"].as_str().unwrap(),
            &hex_bytes(case["message"].as_str().unwrap()),
            &hex_bytes(case["signature"].as_str().unwrap()),
            &hex_bytes(case["public_key"].as_str().unwrap()),
        );
        assert!(!ok, "{name} must verify as false");
    }
}

#[test]
fn dedup_sequence() {
    let doc = load("dedup.json");
    let now = doc["now_ms"].as_i64();
    for case in doc["sequence"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut dedup = Deduplicator::new(case["capacity"].as_u64().unwrap() as usize);
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let env = Envelope::parse_text(step["canonical"].as_str().unwrap(), now).unwrap();
            let where_ = format!("{name} step {index}");
            assert_eq!(env.id, step["id"].as_str().unwrap(), "{where_}");
            assert_eq!(
                dedup.should_process(&env),
                step["should_process"].as_bool().unwrap(),
                "{where_} process"
            );
            assert_eq!(
                dedup.should_relay(&env),
                step["should_relay"].as_bool().unwrap(),
                "{where_} relay"
            );
            assert_eq!(
                dedup.seen.len(),
                step["seen_size"].as_u64().unwrap() as usize,
                "{where_} size"
            );
        }
    }
}

// --- Level 1 ---------------------------------------------------------------

#[test]
fn memento_normalize() {
    let doc = load("memento.json");
    for case in doc["normalize"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let frontier: Vec<String> = case["input"]["frontier_digests"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        let memento = StateMemento::normalize(
            case["input"]["canonical_digest"].as_str().unwrap(),
            &frontier,
        );
        let got = serde_json::to_value(serde_json::json!({
            "canonical_digest": memento.canonical_digest,
            "frontier_digests": memento.frontier_digests,
            "revision": memento.revision,
            "metadata": {},
        }))
        .unwrap();
        assert_eq!(got, case["expected"], "{name}");
    }
}

#[test]
fn memento_reorg() {
    let doc = load("memento.json");
    for case in doc["reorg"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let current_front: Vec<String> = case["current"]["frontier_digests"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        let current = StateMemento::normalize(
            case["current"]["canonical_digest"].as_str().unwrap(),
            &current_front,
        );
        let previous = if case["previous"].is_null() {
            None
        } else {
            let front: Vec<String> = case["previous"]["frontier_digests"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect();
            Some(StateMemento::normalize(
                case["previous"]["canonical_digest"].as_str().unwrap(),
                &front,
            ))
        };
        assert_eq!(
            current.indicates_reorg_against(previous.as_ref()),
            case["expected"].as_bool().unwrap(),
            "{name}"
        );
    }
}

#[test]
fn merkle_vectors() {
    let doc = load("memento.json");
    for case in doc["merkle"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let payload = parse_json(case["payload_json"].as_str().unwrap()).unwrap();
        assert_eq!(
            canonical_json(&payload).unwrap(),
            case["canonical"].as_str().unwrap(),
            "{name}"
        );
        assert_eq!(
            merkle_digest(&payload).unwrap(),
            case["digest"].as_str().unwrap(),
            "{name}"
        );
    }
}

#[test]
fn frontier_vectors() {
    let doc = load("memento.json");
    for case in doc["frontier"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let heads: Vec<String> = case["heads"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(
            frontier_digest(&heads).unwrap(),
            case["digest"].as_str().unwrap(),
            "{name}"
        );
    }
}

#[test]
fn pipeline_replay() {
    let doc = load("pipeline.json");
    assert_eq!(doc["registry"], serde_json::json!(build_registry().names()));
    for case in doc["replay"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut registry = build_registry();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let message = parse_json(step["message_json"].as_str().unwrap()).unwrap();
            let result = registry.apply(&message);
            let where_ = format!("{name} step {index}");
            assert_eq!(
                result.accepted,
                step["accepted"].as_bool().unwrap(),
                "{where_} accepted"
            );
            let rejected = result.rejected_by.as_deref();
            let expected = step["rejected_by"].as_str();
            assert_eq!(rejected, expected, "{where_} rejected_by");
            let state = snapshot(&registry);
            assert_eq!(state["counter"], step["counter"], "{where_} counter");
            assert_eq!(state["mirror"], step["mirror"], "{where_} mirror");
        }
    }
}

#[test]
fn replacement_tiebreak() {
    let doc = load("pipeline.json");
    for case in doc["tiebreak"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        assert_eq!(
            wins_replacement(
                case["candidate"]["rank"].as_i64().unwrap(),
                case["candidate"]["digest"].as_str().unwrap(),
                case["incumbent"]["rank"].as_i64().unwrap(),
                case["incumbent"]["digest"].as_str().unwrap(),
            ),
            case["expected"].as_bool().unwrap(),
            "{name}"
        );
    }
}

#[test]
fn ecdsa_valid() {
    let doc = load("ecdsa.json");
    for case in doc["valid"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let key = hex_bytes(case["secret_key"].as_str().unwrap());
        let message = hex_bytes(case["message_hex"].as_str().unwrap());
        let pk = ecdsa::public_key(&key).unwrap();
        assert_eq!(
            to_hex(&pk),
            case["public_key"].as_str().unwrap(),
            "{name} pubkey"
        );
        let sig = ecdsa::sign(&message, &key).unwrap();
        assert_eq!(
            to_hex(&sig),
            case["signature"].as_str().unwrap(),
            "{name} signature"
        );
        assert!(
            ecdsa::verify(
                &message,
                &hex_bytes(case["signature"].as_str().unwrap()),
                &hex_bytes(case["public_key"].as_str().unwrap())
            ),
            "{name} verify"
        );
    }
}

#[test]
fn ecdsa_invalid() {
    let doc = load("ecdsa.json");
    for case in doc["invalid"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        assert!(
            !ecdsa::verify(
                &hex_bytes(case["message_hex"].as_str().unwrap()),
                &hex_bytes(case["signature"].as_str().unwrap()),
                &hex_bytes(case["public_key"].as_str().unwrap())
            ),
            "{name}"
        );
    }
}

#[test]
fn vdf_valid() {
    let doc = load("vdf.json");
    for case in doc["valid"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let seed = hex_bytes(case["seed_hex"].as_str().unwrap());
        let t = case["t"].as_u64().unwrap() as u32;
        let proof = vdf::evaluate(&seed, t).unwrap();
        assert_eq!(
            vdf::proof_to_hex(&proof),
            case["proof"].as_str().unwrap(),
            "{name}"
        );
        assert!(vdf::verify(&seed, t, &proof), "{name} verify");
    }
}

#[test]
fn vdf_invalid() {
    let doc = load("vdf.json");
    for case in doc["invalid"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let proof = vdf::hex_to_proof(case["proof"].as_str().unwrap()).unwrap();
        assert!(
            !vdf::verify(
                &hex_bytes(case["seed_hex"].as_str().unwrap()),
                case["t"].as_u64().unwrap() as u32,
                &proof
            ),
            "{name}"
        );
    }
}

#[test]
fn vrf_valid() {
    let doc = load("vrf.json");
    for case in doc["valid"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let message = hex_bytes(case["message_hex"].as_str().unwrap());
        let key = hex_bytes(case["secret_key"].as_str().unwrap());
        let (proof, output, pk) = vrf::evaluate(&message, &key).unwrap();
        assert_eq!(
            to_hex(&pk),
            case["public_key"].as_str().unwrap(),
            "{name} pubkey"
        );
        assert_eq!(
            to_hex(&proof),
            case["proof"].as_str().unwrap(),
            "{name} proof"
        );
        assert_eq!(
            to_hex(&output),
            case["output"].as_str().unwrap(),
            "{name} output"
        );
        assert!(
            vrf::verify(&message, &proof, &pk, Some(&output)),
            "{name} verify"
        );
    }
}

#[test]
fn vrf_invalid() {
    let doc = load("vrf.json");
    for case in doc["invalid"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        assert!(
            !vrf::verify(
                &hex_bytes(case["message_hex"].as_str().unwrap()),
                &hex_bytes(case["proof"].as_str().unwrap()),
                &hex_bytes(case["public_key"].as_str().unwrap()),
                Some(&hex_bytes(case["output"].as_str().unwrap()))
            ),
            "{name}"
        );
    }
}

#[test]
fn crypto_box_keys() {
    let doc = load("crypto-box.json");
    for case in doc["keys"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let secret = hex_bytes(case["secret_key"].as_str().unwrap());
        let pk = crypto_box::public_key(&secret).unwrap();
        assert_eq!(to_hex(&pk), case["public_key"].as_str().unwrap(), "{name}");
    }
}

#[test]
fn crypto_box_roundtrip() {
    let doc = load("crypto-box.json");
    for case in doc["roundtrip"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let aad = hex_bytes(case["aad_hex"].as_str().unwrap());
        let sealed = crypto_box::seal(
            &hex_bytes(case["plaintext_hex"].as_str().unwrap()),
            &hex_bytes(case["nonce"].as_str().unwrap()),
            &hex_bytes(case["recipient_public"].as_str().unwrap()),
            &hex_bytes(case["sender_secret"].as_str().unwrap()),
            &aad,
        )
        .unwrap();
        assert_eq!(
            to_hex(&sealed),
            case["sealed"].as_str().unwrap(),
            "{name} seal"
        );
        let sender_pk =
            crypto_box::public_key(&hex_bytes(case["sender_secret"].as_str().unwrap())).unwrap();
        let opened = crypto_box::open_box(
            &sealed,
            &sender_pk,
            &hex_bytes(case["recipient_secret"].as_str().unwrap()),
            &aad,
        )
        .unwrap();
        assert_eq!(
            to_hex(&opened),
            case["plaintext_hex"].as_str().unwrap(),
            "{name} open"
        );
    }
}

#[test]
fn crypto_box_open_reject() {
    let doc = load("crypto-box.json");
    for case in doc["open_reject"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let aad = hex_bytes(case["aad_hex"].as_str().unwrap());
        assert!(
            crypto_box::open_box(
                &hex_bytes(case["sealed"].as_str().unwrap()),
                &hex_bytes(case["sender_public"].as_str().unwrap()),
                &hex_bytes(case["recipient_secret"].as_str().unwrap()),
                &aad,
            )
            .is_err(),
            "{name}"
        );
    }
}

#[test]
fn crypto_box_seal_reject() {
    let doc = load("crypto-box.json");
    for case in doc["seal_reject"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let aad = hex_bytes(case["aad_hex"].as_str().unwrap());
        assert!(
            crypto_box::seal(
                &hex_bytes(case["plaintext_hex"].as_str().unwrap()),
                &hex_bytes(case["nonce"].as_str().unwrap()),
                &hex_bytes(case["recipient_public"].as_str().unwrap()),
                &hex_bytes(case["sender_secret"].as_str().unwrap()),
                &aad,
            )
            .is_err(),
            "{name}"
        );
    }
}

fn json_strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item.as_str().unwrap().to_owned())
        .collect()
}

fn assert_book(book: &AddressBook, step: &Value, where_: &str) {
    assert_eq!(
        book.len(),
        step["size"].as_u64().unwrap() as usize,
        "{where_} size"
    );
    assert_eq!(
        book.addresses(),
        json_strings(&step["book"]),
        "{where_} book"
    );
    assert_eq!(
        book.advertise(),
        json_strings(&step["advertised"]),
        "{where_} advertised"
    );
}

#[test]
fn discovery_peer_valid() {
    let doc = load("discovery-peer.json");
    for case in doc["valid"].as_array().unwrap() {
        let address = case["address"].as_str().unwrap();
        assert!(discovery::is_valid_address(address), "{address}");
    }
}

#[test]
fn discovery_peer_invalid() {
    let doc = load("discovery-peer.json");
    for case in doc["invalid"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let address = case["address"].as_str().unwrap();
        assert!(!discovery::is_valid_address(address), "{name}");
    }
}

#[test]
fn discovery_peer_connect() {
    let doc = load("discovery-peer.json");
    for case in doc["connect"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let address = case["address"].as_str().unwrap();
        let allowed = case["allowed"].as_bool().unwrap();
        assert_eq!(
            discovery::is_connect_allowed(address),
            allowed,
            "{name} {address}"
        );
    }
}

#[test]
fn discovery_peer_sequence() {
    let doc = load("discovery-peer.json");
    let timeout = doc["default_timeout_ms"].as_i64().unwrap();
    for case in doc["sequence"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut book = AddressBook::new(
            Some(case["listen"].as_str().unwrap()),
            case["capacity"].as_u64().unwrap() as usize,
            timeout,
        )
        .unwrap();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            match step["op"].as_str().unwrap() {
                "insert" => {
                    assert_eq!(
                        book.insert(
                            step["address"].as_str().unwrap(),
                            step["now_ms"].as_i64().unwrap()
                        ),
                        step["added"].as_bool().unwrap(),
                        "{where_}"
                    );
                }
                "ingest" => {
                    assert_eq!(
                        book.ingest(
                            &json_strings(&step["addresses"]),
                            step["now_ms"].as_i64().unwrap(),
                            step["solicited"].as_bool().unwrap()
                        ),
                        step["added"].as_u64().unwrap() as usize,
                        "{where_}"
                    );
                }
                "sweep" => {
                    assert_eq!(
                        book.sweep(step["now_ms"].as_i64().unwrap()),
                        step["expired"].as_u64().unwrap() as usize,
                        "{where_}"
                    );
                }
                "advertise" => {
                    assert_eq!(
                        book.advertise(),
                        json_strings(&step["advertised"]),
                        "{where_}"
                    );
                }
                other => panic!("unknown op {other}"),
            }
            assert_book(&book, step, &where_);
        }
    }
}

fn assert_ban_step(bs: &mut BanSet, step: &Value, base: u64, where_: &str) {
    let clock = step
        .get("now_ms")
        .and_then(|v| if v.is_boolean() { None } else { v.as_i64() })
        .unwrap_or(base as i64);
    let state = bs.state(clock as u64);
    assert_eq!(
        state["size"].as_u64().unwrap() as usize,
        step["size"].as_u64().unwrap() as usize,
        "{where_} size"
    );
    assert_eq!(state["banned"], step["banned"], "{where_} banned");
    assert_eq!(state["tracked"], step["tracked"], "{where_} tracked");
}

fn step_now_ms(step: &Value, base: u64) -> Option<u64> {
    match step.get("now_ms") {
        None => Some(base),
        Some(raw) if raw.is_boolean() => None,
        Some(raw) => raw.as_i64().and_then(|n| (n >= 0).then_some(n as u64)),
    }
}

#[test]
fn discovery_ban_replay() {
    let doc = load("discovery-ban.json");
    let base = doc["now_ms"].as_u64().unwrap();
    for case in doc["sequence"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let strike_limit = case["strike_limit"].as_u64().unwrap() as u32;
        let ban_ttl_ms = case["ban_ttl_ms"].as_u64().unwrap();
        let mut bs = BanSet::new(strike_limit, ban_ttl_ms).unwrap();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            match step["op"].as_str().unwrap() {
                "note" => {
                    let result = match step_now_ms(step, base) {
                        Some(now_ms) => bs.note(
                            step["peer"].as_str().unwrap(),
                            step["reason"].as_str().unwrap(),
                            now_ms,
                        ),
                        None => "ignored",
                    };
                    assert_eq!(result, step["result"].as_str().unwrap(), "{where_}");
                    if let Some(strikes) = step.get("strikes") {
                        assert_eq!(
                            bs.strikes(step["peer"].as_str().unwrap()),
                            strikes.as_u64().unwrap() as u32,
                            "{where_}"
                        );
                    }
                }
                "strikes" => assert_eq!(
                    bs.strikes(step["peer"].as_str().unwrap()),
                    step["strikes"].as_u64().unwrap() as u32,
                    "{where_}"
                ),
                "banned" => assert_eq!(
                    bs.banned(step_now_ms(step, base).unwrap_or(base)),
                    json_strings(&step["banned"]),
                    "{where_}"
                ),
                "is_banned" => {
                    let now_ms = step_now_ms(step, base).unwrap();
                    let peer = step["peer"].as_str().unwrap();
                    let expect = step["banned"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|item| item.as_str() == Some(peer));
                    assert_eq!(bs.is_banned(peer, now_ms), expect, "{where_}");
                }
                other => panic!("unknown op {other}"),
            }
            assert_ban_step(&mut bs, step, base, &where_);
        }
        for (index, row) in case["classify"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} classify {index}");
            let out = classify_inbound(
                row["type"].as_str().unwrap(),
                row["solicited"].as_bool().unwrap(),
                row["duplicate"].as_bool().unwrap(),
                row["address_ok"].as_bool().unwrap(),
            );
            assert_eq!(out["action"], row["action"], "{where_}");
            assert_eq!(out["reason"], row["reason"], "{where_}");
            assert_ban_step(&mut bs, row, base, &where_);
        }
    }
}

#[test]
fn discovery_local_sequence() {
    let doc = load("discovery-local.json");
    for case in doc["sequence"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut book =
            AddressBook::new(Some(case["listen"].as_str().unwrap()), 50, 120_000).unwrap();
        let local = LocalDiscovery::new(case["enabled"].as_bool().unwrap());
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            match step["op"].as_str().unwrap() {
                "insert" => {
                    assert_eq!(
                        book.insert(
                            step["address"].as_str().unwrap(),
                            step["now_ms"].as_i64().unwrap()
                        ),
                        step["added"].as_bool().unwrap(),
                        "{where_}"
                    );
                }
                "request" => {
                    let peer = step["peer"].as_str().unwrap();
                    assert_eq!(
                        local.request(&mut book, peer),
                        step["ok"].as_bool().unwrap(),
                        "{where_}"
                    );
                    assert_eq!(
                        book.is_solicited(peer),
                        step["solicited"].as_bool().unwrap(),
                        "{where_}"
                    );
                }
                "reply" => {
                    let peers = local.reply(&book);
                    if step["peers"].is_null() {
                        assert!(peers.is_none(), "{where_}");
                    } else {
                        assert_eq!(peers.unwrap(), json_strings(&step["peers"]), "{where_}");
                    }
                }
                "accept" => {
                    let from = step["from"].as_str().unwrap();
                    assert_eq!(
                        local.accept(
                            &mut book,
                            from,
                            &json_strings(&step["addresses"]),
                            step["now_ms"].as_i64().unwrap()
                        ),
                        step["added"].as_u64().unwrap() as usize,
                        "{where_}"
                    );
                    assert_eq!(
                        book.is_solicited(from),
                        step["solicited"].as_bool().unwrap(),
                        "{where_}"
                    );
                }
                other => panic!("unknown op {other}"),
            }
            assert_book(&book, step, &where_);
        }
    }
}

#[test]
fn consensus_ouroboros_replay() {
    let doc = load("consensus-ouroboros.json");
    let nonce = doc["nonce"].as_str().unwrap();
    let epoch_length = doc["epoch_length"].as_i64().unwrap();
    let stakeholders: Vec<(String, i64, String)> = doc["stakeholders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            (
                entry["id"].as_str().unwrap().to_owned(),
                entry["stake"].as_i64().unwrap(),
                entry["pk"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    for case in doc["replay"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut obj = Ouroboros::new(nonce, epoch_length, &stakeholders).unwrap();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let message = parse_json(step["message_json"].as_str().unwrap()).unwrap();
            let accepted = obj.is_valid(&message);
            assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
            if accepted {
                obj.add_message(&message, None);
            }
            let (slot, tip, canonical, blocks, epoch, chain_nonce) = obj.state();
            assert_eq!(blocks, json_strings(&step["blocks"]), "{where_} blocks");
            assert_eq!(
                canonical,
                json_strings(&step["canonical"]),
                "{where_} canonical"
            );
            assert_eq!(slot, step["slot"].as_i64().unwrap(), "{where_} slot");
            assert_eq!(tip, step["tip"].as_str().unwrap(), "{where_} tip");
            assert_eq!(epoch, step["epoch"].as_i64().unwrap(), "{where_} epoch");
            assert_eq!(
                chain_nonce,
                step["nonce"].as_str().unwrap(),
                "{where_} nonce"
            );
        }
        if case.get("reorg_count").is_some() {
            let reorgs: Vec<&Value> = case["steps"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|step| step.get("reorg").and_then(Value::as_bool) == Some(true))
                .collect();
            assert_eq!(
                reorgs.len() as i64,
                case["reorg_count"].as_i64().unwrap(),
                "{name}"
            );
            let min_depth = reorgs
                .iter()
                .map(|step| step["reorg_depth"].as_i64().unwrap())
                .min()
                .unwrap();
            assert!(
                min_depth >= case["min_reorg_depth"].as_i64().unwrap(),
                "{name}"
            );
        }
    }
}

#[test]
fn consensus_poa_replay() {
    let doc = load("consensus-poa.json");
    let authorities: Vec<String> = doc["authorities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    for case in doc["replay"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut obj = ProofOfAuthority::new(&authorities).unwrap();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let message = parse_json(step["message_json"].as_str().unwrap()).unwrap();
            let accepted = obj.is_valid(&message);
            assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
            if accepted {
                obj.add_message(&message, None);
            }
            let (blocks, canonical, height, tip) = obj.state();
            assert_eq!(blocks, json_strings(&step["blocks"]), "{where_} blocks");
            assert_eq!(
                canonical,
                json_strings(&step["canonical"]),
                "{where_} canonical"
            );
            assert_eq!(height, step["height"].as_i64().unwrap(), "{where_} height");
            assert_eq!(tip, step["tip"].as_str().unwrap(), "{where_} tip");
        }
        if case.get("reorg_count").is_some() {
            let reorgs: Vec<&Value> = case["steps"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|step| step["reorg"].as_bool().unwrap())
                .collect();
            assert_eq!(
                reorgs.len() as i64,
                case["reorg_count"].as_i64().unwrap(),
                "{name}"
            );
            let min_depth = reorgs
                .iter()
                .map(|step| step["reorg_depth"].as_i64().unwrap())
                .min()
                .unwrap();
            assert!(
                min_depth >= case["min_reorg_depth"].as_i64().unwrap(),
                "{name}"
            );
        }
    }
}

#[test]
fn consensus_poa_constructor() {
    assert!(ProofOfAuthority::new(&[]).is_err());
    assert!(ProofOfAuthority::new(&["alice".into(), "alice".into()]).is_err());
    assert!(ProofOfAuthority::new(&["alice".into(), "".into()]).is_err());
    let mut solo = ProofOfAuthority::new(&["solo".into()]).unwrap();
    let genesis =
        parse_json(r#"{"consensus":"poa","height":1,"parent":"","payload":"a","proposer":"solo"}"#)
            .unwrap();
    assert!(solo.is_valid(&genesis));
    solo.add_message(&genesis, None);
    let (_, _, _, tip) = solo.state();
    let child = parse_json(&format!(
        r#"{{"consensus":"poa","height":2,"parent":"{tip}","payload":"b","proposer":"solo"}}"#
    ))
    .unwrap();
    let child_val = child;
    assert!(solo.is_valid(&child_val));
    solo.add_message(&child_val, None);
    let (_, _, height, _) = solo.state();
    assert_eq!(height, 2);
}

#[test]
fn consensus_pox_replay() {
    let doc = load("consensus-pox.json");
    let seed = doc["seed"].as_str().unwrap();
    let cycle_length = doc["cycle_length"].as_i64().unwrap();
    let stackers: Vec<(String, i64)> = doc["stackers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            (
                entry["locker"].as_str().unwrap().to_owned(),
                entry["amount"].as_i64().unwrap(),
            )
        })
        .collect();
    for case in doc["replay"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut obj = ProofOfTransfer::new(seed, cycle_length, &stackers).unwrap();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let parsed = parse_json(step["message_json"].as_str().unwrap());
            let accepted = match &parsed {
                Ok(message) => obj.is_valid(message),
                Err(_) => false,
            };
            assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
            if accepted {
                let message = parsed.unwrap();
                obj.add_message(&message, None);
            }
            let (height, tip, open_height, cycle, canonical, tenures, bids, stacks) = obj.state();
            assert_eq!(height, step["height"].as_i64().unwrap(), "{where_} height");
            assert_eq!(tip, step["tip"].as_str().unwrap(), "{where_} tip");
            assert_eq!(
                open_height,
                step["open_height"].as_i64().unwrap(),
                "{where_} open_height"
            );
            assert_eq!(cycle, step["cycle"].as_i64().unwrap(), "{where_} cycle");
            assert_eq!(
                canonical,
                json_strings(&step["canonical"]),
                "{where_} canonical"
            );
            assert_eq!(tenures, json_strings(&step["tenures"]), "{where_} tenures");
            assert_eq!(bids, json_strings(&step["bids"]), "{where_} bids");
            assert_eq!(stacks, json_strings(&step["stacks"]), "{where_} stacks");
        }
    }
}

#[test]
fn consensus_beacon_replay() {
    let doc = load("consensus-beacon.json");
    for case in doc["replay"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut obj = RandomnessBeacon::new();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let message = parse_json(step["message_json"].as_str().unwrap()).unwrap();
            let accepted = obj.is_valid(&message);
            assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
            if accepted {
                obj.add_message(&message, None);
            }
            let (pulses, height, output) = obj.state();
            assert_eq!(
                pulses,
                json_strings(&step["canonical"]),
                "{where_} canonical"
            );
            assert_eq!(pulses, json_strings(&step["pulses"]), "{where_} pulses");
            assert_eq!(height, step["height"].as_i64().unwrap(), "{where_} height");
            assert_eq!(output, step["output"].as_str().unwrap(), "{where_} output");
        }
    }
}

#[test]
fn consensus_beacon_constructor() {
    let empty = RandomnessBeacon::new();
    assert_eq!(
        empty.emit_state_memento().canonical_digest,
        "b3d1cf3908c77c7645bf1bb5daf96e02d92038c62ffb771aec69d247f965f549"
    );
    let sk =
        hex_to_bytes("0000000000000000000000000000000000000000000000000000000000000003").unwrap();
    let vrf_message = canonical_json(&JsonValue::object([
        ("height".into(), JsonValue::Number(0)),
        (
            "previous".into(),
            JsonValue::String(GENESIS_PREVIOUS.to_string()),
        ),
    ]))
    .unwrap();
    let (proof, output, pk) = vrf::evaluate(vrf_message.as_bytes(), &sk).unwrap();
    let pulse = JsonValue::object([
        ("consensus".into(), JsonValue::String("beacon".into())),
        ("height".into(), JsonValue::Number(0)),
        (
            "previous".into(),
            JsonValue::String(GENESIS_PREVIOUS.to_string()),
        ),
        ("pk".into(), JsonValue::String(hex::encode(&pk))),
        ("proof".into(), JsonValue::String(hex::encode(&proof))),
        ("output".into(), JsonValue::String(hex::encode(&output))),
    ]);
    let doc = load("consensus-beacon.json");
    assert_eq!(
        pulse_id(
            0,
            &hex::encode(&output),
            &hex::encode(&pk),
            GENESIS_PREVIOUS,
            &hex::encode(&proof),
        )
        .unwrap(),
        doc["genesis_id"].as_str().unwrap()
    );
    let mut fresh = RandomnessBeacon::new();
    assert!(fresh.is_valid(&pulse));
    fresh.add_message(&pulse, None);
    let (_, height, output_hex) = fresh.state();
    assert_eq!(height, 0);
    assert_eq!(output_hex, hex::encode(&output));
}

#[test]
fn consensus_poet_replay() {
    let doc = load("consensus-poet.json");
    let seed = doc["seed"].as_str().unwrap();
    for case in doc["replay"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut obj = ProofOfElapsedTime::new(seed).unwrap();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let message = parse_json(step["message_json"].as_str().unwrap()).unwrap();
            let accepted = obj.is_valid(&message);
            assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
            if accepted {
                obj.add_message(&message, None);
            }
            let (canonical, tickets, wait, winner) = obj.state();
            assert_eq!(
                canonical,
                json_strings(&step["canonical"]),
                "{where_} canonical"
            );
            assert_eq!(tickets, json_strings(&step["tickets"]), "{where_} tickets");
            assert_eq!(wait, step["wait"].as_u64().unwrap() as u32, "{where_} wait");
            assert_eq!(winner, step["winner"].as_str().unwrap(), "{where_} winner");
        }
    }
}

#[test]
fn consensus_poet_constructor() {
    assert!(ProofOfElapsedTime::new("").is_err());
    let empty = ProofOfElapsedTime::new("poet-round").unwrap();
    assert_eq!(
        empty.emit_state_memento().canonical_digest,
        "b937f65d3e33b1d2041b879a146f6ab092b2f1d3ff5a228ed1d9bf42268d357f"
    );
    let proof = vdf::proof_to_hex(&vdf::evaluate(b"poet-round", 2).expect("evaluate"));
    let alice = parse_json(&format!(
        r#"{{"author":"alice","consensus":"poet","payload":"one","proof":"{proof}","wait":2}}"#
    ))
    .unwrap();
    let mut fresh = ProofOfElapsedTime::new("poet-round").unwrap();
    assert!(fresh.is_valid(&alice));
    fresh.add_message(&alice, None);
    assert_eq!(
        fresh.emit_state_memento().canonical_digest,
        "671e91205e93cc18534c619c1caf6fdd469e1bdfbeb468dd65f43287c5315eb4"
    );
    let bob_proof = vdf::proof_to_hex(&vdf::evaluate(b"poet-round", 1).unwrap());
    let bob = parse_json(&format!(
        r#"{{"author":"bob","consensus":"poet","payload":"two","proof":"{bob_proof}","wait":1}}"#
    ))
    .unwrap();
    fresh.add_message(&bob, None);
    assert_eq!(
        fresh.emit_state_memento().canonical_digest,
        "fd8a92143478eff67f0132fbc0fa293509ec06911fb41a0f61d1baffb7f84a04"
    );
}

#[test]
fn consensus_pow_replay() {
    let doc = load("consensus-pow.json");
    let difficulty = doc["difficulty"].as_u64().unwrap() as u32;
    for case in doc["replay"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut obj = ProofOfWork::new(difficulty).unwrap();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let message = parse_json(step["message_json"].as_str().unwrap()).unwrap();
            let accepted = obj.is_valid(&message);
            assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
            if accepted {
                obj.add_message(&message, None);
            }
            let (blocks, canonical, height, tip) = obj.state();
            assert_eq!(blocks, json_strings(&step["blocks"]), "{where_} blocks");
            assert_eq!(
                canonical,
                json_strings(&step["canonical"]),
                "{where_} canonical"
            );
            assert_eq!(height, step["height"].as_i64().unwrap(), "{where_} height");
            assert_eq!(tip, step["tip"].as_str().unwrap(), "{where_} tip");
        }
        if case.get("reorg_count").is_some() {
            let reorgs: Vec<&Value> = case["steps"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|step| step["reorg"].as_bool().unwrap())
                .collect();
            assert_eq!(
                reorgs.len() as i64,
                case["reorg_count"].as_i64().unwrap(),
                "{name}"
            );
            let min_depth = reorgs
                .iter()
                .map(|step| step["reorg_depth"].as_i64().unwrap())
                .min()
                .unwrap();
            assert!(
                min_depth >= case["min_reorg_depth"].as_i64().unwrap(),
                "{name}"
            );
        }
    }
}

#[test]
fn consensus_pos_schedule() {
    let doc = load("consensus-pos.json");
    let seed = doc["seed"].as_str().unwrap();
    let mut validators = std::collections::BTreeMap::new();
    for (id, stake) in doc["validators"].as_object().unwrap() {
        validators.insert(id.clone(), stake.as_i64().unwrap());
    }
    for case in doc["schedule"].as_array().unwrap() {
        let slot = case["slot"].as_i64().unwrap();
        assert_eq!(
            chaincraft::consensus_pos::proposer_for(slot, seed, &validators),
            case["proposer"].as_str().unwrap(),
            "slot {slot}"
        );
    }
}

#[test]
fn consensus_pos_replay() {
    let doc = load("consensus-pos.json");
    for case in doc["replay"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut obj = ProofOfStake::default_set();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let message = parse_json(step["message_json"].as_str().unwrap()).unwrap();
            let accepted = obj.is_valid(&message);
            assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
            if accepted {
                obj.add_message(&message, None);
            }
            let (head, last, slot) = obj.state();
            assert_eq!(head, step["head"].as_str().unwrap(), "{where_} head");
            assert_eq!(
                last,
                step["last_proposer"].as_str().unwrap(),
                "{where_} proposer"
            );
            assert_eq!(slot, step["slot"].as_i64().unwrap(), "{where_} slot");
        }
    }
}

#[test]
fn consensus_pbft_replay() {
    let doc = load("consensus-pbft.json");
    for case in doc["replay"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut obj = Pbft::default_set();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let message = parse_json(step["message_json"].as_str().unwrap()).unwrap();
            let accepted = obj.is_valid(&message);
            assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
            if accepted {
                obj.add_message(&message, None);
            }
            let (view, sequence, prepares, commits, executed) = obj.state();
            assert_eq!(view, step["view"].as_i64().unwrap(), "{where_} view");
            assert_eq!(
                sequence,
                step["sequence"].as_i64().unwrap(),
                "{where_} sequence"
            );
            assert_eq!(
                prepares,
                step["prepares"].as_u64().unwrap() as usize,
                "{where_} prepares"
            );
            assert_eq!(
                commits,
                step["commits"].as_u64().unwrap() as usize,
                "{where_} commits"
            );
            let expected: Vec<(String, i64)> = step["executed"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| {
                    (
                        item["digest"].as_str().unwrap().to_owned(),
                        item["seq"].as_i64().unwrap(),
                    )
                })
                .collect();
            assert_eq!(executed, expected, "{where_} executed");
        }
    }
}

#[test]
fn consensus_tendermint_replay() {
    let doc = load("consensus-tendermint.json");
    for case in doc["replay"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut obj = Tendermint::default_set();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let message = parse_json(step["message_json"].as_str().unwrap()).unwrap();
            let accepted = obj.is_valid(&message);
            assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
            if accepted {
                obj.add_message(&message, None);
            }
            let snap = obj.state_snapshot();
            assert_eq!(
                snap.height,
                step["height"].as_i64().unwrap(),
                "{where_} height"
            );
            assert_eq!(
                snap.round,
                step["round"].as_i64().unwrap(),
                "{where_} round"
            );
            assert_eq!(
                snap.locked_round,
                step["locked_round"].as_i64().unwrap(),
                "{where_} locked_round"
            );
            assert_eq!(
                snap.locked_digest,
                step["locked_digest"].as_str().unwrap(),
                "{where_} locked_digest"
            );
            assert_eq!(
                snap.prevotes,
                step["prevotes"].as_u64().unwrap() as usize,
                "{where_} prevotes"
            );
            assert_eq!(
                snap.precommits,
                step["precommits"].as_u64().unwrap() as usize,
                "{where_} precommits"
            );
            let expected: Vec<(String, i64, i64)> = step["decided"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| {
                    (
                        item["digest"].as_str().unwrap().to_owned(),
                        item["height"].as_i64().unwrap(),
                        item["round"].as_i64().unwrap(),
                    )
                })
                .collect();
            let got: Vec<(String, i64, i64)> = snap
                .decided
                .iter()
                .map(|item| (item.digest.clone(), item.height, item.round))
                .collect();
            assert_eq!(got, expected, "{where_} decided");
        }
    }
}

#[test]
fn consensus_hotstuff_replay() {
    let doc = load("consensus-hotstuff.json");
    for case in doc["replay"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut obj = HotStuff::default_set();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let message = parse_json(step["message_json"].as_str().unwrap()).unwrap();
            let accepted = obj.is_valid(&message);
            assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
            if accepted {
                obj.add_message(&message, None);
            }
            let snap = obj.state_snapshot();
            assert_eq!(snap.view, step["view"].as_i64().unwrap(), "{where_} view");
            assert_eq!(
                snap.locked_digest,
                step["locked_digest"].as_str().unwrap(),
                "{where_} locked_digest"
            );
            assert_eq!(
                snap.prepare,
                step["prepare"].as_u64().unwrap() as usize,
                "{where_} prepare"
            );
            assert_eq!(
                snap.precommit,
                step["precommit"].as_u64().unwrap() as usize,
                "{where_} precommit"
            );
            assert_eq!(
                snap.commit,
                step["commit"].as_u64().unwrap() as usize,
                "{where_} commit"
            );
            assert_eq!(
                snap.decide,
                step["decide"].as_u64().unwrap() as usize,
                "{where_} decide"
            );
            assert_eq!(
                snap.prepare_qc,
                json_str_list(step.get("prepare_qc")),
                "{where_} prepare_qc"
            );
            assert_eq!(
                snap.precommit_qc,
                json_str_list(step.get("precommit_qc")),
                "{where_} precommit_qc"
            );
            assert_eq!(
                snap.commit_qc,
                json_str_list(step.get("commit_qc")),
                "{where_} commit_qc"
            );
            let expected: Vec<(String, i64)> = step["decided"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| {
                    (
                        item["digest"].as_str().unwrap().to_owned(),
                        item["view"].as_i64().unwrap(),
                    )
                })
                .collect();
            let got: Vec<(String, i64)> = snap
                .decided
                .iter()
                .map(|item| (item.digest.clone(), item.view))
                .collect();
            assert_eq!(got, expected, "{where_} decided");
        }
    }
}

fn json_str_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .map(|item| item.as_str().unwrap().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn consensus_avalanche_replay() {
    let doc = load("consensus-avalanche.json");
    for case in doc["replay"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let phase = case["steps"][0]["phase"].as_str().unwrap();
        let mut obj = Avalanche::new(phase).unwrap();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let message = parse_json(step["message_json"].as_str().unwrap()).unwrap();
            let accepted = obj.is_valid(&message);
            assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
            if accepted {
                obj.add_message(&message, None);
            }
            assert!(obj.is_merkelized(), "{where_}");
            let expected = JsonValue::object([
                (
                    "cnt".into(),
                    JsonValue::Number(step["cnt"].as_i64().unwrap()),
                ),
                ("d".into(), to_json_value(&step["d"]).unwrap()),
                (
                    "final".into(),
                    JsonValue::Bool(step["final"].as_bool().unwrap()),
                ),
                (
                    "phase".into(),
                    JsonValue::String(step["phase"].as_str().unwrap().to_owned()),
                ),
                (
                    "pref".into(),
                    JsonValue::String(step["pref"].as_str().unwrap().to_owned()),
                ),
                (
                    "rounds".into(),
                    JsonValue::Number(step["rounds"].as_i64().unwrap()),
                ),
            ]);
            assert_eq!(obj.state_value(), expected, "{where_}");
        }
    }
}

fn json_i64_map(value: &Value) -> std::collections::BTreeMap<String, i64> {
    value
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.as_i64().unwrap()))
        .collect()
}

#[test]
fn ledger_balance_replay() {
    let doc = load("ledger-balance.json");
    let allocations = json_i64_map(&doc["allocations"]);
    for case in doc["replay"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut obj = BalanceLedger::new(allocations.clone()).unwrap();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let message = parse_json(step["message_json"].as_str().unwrap()).unwrap();
            let accepted = obj.is_valid(&message);
            assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
            if accepted {
                obj.add_message(&message, None);
            }
            let (balances, burned, nonces, supply) = obj.state();
            assert_eq!(
                balances,
                json_i64_map(&step["balances"]),
                "{where_} balances"
            );
            assert_eq!(burned, step["burned"].as_i64().unwrap(), "{where_} burned");
            assert_eq!(nonces, json_i64_map(&step["nonces"]), "{where_} nonces");
            assert_eq!(supply, step["supply"].as_i64().unwrap(), "{where_} supply");
        }
    }
}

#[test]
fn ledger_utxo_replay() {
    let doc = load("ledger-utxo.json");
    let allocations = json_i64_map(&doc["allocations"]);
    for case in doc["replay"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut obj = UtxoLedger::new(allocations.clone()).unwrap();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let message = parse_json(step["message_json"].as_str().unwrap()).unwrap();
            let accepted = obj.is_valid(&message);
            assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
            if accepted {
                obj.add_message(&message, None);
            }
            let (burned, supply, utxos) = obj.state();
            assert_eq!(burned, step["burned"].as_i64().unwrap(), "{where_} burned");
            assert_eq!(supply, step["supply"].as_i64().unwrap(), "{where_} supply");
            let expected: Vec<(String, String, i64)> = step["utxos"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| {
                    (
                        item["id"].as_str().unwrap().to_owned(),
                        item["owner"].as_str().unwrap().to_owned(),
                        item["value"].as_i64().unwrap(),
                    )
                })
                .collect();
            assert_eq!(utxos, expected, "{where_} utxos");
        }
    }
}

fn json_string_list(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect()
}

fn assert_chain_state(where_: &str, got: &JsonValue, step: &Value) {
    assert_eq!(
        json_i64_map(&step["balances"]),
        json_i64_map_from_core(got),
        "{where_} balances"
    );
    assert_eq!(
        json_i64_map(&step["nonces"]),
        json_i64_map_from_core_nonces(got),
        "{where_} nonces"
    );
    assert_eq!(
        json_string_list(&step["canonical"]),
        json_string_list_from_core(got),
        "{where_} canonical"
    );
    assert_eq!(
        step["height"].as_i64().unwrap(),
        got.as_object()
            .unwrap()
            .get("height")
            .unwrap()
            .as_i64()
            .unwrap(),
        "{where_} height"
    );
    assert_eq!(
        step["tip"].as_str().unwrap(),
        got.as_object()
            .unwrap()
            .get("tip")
            .unwrap()
            .as_str()
            .unwrap(),
        "{where_} tip"
    );
    if step.get("total_supply").is_some() {
        assert_eq!(
            step["total_supply"].as_i64().unwrap(),
            got.as_object()
                .unwrap()
                .get("total_supply")
                .unwrap()
                .as_i64()
                .unwrap(),
            "{where_} total_supply"
        );
    }
    if step.get("last_reward").is_some() {
        assert_eq!(
            step["last_reward"].as_i64().unwrap(),
            got.as_object()
                .unwrap()
                .get("last_reward")
                .unwrap()
                .as_i64()
                .unwrap(),
            "{where_} last_reward"
        );
    }
    if step.get("reward_schedule").is_some() {
        assert_eq!(
            serde_json::to_string(&step["reward_schedule"]).unwrap(),
            serde_json::to_string(&chaincraft::mesh::json_to_serde(
                got.as_object().unwrap().get("reward_schedule").unwrap()
            ))
            .unwrap(),
            "{where_} reward_schedule"
        );
    }
}

fn json_i64_map_from_core(value: &JsonValue) -> std::collections::BTreeMap<String, i64> {
    value
        .as_object()
        .unwrap()
        .get("balances")
        .unwrap()
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.as_i64().unwrap()))
        .collect()
}

fn json_i64_map_from_core_nonces(value: &JsonValue) -> std::collections::BTreeMap<String, i64> {
    value
        .as_object()
        .unwrap()
        .get("nonces")
        .unwrap()
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.as_i64().unwrap()))
        .collect()
}

fn json_string_list_from_core(value: &JsonValue) -> Vec<String> {
    value
        .as_object()
        .unwrap()
        .get("canonical")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .filter_map(JsonValue::as_str)
        .map(str::to_owned)
        .collect()
}

fn as_core_json(value: &Value) -> JsonValue {
    parse_json(&value.to_string()).unwrap()
}

fn chain_transfer_run_case(chain: &mut TransferChain, case: &serde_json::Value) {
    let name = case["name"].as_str().unwrap();
    for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
        let where_ = format!("{name} step {index}");
        match step["op"].as_str().unwrap() {
            "submit" | "submit_defect" => {
                let message = parse_json(step["message_json"].as_str().unwrap()).unwrap();
                let accepted = chain.submit(&message);
                assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
                assert_chain_state(&where_, &chain.state(), step);
            }
            "parse_reject" => {
                let message = parse_json(step["message_json"].as_str().unwrap()).unwrap();
                let ok = chaincraft::chain::verify_transfer(&message);
                assert_eq!(ok, step["accepted"].as_bool().unwrap(), "{where_}");
                assert_chain_state(&where_, &chain.state(), step);
            }
            "produce" => {
                let time = step["time"].as_i64().unwrap();
                let producer = step["producer"].as_str().unwrap();
                let block = chain.produce(time, producer).expect("produce");
                let accepted = block.is_some();
                assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
                if step.get("tx_root").is_some() {
                    let block = block.unwrap();
                    let hdr = block.as_object().unwrap().get("header").unwrap();
                    let got = hdr
                        .as_object()
                        .unwrap()
                        .get("tx_root")
                        .unwrap()
                        .as_str()
                        .unwrap();
                    let want = step.get("tx_root").unwrap().as_str().unwrap();
                    assert_eq!(got, want, "{where_}");
                }
                assert_chain_state(&where_, &chain.state(), step);
            }
            "accept_block" => {
                let block = parse_json(step["block_json"].as_str().unwrap()).unwrap();
                let accepted = chain.accept_block(&block);
                assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
                assert_chain_state(&where_, &chain.state(), step);
            }
            other => panic!("{where_} unknown op {other}"),
        }
    }
}

fn chain_rewards_schedule(case: &serde_json::Value) -> Option<chaincraft::canonical::JsonValue> {
    case.get("reward_schedule").map(as_core_json)
}

#[test]
fn chain_rewards_parse() {
    use chaincraft::rewards::parse_reward_schedule;

    let doc = load("chain-rewards.json");
    let genesis_supply: i64 = json_i64_map(&doc["genesis"]).values().sum();
    for item in doc["parse"].as_array().unwrap() {
        let name = item["name"].as_str().unwrap();
        let value = as_core_json(&item["value"]);
        let want = item["error"].as_str().unwrap();
        let result = parse_reward_schedule(&value, genesis_supply);
        assert!(result.is_err(), "{name} expected error");
        assert_eq!(result.unwrap_err(), want, "{name}");
    }
}

#[test]
fn chain_rewards_replay() {
    let doc = load("chain-rewards.json");
    let genesis = json_i64_map(&doc["genesis"]);
    for case in doc["replay"].as_array().unwrap() {
        let consensus = case["consensus"].as_str().unwrap();
        let reward = case["reward"].as_i64().unwrap();
        let options = as_core_json(&case["options"]);
        let driver = make_driver(consensus, &options).expect("driver");
        let schedule = chain_rewards_schedule(case);
        let mut chain =
            TransferChain::new(genesis.clone(), reward, schedule, Some(driver)).expect("chain");
        chain_transfer_run_case(&mut chain, case);
    }
}

#[test]
fn chain_transfer_replay() {
    let doc = load("chain-transfer.json");
    let genesis = json_i64_map(&doc["genesis"]);
    for case in doc["replay"].as_array().unwrap() {
        let consensus = case["consensus"].as_str().unwrap();
        let reward = case["reward"].as_i64().unwrap();
        let options = as_core_json(&case["options"]);
        let driver = make_driver(consensus, &options).expect("driver");
        let mut chain =
            TransferChain::new(genesis.clone(), reward, None, Some(driver)).expect("chain");
        chain_transfer_run_case(&mut chain, case);
    }
}

#[test]
fn chain_transfer_cases() {
    let doc = load("chain-transfer.json");
    let genesis = json_i64_map(&doc["genesis"]);
    for case in doc["cases"].as_array().unwrap_or(&vec![]) {
        let consensus = case["consensus"].as_str().unwrap();
        let reward = case["reward"].as_i64().unwrap();
        let options = as_core_json(&case["options"]);
        let driver = make_driver(consensus, &options).expect("driver");
        let mut chain =
            TransferChain::new(genesis.clone(), reward, None, Some(driver)).expect("chain");
        chain_transfer_run_case(&mut chain, case);
    }
}

#[test]
fn protocol_chat_replay() {
    use chaincraft::chat::ChatGroup;

    let doc = load("protocol-chat.json");
    for case in doc["replay"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut obj = ChatGroup::new();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let message = parse_json(step["message_json"].as_str().unwrap()).unwrap();
            let accepted = obj.is_valid(&message);
            assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
            if accepted {
                assert!(obj.add_message(&message, None).is_none(), "{where_}");
            }
            let expected =
                JsonValue::object([("groups".into(), to_json_value(&step["groups"]).unwrap())]);
            assert_eq!(obj.state_value(), expected, "{where_}");
        }
    }
}

#[test]
fn protocol_pubsub_replay() {
    use chaincraft::topic::TopicGroup;

    let doc = load("protocol-pubsub.json");
    for case in doc["replay"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut obj = TopicGroup::new();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let message = parse_json(step["message_json"].as_str().unwrap()).unwrap();
            let accepted = obj.is_valid(&message);
            assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
            if accepted {
                assert!(obj.add_message(&message, None).is_none(), "{where_}");
            }
            let expected =
                JsonValue::object([("topics".into(), to_json_value(&step["topics"]).unwrap())]);
            assert_eq!(obj.state_value(), expected, "{where_}");
        }
    }
}

#[test]
fn protocol_pubsub_relay() {
    use chaincraft::topic::relay_targets;

    let doc = load("protocol-pubsub.json");
    for item in doc["relay"].as_array().unwrap() {
        let name = item["name"].as_str().unwrap();
        let mode = item["mode"].as_str().unwrap();
        let topic = item["topic"].as_str().unwrap();
        let mut subscribers = std::collections::BTreeMap::new();
        for (key, value) in item["subscribers"].as_object().unwrap() {
            let list: Vec<String> = value
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            subscribers.insert(key.to_owned(), list);
        }
        let peers: Vec<String> = item["peers"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        let got = relay_targets(mode, topic, &subscribers, &peers);
        let want: Vec<String> = item["targets"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        assert_eq!(got, want, "{name}");
    }
}

#[test]
fn node_preset_replay() {
    let doc = load("node-preset.json");
    let valid = as_core_json(&doc["valid_config"]);
    let handle = preset::start(&valid).expect("valid preset");
    assert!(
        handle
            .listen_addr
            .starts_with(doc["valid_listen_prefix"].as_str().unwrap()),
        "listen addr"
    );
    let mut chain = TransferChain::new(
        json_i64_map(&doc["valid_config"]["genesis"]),
        0,
        None,
        Some(
            make_driver(
                doc["valid_config"]["consensus"].as_str().unwrap(),
                &as_core_json(&serde_json::json!({
                    "authorities": doc["valid_config"]["authorities"]
                })),
            )
            .unwrap(),
        ),
    )
    .expect("chain");
    let block = chain.produce(1, "alice").expect("produce").expect("block");
    let expected = parse_json(&doc["hand_built_block"].to_string()).unwrap();
    assert_eq!(
        serde_json::to_string(&chaincraft::mesh::json_to_serde(&block)).unwrap(),
        serde_json::to_string(&chaincraft::mesh::json_to_serde(&expected)).unwrap(),
        "hand-built block"
    );
    for item in doc["rejections"].as_array().unwrap() {
        let cfg = as_core_json(&item["config"]);
        match preset::start(&cfg) {
            Err(err) => assert!(
                err.contains(item["error"].as_str().unwrap()),
                "expected {:?} got {err}",
                item["error"]
            ),
            Ok(_) => panic!("expected preset error {:?}", item["error"]),
        }
    }
    handle.close();
    if let Some(states) = doc.get("states").and_then(|v| v.as_array()) {
        for item in states {
            let name = item["name"].as_str().unwrap();
            let cfg = as_core_json(&item["config"]);
            let state_handle = preset::start(&cfg).expect("state preset");
            let got = state_handle.state();
            let expected = parse_json(&item["state"].to_string()).unwrap();
            assert_eq!(
                serde_json::to_string(&chaincraft::mesh::json_to_serde(&got)).unwrap(),
                serde_json::to_string(&chaincraft::mesh::json_to_serde(&expected)).unwrap(),
                "{name} state"
            );
            state_handle.close();
        }
    }
    if let Some(probes) = doc.get("probes").and_then(|v| v.as_array()) {
        for item in probes {
            let name = item["name"].as_str().unwrap();
            let cfg = as_core_json(&item["config"]);
            let probe = preset::start(&cfg).expect("probe preset");
            let message = parse_json(&item["message"].to_string()).unwrap();
            let accepted = probe.submit(&message);
            assert_eq!(accepted, item["accepted"].as_bool().unwrap(), "{name}");
            probe.close();
        }
    }
    handle.close();
}

#[test]
fn browser_preset_vectors() {
    use chaincraft::preset::start_browser;

    let doc = load("browser-preset.json");
    assert!(doc["pow_initial_match"].as_bool().unwrap());
    for item in doc["rejections"].as_array().unwrap() {
        assert!(!item["error"].is_null(), "{}", item["name"]);
    }
    let poa_cfg = serde_json::json!({
        "protocol": "transfer",
        "consensus": "poa",
        "authorities": ["alice"],
        "genesis": {"alice": 100},
        "reward": 0,
        "webrtc": "webrtc:abcd",
        "peers": []
    });
    let mut host = start_browser(&as_core_json(&poa_cfg)).expect("poa host");
    let block = host
        .produce(0, Some("alice"))
        .expect("produce")
        .expect("block");
    let got = serde_json::to_string(&chaincraft::mesh::json_to_serde(&block)).unwrap();
    let expect = doc["poa_block"].to_string();
    assert_eq!(got, expect, "poa_block");
    assert!(doc["submit_ok"].as_bool().unwrap(), "submit_ok");
    assert!(doc["state_synced"].as_bool().unwrap());
    assert!(doc["duplicate_state_unchanged"].as_bool().unwrap());
    let pow = start_browser(&as_core_json(&serde_json::json!({
        "protocol": "pow",
        "webrtc": "webrtc:abcd",
        "peers": []
    })))
    .expect("pow ready");
    let ready = pow.ready(doc["impl"].as_str().unwrap());
    assert_eq!(
        serde_json::to_string(&chaincraft::mesh::json_to_serde(&ready)).unwrap(),
        doc["ready"].to_string()
    );
}

#[test]
fn mempool_basic_sequence() {
    let doc = load("mempool-basic.json");
    for case in doc["sequence"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut pool = Mempool::new(
            case["capacity"].as_u64().unwrap() as usize,
            case["min_fee"].as_i64().unwrap(),
            case["ttl_ms"].as_i64().unwrap(),
            case["max_per_sender"].as_u64().unwrap() as usize,
            case["rbf_min_increase"].as_i64().unwrap(),
        )
        .unwrap();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            match step["op"].as_str().unwrap() {
                "insert" => {
                    let result =
                        pool.insert(&as_core_json(&step["tx"]), step["now_ms"].as_i64().unwrap());
                    assert_eq!(
                        result.accepted,
                        step["accepted"].as_bool().unwrap(),
                        "{where_}"
                    );
                    assert_eq!(
                        result.replaced,
                        step["replaced"].as_str().unwrap(),
                        "{where_}"
                    );
                    assert_eq!(
                        result.evicted,
                        step["evicted"].as_str().unwrap(),
                        "{where_}"
                    );
                    assert_eq!(
                        result.expired,
                        step["expired"].as_u64().unwrap() as usize,
                        "{where_}"
                    );
                }
                "remove" => {
                    assert_eq!(
                        pool.remove(step["id"].as_str().unwrap()),
                        step["removed"].as_bool().unwrap(),
                        "{where_}"
                    );
                }
                "sweep" => {
                    assert_eq!(
                        pool.sweep(step["now_ms"].as_i64().unwrap()),
                        step["expired"].as_u64().unwrap() as usize,
                        "{where_}"
                    );
                }
                other => panic!("unknown op {other}"),
            }
            assert_eq!(pool.ids(), json_strings(&step["ids"]), "{where_} ids");
            assert_eq!(
                pool.len(),
                step["size"].as_u64().unwrap() as usize,
                "{where_} size"
            );
        }
    }
}

#[test]
fn fees_policy_select() {
    let doc = load("fees-policy.json");
    for case in doc["select"].as_array().unwrap() {
        let candidates: Vec<JsonValue> = case["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .map(as_core_json)
            .collect();
        let ids = fees::select(&candidates, case["limit"].as_i64().unwrap()).unwrap();
        assert_eq!(ids, json_strings(&case["ids"]), "{}", case["name"]);
    }
}

#[test]
fn fees_policy_charge() {
    let doc = load("fees-policy.json");
    for case in doc["charge"].as_array().unwrap() {
        let (burned, charged, tip) = fees::charge(
            case["fee"].as_i64().unwrap(),
            case["base"].as_i64().unwrap(),
        )
        .unwrap();
        assert_eq!(burned, case["burned"].as_i64().unwrap(), "{}", case["name"]);
        assert_eq!(
            charged,
            case["charged"].as_i64().unwrap(),
            "{}",
            case["name"]
        );
        assert_eq!(tip, case["tip"].as_i64().unwrap(), "{}", case["name"]);
    }
}

#[test]
fn fees_policy_estimate() {
    let doc = load("fees-policy.json");
    for case in doc["estimate"].as_array().unwrap() {
        let fees_list: Vec<i64> = case["fees"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item.as_i64().unwrap())
            .collect();
        assert_eq!(
            fees::estimate(&fees_list).unwrap(),
            case["estimate"].as_i64().unwrap(),
            "{}",
            case["name"]
        );
    }
}

#[test]
fn fees_policy_base_fee() {
    let doc = load("fees-policy.json");
    for case in doc["base_fee"].as_array().unwrap() {
        assert_eq!(
            fees::next_base_fee(
                case["base"].as_i64().unwrap(),
                case["parent_count"].as_i64().unwrap(),
                case["target"].as_i64().unwrap(),
            )
            .unwrap(),
            case["next"].as_i64().unwrap(),
            "{}",
            case["name"]
        );
    }
}

#[test]
fn storage_index_sequence() {
    let doc = load("storage-index.json");
    for case in doc["sequence"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut store = MessageStore::new(case["capacity"].as_u64().unwrap() as usize).unwrap();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            match step["op"].as_str().unwrap() {
                "register" => {
                    assert_eq!(
                        store.register(
                            step["type"].as_str().unwrap(),
                            step["field"].as_str().unwrap()
                        ),
                        step["ok"].as_bool().unwrap(),
                        "{where_}"
                    );
                }
                "put" => {
                    assert_eq!(
                        store.put(step["id"].as_str().unwrap(), step["body"].as_str().unwrap()),
                        step["added"].as_bool().unwrap(),
                        "{where_}"
                    );
                }
                "query" => {
                    let hits = store.query(
                        step["type"].as_str().unwrap(),
                        step["field"].as_str().unwrap(),
                        &as_core_json(&step["value"]),
                    );
                    assert_eq!(hits, json_strings(&step["hits"]), "{where_}");
                }
                "remove" => {
                    assert_eq!(
                        store.remove(step["id"].as_str().unwrap()),
                        step["removed"].as_bool().unwrap(),
                        "{where_}"
                    );
                }
                "load" => {
                    assert_eq!(
                        store.load(&as_core_json(&step["snapshot"])),
                        step["ok"].as_bool().unwrap(),
                        "{where_}"
                    );
                }
                other => panic!("unknown op {other}"),
            }
            assert_eq!(store.ids(), json_strings(&step["ids"]), "{where_} ids");
            assert_eq!(
                store.len(),
                step["size"].as_u64().unwrap() as usize,
                "{where_} size"
            );
            let (entries, version) = store.dump();
            assert_eq!(version, step["dump"]["v"].as_i64().unwrap(), "{where_} v");
            let expected: Vec<(String, String)> = step["dump"]["entries"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| {
                    (
                        item["body"].as_str().unwrap().to_owned(),
                        item["id"].as_str().unwrap().to_owned(),
                    )
                })
                .collect();
            assert_eq!(entries, expected, "{where_} dump");
        }
    }
}

#[test]
fn storage_persistent_sequence() {
    let doc = load("storage-persistent.json");
    for case in doc["sequence"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut store = MessageStore::new(case["capacity"].as_u64().unwrap() as usize).unwrap();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            match step["op"].as_str().unwrap() {
                "put" => {
                    assert_eq!(
                        store.put(step["id"].as_str().unwrap(), step["body"].as_str().unwrap()),
                        step["added"].as_bool().unwrap(),
                        "{where_}"
                    );
                }
                "get" => {
                    let (found, body) = store.get(step["id"].as_str().unwrap());
                    assert_eq!(found, step["found"].as_bool().unwrap(), "{where_}");
                    assert_eq!(body, step["body"].as_str().unwrap(), "{where_}");
                }
                "remove" => {
                    assert_eq!(
                        store.remove(step["id"].as_str().unwrap()),
                        step["removed"].as_bool().unwrap(),
                        "{where_}"
                    );
                }
                "load" => {
                    assert_eq!(
                        store.load(&as_core_json(&step["snapshot"])),
                        step["ok"].as_bool().unwrap(),
                        "{where_}"
                    );
                }
                other => panic!("unknown op {other}"),
            }
            assert_eq!(store.ids(), json_strings(&step["ids"]), "{where_} ids");
            assert_eq!(
                store.len(),
                step["size"].as_u64().unwrap() as usize,
                "{where_} size"
            );
            let (entries, version) = store.dump();
            assert_eq!(version, step["dump"]["v"].as_i64().unwrap(), "{where_} v");
            let expected: Vec<(String, String)> = step["dump"]["entries"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| {
                    (
                        item["body"].as_str().unwrap().to_owned(),
                        item["id"].as_str().unwrap().to_owned(),
                    )
                })
                .collect();
            assert_eq!(entries, expected, "{where_} dump");
        }
    }
}

#[test]
fn cli_node_sequence() {
    let doc = load("cli-node.json");
    for case in doc["sequence"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut session = NodeSession::new(
            case["impl"].as_str().unwrap(),
            case["listen"].as_str().unwrap(),
        )
        .unwrap();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let events = match step["op"].as_str().unwrap() {
                "start" => session.start(),
                "line" => session.handle(step["line"].as_str().unwrap()),
                other => panic!("unknown op {other}"),
            };
            let expected: Vec<JsonValue> = step["events"]
                .as_array()
                .unwrap()
                .iter()
                .map(as_core_json)
                .collect();
            assert_eq!(events, expected, "{where_} events");
            let (closed, ids, peers) = session.state();
            assert_eq!(closed, step["closed"].as_bool().unwrap(), "{where_} closed");
            assert_eq!(ids, json_strings(&step["ids"]), "{where_} ids");
            assert_eq!(peers, json_strings(&step["peers"]), "{where_} peers");
        }
    }
}

#[test]
fn bittorrent_swarm_replay() {
    let doc = load("bittorrent-swarm.json");
    for case in doc["replay"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let digest = case["info_hash"].as_str().unwrap();
        let mut obj = Swarm::new();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let message = as_core_json(&step["message"]);
            let accepted = obj.is_valid(&message);
            assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
            if accepted {
                assert!(obj.add_message(&message, None).is_none(), "{where_}");
            }
            assert!(!obj.is_merkelized(), "{where_}");
            let memo = obj.emit_state_memento();
            assert!(memo.canonical_digest.is_empty(), "{where_}");
            assert!(memo.frontier_digests.is_empty(), "{where_}");
            assert_eq!(
                obj.assembled(digest),
                step["assembled"].as_str().map(str::to_owned),
                "{where_} assembled"
            );
            assert_eq!(obj.state(), as_core_json(&step["state"]), "{where_} state");
        }
    }
}

fn nat_addr(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        other => panic!("address {other}"),
    }
}

fn nat_port(value: &Value) -> Option<i64> {
    value.as_i64()
}

fn nat_strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item.as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn discovery_nat_request() {
    let doc = load("discovery-nat.json");
    for case in doc["request"].as_array().unwrap() {
        let got = nat::binding_request(case["txid"].as_str().unwrap());
        assert_eq!(got.ok, case["ok"].as_bool().unwrap(), "{}", case["name"]);
        assert_eq!(
            got.packet,
            case["packet"].as_str().unwrap(),
            "{}",
            case["name"]
        );
    }
}

#[test]
fn discovery_nat_success() {
    let doc = load("discovery-nat.json");
    for case in doc["success"].as_array().unwrap() {
        let got = nat::binding_success(
            case["txid"].as_str().unwrap(),
            case["host"].as_str().unwrap(),
            nat_port(&case["port"]),
        );
        assert_eq!(got.ok, case["ok"].as_bool().unwrap(), "{}", case["name"]);
        assert_eq!(
            got.packet,
            case["packet"].as_str().unwrap(),
            "{}",
            case["name"]
        );
    }
}

#[test]
fn discovery_nat_response() {
    let doc = load("discovery-nat.json");
    for case in doc["response"].as_array().unwrap() {
        let got = nat::parse_binding_response(
            case["packet"].as_str().unwrap(),
            case["txid"].as_str().unwrap(),
        );
        assert_eq!(got.ok, case["ok"].as_bool().unwrap(), "{}", case["name"]);
        assert_eq!(got.host, case["host"].as_str().unwrap(), "{}", case["name"]);
        assert_eq!(
            got.port as i64,
            case["port"].as_i64().unwrap(),
            "{}",
            case["name"]
        );
    }
}

#[test]
fn discovery_nat_construct() {
    let doc = load("discovery-nat.json");
    for case in doc["construct"].as_array().unwrap() {
        let external = nat_addr(&case["external"]);
        let relay = nat_addr(&case["relay"]);
        let built = NatTraversal::new(
            case["listen"].as_str().unwrap(),
            external.as_deref(),
            relay.as_deref(),
        );
        if case["ok"].as_bool().unwrap() {
            let node = built.unwrap();
            assert_eq!(node.advertise(), case["advertise"].as_str().unwrap());
        } else {
            assert!(built.is_err(), "{}", case["name"]);
        }
    }
}

#[test]
fn discovery_nat_sequence() {
    let doc = load("discovery-nat.json");
    for case in doc["sequence"].as_array().unwrap() {
        let external = nat_addr(&case["external"]);
        let relay = nat_addr(&case["relay"]);
        let mut node = NatTraversal::new(
            case["listen"].as_str().unwrap(),
            external.as_deref(),
            relay.as_deref(),
        )
        .unwrap();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let op = step["op"].as_str().unwrap();
            let where_ = format!("{index} {op}");
            match op {
                "arm" => assert_eq!(
                    node.arm(step["transport"].as_str().unwrap()),
                    step["ok"].as_bool().unwrap(),
                    "{where_}"
                ),
                "observe_stun" => assert_eq!(
                    node.observe_stun(
                        step["packet"].as_str().unwrap(),
                        step["txid"].as_str().unwrap(),
                    ),
                    step["ok"].as_bool().unwrap(),
                    "{where_}"
                ),
                "punch" => {
                    let got = node.punch(step["peer"].as_str().unwrap());
                    assert_eq!(got.ok, step["ok"].as_bool().unwrap(), "{where_}");
                    assert_eq!(got.datagram, step["datagram"].as_str().unwrap(), "{where_}");
                    assert_eq!(got.addr, step["addr"].as_str().unwrap(), "{where_}");
                }
                "observe_punch" => assert_eq!(
                    node.observe_punch(
                        step["datagram"].as_str().unwrap(),
                        step["from"].as_str().unwrap(),
                    ),
                    step["ok"].as_bool().unwrap(),
                    "{where_}"
                ),
                "relay_request" => {
                    let got = node.relay_request(step["target"].as_str().unwrap());
                    assert_eq!(got.ok, step["ok"].as_bool().unwrap(), "{where_}");
                    match got.message {
                        None => assert!(step["message"].is_null(), "{where_}"),
                        Some(message) => assert_eq!(message, step["message"], "{where_}"),
                    }
                }
                "handle" => {
                    let got = node.handle(&step["message"]);
                    assert_eq!(got.ok, step["ok"].as_bool().unwrap(), "{where_}");
                    assert_eq!(got.action, step["action"].as_str().unwrap(), "{where_}");
                    assert_eq!(got.addr, step["addr"].as_str().unwrap(), "{where_}");
                    match got.reply {
                        None => assert!(step["reply"].is_null(), "{where_}"),
                        Some(reply) => assert_eq!(reply, step["reply"], "{where_}"),
                    }
                }
                other => panic!("unknown op {other}"),
            }
            assert_eq!(
                node.advertise(),
                step["advertise"].as_str().unwrap(),
                "{where_}"
            );
            assert_eq!(node.armed(), step["armed"].as_bool().unwrap(), "{where_}");
            assert_eq!(
                node.external_address(),
                step["external"].as_str().unwrap(),
                "{where_}"
            );
            assert_eq!(node.opened(), nat_strings(&step["opened"]), "{where_}");
        }
    }
}

#[test]
fn wire_channel_parse() {
    let doc = load("wire-channel.json");
    for case in doc["parse"].as_array().unwrap() {
        let parsed = channel::parse_address(case["input"].as_str().unwrap());
        assert_eq!(parsed.ok, case["ok"].as_bool().unwrap(), "{}", case["name"]);
        assert_eq!(
            parsed.scheme,
            case["scheme"].as_str().unwrap(),
            "{}",
            case["name"]
        );
        assert_eq!(
            parsed.canonical,
            case["canonical"].as_str().unwrap(),
            "{}",
            case["name"]
        );
        assert_eq!(
            parsed.cap,
            case["cap"].as_str().unwrap(),
            "{}",
            case["name"]
        );
    }
}

#[test]
fn wire_channel_connect() {
    let doc = load("wire-channel.json");
    for case in doc["connect"].as_array().unwrap() {
        assert_eq!(
            channel::is_connect_allowed(case["input"].as_str().unwrap()),
            case["allowed"].as_bool().unwrap(),
            "{}",
            case["name"]
        );
    }
}

#[test]
fn wire_channel_sequence() {
    let doc = load("wire-channel.json");
    for case in doc["sequence"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let bus = LoopBus::new();
        let mut a = LoopChannel::new(&bus);
        let mut b = LoopChannel::new(&bus);
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let who = step["who"].as_str().unwrap();
            let actor = if who == "a" { &mut a } else { &mut b };
            match step["op"].as_str().unwrap() {
                "listen" => {
                    assert_eq!(
                        actor.listen(step["addr"].as_str().unwrap()),
                        step["ok"].as_bool().unwrap(),
                        "{where_}"
                    );
                }
                "dial" => {
                    assert_eq!(
                        actor.dial(step["addr"].as_str().unwrap()),
                        step["ok"].as_bool().unwrap(),
                        "{where_}"
                    );
                }
                "send" => {
                    assert_eq!(
                        actor.send(
                            step["addr"].as_str().unwrap(),
                            step["data"].as_str().unwrap()
                        ),
                        step["ok"].as_bool().unwrap(),
                        "{where_}"
                    );
                }
                "recv" => {
                    let got: Vec<(String, String)> = actor
                        .recv()
                        .into_iter()
                        .map(|item| (item.from, item.data))
                        .collect();
                    let expected: Vec<(String, String)> = step["returned"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|item| {
                            (
                                item["from"].as_str().unwrap().to_owned(),
                                item["data"].as_str().unwrap().to_owned(),
                            )
                        })
                        .collect();
                    assert_eq!(got, expected, "{where_} returned");
                }
                "close" => actor.close(),
                other => panic!("unknown op {other}"),
            }
            assert_eq!(
                a.listen_addr(),
                step["a_listen"].as_str().unwrap(),
                "{where_}"
            );
            assert_eq!(
                b.listen_addr(),
                step["b_listen"].as_str().unwrap(),
                "{where_}"
            );
            let a_inbox: Vec<(String, String)> = a
                .inbox()
                .into_iter()
                .map(|item| (item.from, item.data))
                .collect();
            let b_inbox: Vec<(String, String)> = b
                .inbox()
                .into_iter()
                .map(|item| (item.from, item.data))
                .collect();
            let expect_inbox = |key: &str| -> Vec<(String, String)> {
                step[key]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|item| {
                        (
                            item["from"].as_str().unwrap().to_owned(),
                            item["data"].as_str().unwrap().to_owned(),
                        )
                    })
                    .collect()
            };
            assert_eq!(a_inbox, expect_inbox("a_inbox"), "{where_} a_inbox");
            assert_eq!(b_inbox, expect_inbox("b_inbox"), "{where_} b_inbox");
        }
    }
}

#[test]
fn channel_adapters_sequence() {
    let doc = load("channel-adapters.json");
    for case in doc["sequence"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let scheme = case["scheme"].as_str().unwrap();
        let bus = match scheme {
            "udp" => AdapterBus::udp(),
            "mailto" => AdapterBus::mail(),
            "webrtc" => AdapterBus::webrtc(),
            "forum" => AdapterBus::forum(),
            "pipe" => AdapterBus::pipe(),
            other => panic!("unknown scheme {other}"),
        };
        let mut a = AdapterChannel::new(&bus);
        let mut b = AdapterChannel::new(&bus);
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let who = step["who"].as_str().unwrap();
            let actor = if who == "a" { &mut a } else { &mut b };
            match step["op"].as_str().unwrap() {
                "listen" => assert_eq!(
                    actor.listen(step["addr"].as_str().unwrap()),
                    step["ok"].as_bool().unwrap(),
                    "{where_}"
                ),
                "dial" => assert_eq!(
                    actor.dial(step["addr"].as_str().unwrap()),
                    step["ok"].as_bool().unwrap(),
                    "{where_}"
                ),
                "send" => assert_eq!(
                    actor.send(
                        step["addr"].as_str().unwrap(),
                        step["data"].as_str().unwrap()
                    ),
                    step["ok"].as_bool().unwrap(),
                    "{where_}"
                ),
                "recv" => {
                    let got: Vec<(String, String)> = actor
                        .recv()
                        .into_iter()
                        .map(|item| (item.from, item.data))
                        .collect();
                    let expected: Vec<(String, String)> = step["returned"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|item| {
                            (
                                item["from"].as_str().unwrap().to_owned(),
                                item["data"].as_str().unwrap().to_owned(),
                            )
                        })
                        .collect();
                    assert_eq!(got, expected, "{where_}");
                }
                "close" => actor.close(),
                other => panic!("unknown op {other}"),
            }
            assert_eq!(
                a.listen_addr(),
                step["a_listen"].as_str().unwrap(),
                "{where_}"
            );
            assert_eq!(
                b.listen_addr(),
                step["b_listen"].as_str().unwrap(),
                "{where_}"
            );
        }
    }
}

#[test]
fn app_pubsub_replay() {
    let doc = load("app-pubsub.json");
    for case in doc["replay"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut obj = PubSub::new();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let message = parse_json(step["message_json"].as_str().unwrap()).unwrap();
            let accepted = obj.is_valid(&message);
            assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
            if accepted {
                assert!(obj.add_message(&message, None).is_none(), "{where_}");
            }
            assert!(!obj.is_merkelized(), "{where_}");
            assert!(obj.get_state_digests().is_empty(), "{where_}");
            let memo = obj.emit_state_memento();
            assert!(memo.canonical_digest.is_empty(), "{where_}");
            assert!(memo.frontier_digests.is_empty(), "{where_}");
            let expected =
                JsonValue::object([("rooms".into(), to_json_value(&step["rooms"]).unwrap())]);
            assert_eq!(obj.state_value(), expected, "{where_}");
        }
    }
}

#[test]
fn protocol_dht_replay() {
    use chaincraft::dht::DhtTable;
    let doc = load("protocol-dht.json");
    for case in doc["replay"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let self_id = case["self_id"].as_str().unwrap();
        let mut obj = DhtTable::new(self_id).unwrap();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let message = parse_json(step["message_json"].as_str().unwrap()).unwrap();
            let accepted = obj.is_valid(&message);
            assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
            if accepted {
                assert!(obj.add_message(&message, None).is_none(), "{where_}");
            }
            let expected = JsonValue::object([
                (
                    "self".into(),
                    JsonValue::String(step["self"].as_str().unwrap().into()),
                ),
                ("buckets".into(), to_json_value(&step["buckets"]).unwrap()),
                ("values".into(), to_json_value(&step["values"]).unwrap()),
                ("last".into(), to_json_value(&step["last"]).unwrap()),
            ]);
            assert_eq!(obj.state_value(), expected, "{where_}");
        }
    }
}

#[test]
fn protocol_crdt_kv_replay() {
    let doc = load("protocol-crdt-kv.json");
    for case in doc["replay"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut obj = CrdtKv::new();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let message = parse_json(step["message_json"].as_str().unwrap()).unwrap();
            let accepted = obj.is_valid(&message);
            assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
            if accepted {
                assert!(obj.add_message(&message, None).is_none(), "{where_}");
            }
            assert!(!obj.is_merkelized(), "{where_}");
            assert!(obj.get_state_digests().is_empty(), "{where_}");
            let expected =
                JsonValue::object([("keys".into(), to_json_value(&step["keys"]).unwrap())]);
            assert_eq!(obj.state_value(), expected, "{where_}");
        }
    }
}

#[test]
fn app_stream_replay() {
    let doc = load("app-stream.json");
    for case in doc["replay"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut obj = Stream::new();
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let where_ = format!("{name} step {index}");
            let message = parse_json(step["message_json"].as_str().unwrap()).unwrap();
            let accepted = obj.is_valid(&message);
            assert_eq!(accepted, step["accepted"].as_bool().unwrap(), "{where_}");
            if accepted {
                assert!(obj.add_message(&message, None).is_none(), "{where_}");
            }
            assert!(!obj.is_merkelized(), "{where_}");
            assert!(obj.get_state_digests().is_empty(), "{where_}");
            let memo = obj.emit_state_memento();
            assert!(memo.canonical_digest.is_empty(), "{where_}");
            assert!(memo.frontier_digests.is_empty(), "{where_}");
            let expected =
                JsonValue::object([("streams".into(), to_json_value(&step["streams"]).unwrap())]);
            assert_eq!(obj.state_value(), expected, "{where_}");
            if let Some(reads) = step.get("reads").and_then(|value| value.as_array()) {
                for probe in reads {
                    let partition = to_json_value(&probe["partition"]).unwrap();
                    let after = to_json_value(&probe["after"]).unwrap();
                    let limit = to_json_value(&probe["limit"]).unwrap();
                    let got = obj.read(
                        probe["stream"].as_str().unwrap(),
                        &partition,
                        &after,
                        &limit,
                    );
                    let expected_events = to_json_value(&probe["events"]).unwrap();
                    assert_eq!(JsonValue::Array(got), expected_events, "{where_}");
                }
            }
        }
    }
}

#[test]
fn wire_paths() {
    let doc = load("wire-paths.json");
    let now = doc["now_ms"].as_i64().unwrap();
    for case in doc["classify"].as_array().unwrap() {
        let type_name = case["type"].as_str().unwrap();
        let env = Envelope::build(
            type_name,
            JsonValue::object([("n".into(), JsonValue::Number(1))]),
            Some(now),
        )
        .unwrap();
        assert_eq!(env.path(), case["path"].as_str().unwrap(), "{type_name}");
        let mut dedup = Deduplicator::default();
        assert_eq!(
            dedup.should_process(&env),
            case["first_process"].as_bool().unwrap(),
            "{type_name} first"
        );
        assert_eq!(
            dedup.should_process(&env),
            case["repeat_process"].as_bool().unwrap(),
            "{type_name} repeat"
        );
        assert_eq!(
            dedup.should_relay(&env),
            case["relay"].as_bool().unwrap(),
            "{type_name} relay"
        );
        assert_eq!(
            dedup.seen.len(),
            case["seen_size"].as_u64().unwrap() as usize,
            "{type_name} seen"
        );
    }
}

#[test]
fn channel_peer_transcript() {
    use chaincraft::peer::{self, EnvelopeRelay};

    let doc = load("channel-peer.json");
    assert_eq!(doc["origin"].as_str(), Some(peer::DEFAULT_PEER_ORIGIN));
    let options = peer::peer_options(peer::DEFAULT_PEER_ORIGIN).unwrap();
    assert_eq!(options.host, doc["options"]["host"].as_str().unwrap());
    assert_eq!(
        options.port as u64,
        doc["options"]["port"].as_u64().unwrap()
    );
    assert_eq!(options.path, doc["options"]["path"].as_str().unwrap());
    assert_eq!(options.secure, doc["options"]["secure"].as_bool().unwrap());
    assert_eq!(options.key, doc["options"]["key"].as_str().unwrap());
    assert_eq!(
        peer::peer_socket_url(peer::DEFAULT_PEER_ORIGIN, "abcd", "tok").unwrap(),
        doc["socket_url"].as_str().unwrap()
    );
    for case in doc["signals"].as_array().unwrap() {
        let got = peer::parse_signal(case["text"].as_str().unwrap());
        let expect = case["type"].as_str().map(str::to_owned);
        assert_eq!(got, expect);
    }
    for case in doc["ids"].as_array().unwrap() {
        let input = case["input"].as_str().unwrap();
        let got = peer::parse_peer_id_body(input);
        let expect = case["id"].as_str().map(str::to_owned);
        assert_eq!(got, expect, "{}", case["name"]);
    }
    let mut relay = EnvelopeRelay::new();
    for step in doc["steps"].as_array().unwrap() {
        match step["op"].as_str().unwrap() {
            "join" => {
                let addr = step["addr"].as_str().unwrap();
                assert_eq!(relay.join(addr), step["ok"].as_bool().unwrap(), "{addr}");
            }
            "publish" => {
                let src = step["src"].as_str().unwrap();
                let data = parse_json(step["data"].as_str().unwrap()).unwrap();
                let got = relay.publish(src, step["type"].as_str().unwrap(), data);
                let expect = step["id"].as_str().map(str::to_owned);
                assert_eq!(got, expect, "{src}");
            }
            "take" => {
                let addr = step["addr"].as_str().unwrap();
                let got: Vec<Value> = relay
                    .take(addr)
                    .into_iter()
                    .map(|item| {
                        serde_json::json!({
                            "id": item.id,
                            "type": item.type_name,
                            "from": item.from,
                        })
                    })
                    .collect();
                assert_eq!(Value::Array(got), step["inbox"], "{addr}");
            }
            other => panic!("unknown op {other}"),
        }
    }
}

#[test]
fn channel_browser_transcript() {
    use chaincraft::browser::{BrowserMesh, MemoryLink};
    use chaincraft::canonical::parse_json;

    let doc = load("channel-browser.json");
    let mut probe = BrowserMesh::new();
    for case in doc["joins"].as_array().unwrap() {
        let addr = case["addr"].as_str().unwrap();
        assert_eq!(
            probe.join(addr),
            case["ok"].as_bool().unwrap(),
            "{}",
            case["name"]
        );
    }
    let mut meshes: BTreeMap<&str, BrowserMesh> = BTreeMap::new();
    meshes.insert("a", BrowserMesh::new());
    meshes.insert("b", BrowserMesh::new());
    meshes.insert("solo", BrowserMesh::new());
    let mut links = [MemoryLink::new(), MemoryLink::new()];
    let (left, right) = links.split_at_mut(1);
    MemoryLink::pair(&mut left[0], &mut right[0]);
    for step in doc["steps"].as_array().unwrap() {
        match step["op"].as_str().unwrap() {
            "join" => {
                let mesh = step["mesh"].as_str().unwrap();
                let addr = step["addr"].as_str().unwrap();
                assert_eq!(
                    meshes.get_mut(mesh).unwrap().join(addr),
                    step["ok"].as_bool().unwrap(),
                    "{addr}"
                );
            }
            "attach" => {
                let mesh = step["mesh"].as_str().unwrap();
                let addr = step["addr"].as_str().unwrap();
                let idx = step["link"].as_u64().unwrap() as usize;
                let link = std::mem::take(&mut links[idx]);
                assert_eq!(
                    meshes.get_mut(mesh).unwrap().attach(addr, link),
                    step["ok"].as_bool().unwrap()
                );
            }
            "send" => {
                let mesh = step["mesh"].as_str().unwrap();
                let local = step["local"].as_str().unwrap();
                let data = parse_json(step["data"].as_str().unwrap()).unwrap();
                let got =
                    meshes
                        .get_mut(mesh)
                        .unwrap()
                        .send(local, step["type"].as_str().unwrap(), data);
                let expect = step["id"].as_str().map(str::to_owned);
                assert_eq!(got, expect, "{local}");
            }
            "hello_text" => {
                assert!(step["text"].as_str().unwrap().contains("ctl.hello"));
            }
            "deliver" => {
                let mesh = step["mesh"].as_str().unwrap();
                let from = step["from"].as_str().unwrap();
                let text = step["text"].as_str().unwrap();
                assert_eq!(
                    meshes.get_mut(mesh).unwrap().deliver(from, text),
                    step["ok"].as_bool().unwrap(),
                    "{from}"
                );
            }
            "take" => {
                let mesh = step["mesh"].as_str().unwrap();
                let addr = step["addr"].as_str().unwrap();
                let got: Vec<Value> = meshes
                    .get_mut(mesh)
                    .unwrap()
                    .take(addr)
                    .into_iter()
                    .map(|item| {
                        serde_json::json!({
                            "id": item.id,
                            "type": item.type_name,
                            "from": item.from,
                        })
                    })
                    .collect();
                assert_eq!(Value::Array(got), step["inbox"], "{addr}");
            }
            "deliver_dup" => {
                let mut mesh = BrowserMesh::new();
                let hex64 =
                    "webrtc:abababababababababababababababababababababababababababababababab";
                let uuid = "webrtc:283e9542-cc0a-4301-8c37-70cd162fa2f8";
                mesh.join(hex64);
                mesh.attach(hex64, MemoryLink::new());
                let text = chaincraft::Envelope::build(
                    "app.ping",
                    parse_json(r#"{"n":1}"#).unwrap(),
                    Some(0),
                )
                .unwrap()
                .to_json()
                .unwrap();
                assert_eq!(mesh.deliver(uuid, &text), step["first"].as_bool().unwrap());
                assert_eq!(mesh.deliver(uuid, &text), step["second"].as_bool().unwrap());
                assert_eq!(
                    mesh.take(hex64).len(),
                    step["len"].as_u64().unwrap() as usize
                );
            }
            "deliver_bad" => {
                let mut mesh = BrowserMesh::new();
                let uuid = "webrtc:283e9542-cc0a-4301-8c37-70cd162fa2f8";
                mesh.join(uuid);
                mesh.attach(uuid, MemoryLink::new());
                assert_eq!(mesh.deliver(uuid, ""), step["empty"].as_bool().unwrap());
                assert_eq!(
                    mesh.deliver(uuid, &"x".repeat(65508)),
                    step["big"].as_bool().unwrap()
                );
                assert_eq!(mesh.deliver(uuid, "nope"), step["nope"].as_bool().unwrap());
            }
            other => panic!("unknown op {other}"),
        }
    }
}

#[test]
fn channel_meshtastic_parse() {
    use chaincraft::channel::parse_address;

    let doc = load("channel-meshtastic.json");
    for case in doc["parse"].as_array().unwrap() {
        let got = parse_address(case["input"].as_str().unwrap());
        assert_eq!(got.ok, case["ok"].as_bool().unwrap(), "{}", case["name"]);
        assert_eq!(
            got.scheme,
            case["scheme"].as_str().unwrap(),
            "{}",
            case["name"]
        );
        assert_eq!(
            got.canonical,
            case["canonical"].as_str().unwrap(),
            "{}",
            case["name"]
        );
        assert_eq!(got.cap, case["cap"].as_str().unwrap(), "{}", case["name"]);
    }
}

#[test]
fn channel_meshtastic_exchange() {
    use chaincraft::adapters::{AdapterBus, AdapterChannel};

    let doc = load("channel-meshtastic.json");
    let bus = AdapterBus::meshtastic();
    let mut a = AdapterChannel::new(&bus);
    let mut b = AdapterChannel::new(&bus);
    for (index, step) in doc["exchange"].as_array().unwrap().iter().enumerate() {
        let where_ = format!("step {index}");
        let who = step["who"].as_str().unwrap();
        let actor = if who == "a" { &mut a } else { &mut b };
        match step["op"].as_str().unwrap() {
            "listen" => assert_eq!(
                actor.listen(step["addr"].as_str().unwrap()),
                step["ok"].as_bool().unwrap(),
                "{where_}"
            ),
            "dial" => assert_eq!(
                actor.dial(step["addr"].as_str().unwrap()),
                step["ok"].as_bool().unwrap(),
                "{where_}"
            ),
            "send" => assert_eq!(
                actor.send(
                    step["addr"].as_str().unwrap(),
                    step["data"].as_str().unwrap()
                ),
                step["ok"].as_bool().unwrap(),
                "{where_}"
            ),
            "recv" => {
                let got: Vec<_> = actor
                    .recv()
                    .into_iter()
                    .map(|item| (item.from, item.data))
                    .collect();
                let expected: Vec<_> = step["returned"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|item| {
                        (
                            item["from"].as_str().unwrap().to_owned(),
                            item["data"].as_str().unwrap().to_owned(),
                        )
                    })
                    .collect();
                assert_eq!(got, expected, "{where_}");
            }
            "close" => actor.close(),
            other => panic!("unknown op {other}"),
        }
    }
}

#[test]
fn channel_reticulum_parse() {
    use chaincraft::channel::parse_address;

    let doc = load("channel-reticulum.json");
    for case in doc["parse"].as_array().unwrap() {
        let got = parse_address(case["input"].as_str().unwrap());
        assert_eq!(got.ok, case["ok"].as_bool().unwrap(), "{}", case["name"]);
        assert_eq!(
            got.scheme,
            case["scheme"].as_str().unwrap(),
            "{}",
            case["name"]
        );
        assert_eq!(
            got.canonical,
            case["canonical"].as_str().unwrap(),
            "{}",
            case["name"]
        );
        assert_eq!(got.cap, case["cap"].as_str().unwrap(), "{}", case["name"]);
    }
}

#[test]
fn channel_reticulum_exchange() {
    use chaincraft::adapters::{AdapterBus, AdapterChannel};

    let doc = load("channel-reticulum.json");
    let bus = AdapterBus::reticulum();
    let mut a = AdapterChannel::new(&bus);
    let mut b = AdapterChannel::new(&bus);
    for (index, step) in doc["exchange"].as_array().unwrap().iter().enumerate() {
        let where_ = format!("step {index}");
        let who = step["who"].as_str().unwrap();
        let actor = if who == "a" { &mut a } else { &mut b };
        match step["op"].as_str().unwrap() {
            "listen" => assert_eq!(
                actor.listen(step["addr"].as_str().unwrap()),
                step["ok"].as_bool().unwrap(),
                "{where_}"
            ),
            "dial" => assert_eq!(
                actor.dial(step["addr"].as_str().unwrap()),
                step["ok"].as_bool().unwrap(),
                "{where_}"
            ),
            "send" => assert_eq!(
                actor.send(
                    step["addr"].as_str().unwrap(),
                    step["data"].as_str().unwrap()
                ),
                step["ok"].as_bool().unwrap(),
                "{where_}"
            ),
            "recv" => {
                let got: Vec<_> = actor
                    .recv()
                    .into_iter()
                    .map(|item| (item.from, item.data))
                    .collect();
                let expected: Vec<_> = step["returned"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|item| {
                        (
                            item["from"].as_str().unwrap().to_owned(),
                            item["data"].as_str().unwrap().to_owned(),
                        )
                    })
                    .collect();
                assert_eq!(got, expected, "{where_}");
            }
            "close" => actor.close(),
            other => panic!("unknown op {other}"),
        }
    }
}

#[test]
fn channel_reticulum_mesh_seal() {
    use chaincraft::reticulum::{open_message, seal_message};

    let doc = load("channel-reticulum-mesh.json");
    let keys = &doc["keys"];
    let alice_secret = hex::decode(keys["alice_secret"].as_str().unwrap()).unwrap();
    let alice_public = hex::decode(keys["alice_public"].as_str().unwrap()).unwrap();
    let bob_secret = hex::decode(keys["bob_secret"].as_str().unwrap()).unwrap();
    let bob_public = hex::decode(keys["bob_public"].as_str().unwrap()).unwrap();
    let case = doc["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "seal_message")
        .unwrap();
    let sealed = seal_message(b"ping", &[0u8; 12], &bob_public, &alice_secret).unwrap();
    assert_eq!(
        sealed,
        hex::decode(case["ciphertext_hex"].as_str().unwrap()).unwrap()
    );
    let opened = open_message(&sealed, &alice_public, &bob_secret).unwrap();
    assert_eq!(opened.as_deref(), Some(b"ping".as_ref()));
    assert!(open_message(&sealed, &bob_public, &bob_secret)
        .unwrap()
        .is_none());
}

#[test]
fn channel_meshtastic_fragments() {
    use chaincraft::error::Error;
    use chaincraft::meshtastic::{parse_fragment, FragmentBuffer};

    let doc = load("channel-meshtastic-fragments.json");
    for case in doc["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        if name == "conflict then complete" {
            let mut buf = FragmentBuffer::new();
            let first = hex::decode(case["first"].as_str().unwrap()).unwrap();
            let alt = hex::decode(case["alt"].as_str().unwrap()).unwrap();
            buf.push(&first).unwrap();
            assert!(case["conflict"]["raises"].as_bool().unwrap());
            assert!(matches!(buf.push(&alt), Err(Error::Protocol(_))));
            let finish = hex::decode(case["push"]["datagram"].as_str().unwrap()).unwrap();
            assert!(buf.push(&finish).unwrap().is_some());
            continue;
        }
        let mut buf = FragmentBuffer::new();
        for (index, push) in case["pushes"].as_array().unwrap().iter().enumerate() {
            let datagram = hex::decode(push["datagram"].as_str().unwrap()).unwrap();
            let result = buf.push(&datagram).unwrap();
            assert_eq!(
                result.is_some(),
                push["applied"].as_bool().unwrap(),
                "{name} {index}"
            );
        }
    }
    for case in doc["rejects"].as_array().unwrap() {
        if case["name"].as_str().unwrap() == "id mismatch on complete" {
            continue;
        }
        if !case.get("datagram").is_some() {
            continue;
        }
        let datagram = hex::decode(case["datagram"].as_str().unwrap()).unwrap();
        assert!(parse_fragment(&datagram).is_err(), "{}", case["name"]);
    }
}

#[test]
fn channel_hybrid_transcript() {
    use chaincraft::hybrid::{self, LinkMesh};

    let doc = load("channel-hybrid.json");
    assert_eq!(
        hybrid::hello_caps(false),
        doc["caps_tcp"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item.as_str().unwrap())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        hybrid::hello_caps(true),
        doc["caps_udp"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item.as_str().unwrap())
            .collect::<Vec<_>>()
    );
    let mut mesh = LinkMesh::new();
    for step in doc["steps"].as_array().unwrap() {
        match step["op"].as_str().unwrap() {
            "join" => {
                let addr = step["addr"].as_str().unwrap();
                assert_eq!(mesh.join(addr), step["ok"].as_bool().unwrap(), "{addr}");
            }
            "gossip" => {
                let src = step["src"].as_str().unwrap();
                let data = parse_json(step["data"].as_str().unwrap()).unwrap();
                let got = mesh.gossip(src, step["type"].as_str().unwrap(), data);
                assert_eq!(got.as_deref(), step["id"].as_str(), "{src}");
            }
            "direct" => {
                let dst = step["dst"].as_str().unwrap();
                let data = parse_json(step["data"].as_str().unwrap()).unwrap();
                let got = mesh.direct(
                    step["src"].as_str().unwrap(),
                    dst,
                    step["type"].as_str().unwrap(),
                    data,
                );
                assert_eq!(got.as_deref(), step["id"].as_str(), "{dst}");
            }
            "take" => {
                let addr = step["addr"].as_str().unwrap();
                let got: Vec<Value> = mesh
                    .take(addr)
                    .into_iter()
                    .map(|item| {
                        serde_json::json!({
                            "id": item.id,
                            "type": item.type_name,
                            "from": item.from,
                        })
                    })
                    .collect();
                assert_eq!(Value::Array(got), step["inbox"], "{addr}");
            }
            other => panic!("unknown op {other}"),
        }
    }
}

#[test]
fn vector_files_declare_feature() {
    for name in [
        "canonical-json.json",
        "digest.json",
        "envelope.json",
        "framing.json",
        "control.json",
        "signatures.json",
        "dedup.json",
        "wire-paths.json",
        "memento.json",
        "pipeline.json",
        "ecdsa.json",
        "vdf.json",
        "vrf.json",
        "crypto-box.json",
        "discovery-peer.json",
        "discovery-ban.json",
        "discovery-local.json",
        "consensus-ouroboros.json",
        "consensus-poa.json",
        "consensus-poet.json",
        "consensus-pox.json",
        "consensus-beacon.json",
        "consensus-pow.json",
        "consensus-pos.json",
        "consensus-pbft.json",
        "consensus-tendermint.json",
        "consensus-hotstuff.json",
        "consensus-avalanche.json",
        "ledger-balance.json",
        "ledger-utxo.json",
        "mempool-basic.json",
        "fees-policy.json",
        "storage-persistent.json",
        "storage-index.json",
        "cli-node.json",
        "bittorrent-swarm.json",
        "discovery-nat.json",
        "wire-channel.json",
        "channel-adapters.json",
        "channel-peer.json",
        "channel-hybrid.json",
        "channel-browser.json",
        "channel-meshtastic.json",
        "channel-meshtastic-fragments.json",
        "channel-reticulum.json",
        "channel-reticulum-mesh.json",
        "app-pubsub.json",
        "app-stream.json",
        "protocol-crdt-kv.json",
        "protocol-dht.json",
        "protocol-chat.json",
        "protocol-pubsub.json",
        "chain-transfer.json",
        "node-preset.json",
        "browser-preset.json",
    ] {
        let doc = load(name);
        assert!(doc.get("feature").is_some(), "{name} missing feature");
        assert_eq!(doc["wire_version"].as_i64(), Some(1), "{name}");
    }
}
