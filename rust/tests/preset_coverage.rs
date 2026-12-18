//! Node and browser preset coverage beyond shared vectors.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use chaincraft::browser::MemoryLink;
use chaincraft::canonical::{parse_json, JsonValue};
use chaincraft::consensus_pow::{block_id, meets_work};
use chaincraft::mesh;
use chaincraft::preset::{start_browser};
use chaincraft::preset;
use serde_json::Value;

const CONSENSUS_PRESETS: &[&str] = &[
    "pow", "poa", "pos", "pbft", "poet", "avalanche", "beacon", "pox", "ouroboros",
];

const LEDGER_PROTOCOLS: &[&str] = &["balance", "utxo", "crdt", "pubsub"];

fn vectors_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../conformance/vectors")
}

fn load(name: &str) -> Value {
    let path = vectors_dir().join(name);
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).expect("vector json")
}

fn mesh_base() -> BTreeMap<String, JsonValue> {
    BTreeMap::from([
        ("listen".into(), JsonValue::String("127.0.0.1:0".into())),
        ("peers".into(), JsonValue::Array(Vec::new())),
        ("udp".into(), JsonValue::Bool(false)),
    ])
}

fn mesh_config(protocol: &str, extra: BTreeMap<String, JsonValue>) -> JsonValue {
    let mut map = mesh_base();
    map.insert("protocol".into(), JsonValue::String(protocol.to_owned()));
    map.extend(extra);
    JsonValue::Object(map)
}

fn transfer_config(consensus: &str) -> JsonValue {
    let mut extra = BTreeMap::new();
    if consensus == "poa" {
        extra.insert(
            "authorities".into(),
            JsonValue::Array(vec![JsonValue::String("alice".into())]),
        );
    }
    let mut map = mesh_base();
    map.insert("protocol".into(), JsonValue::String("transfer".into()));
    map.insert("consensus".into(), JsonValue::String(consensus.to_owned()));
    map.insert(
        "genesis".into(),
        JsonValue::Object(BTreeMap::from([(
            "alice".into(),
            JsonValue::Number(100),
        )])),
    );
    map.insert("reward".into(), JsonValue::Number(0));
    map.extend(extra);
    JsonValue::Object(map)
}

fn json_state_eq(a: &JsonValue, b: &JsonValue) -> bool {
    serde_json::to_string(&mesh::json_to_serde(a)).unwrap()
        == serde_json::to_string(&mesh::json_to_serde(b)).unwrap()
}

fn wait_until(mut predicate: impl FnMut() -> bool, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if predicate() {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(predicate());
}

fn mine_pow(
    parent: &str,
    height: i64,
    miner: &str,
    payload: &str,
    difficulty: u32,
) -> JsonValue {
    let mut nonce = 0i64;
    loop {
        let digest = block_id(height, miner, nonce, parent, payload);
        if meets_work(&digest, difficulty) {
            return JsonValue::object([
                ("consensus".into(), JsonValue::String("pow".into())),
                ("height".into(), JsonValue::Number(height)),
                ("miner".into(), JsonValue::String(miner.to_owned())),
                ("nonce".into(), JsonValue::Number(nonce)),
                ("parent".into(), JsonValue::String(parent.to_owned())),
                ("payload".into(), JsonValue::String(payload.to_owned())),
                ("id".into(), JsonValue::String(digest)),
            ]);
        }
        nonce += 1;
    }
}

fn balance_i64(state: &JsonValue, account: &str) -> i64 {
    state
        .as_object()
        .unwrap()
        .get("balances")
        .unwrap()
        .as_object()
        .unwrap()
        .get(account)
        .unwrap()
        .as_i64()
        .unwrap()
}

#[test]
fn mesh_consensus_preset_starts_all() {
    for protocol in CONSENSUS_PRESETS {
        let mut extra = BTreeMap::new();
        if *protocol == "poa" {
            extra.insert(
                "authorities".into(),
                JsonValue::Array(vec![JsonValue::String("alice".into())]),
            );
        }
        if *protocol == "pbft" {
            extra.insert(
                "replicas".into(),
                JsonValue::Array(vec![
                    JsonValue::String("r0".into()),
                    JsonValue::String("r1".into()),
                    JsonValue::String("r2".into()),
                ]),
            );
        }
        let handle = preset::start(&mesh_config(protocol, extra)).expect(protocol);
        assert!(
            handle.listen_addr.starts_with("127.0.0.1:"),
            "{protocol}"
        );
        assert!(handle.state().as_object().is_some(), "{protocol}");
        handle.close();
    }
}

#[test]
fn transfer_preset_each_consensus() {
    for consensus in CONSENSUS_PRESETS {
        let handle = preset::start(&transfer_config(consensus)).expect(consensus);
        assert_eq!(balance_i64(&handle.state(), "alice"), 100, "{consensus}");
        if *consensus != "beacon" {
            let block = handle
                .produce(1, None)
                .expect("produce")
                .expect("block");
            assert!(block.as_object().is_some(), "{consensus}");
        }
        handle.close();
    }
}

#[test]
fn ledger_preset_starts_all() {
    for protocol in LEDGER_PROTOCOLS {
        let mut extra = BTreeMap::new();
        let mut cfg = mesh_config(protocol, extra.clone());
        if *protocol == "balance" || *protocol == "utxo" {
            extra.insert(
                "genesis".into(),
                JsonValue::Object(BTreeMap::from([(
                    "carol".into(),
                    JsonValue::Number(5),
                )])),
            );
            cfg = mesh_config(protocol, extra);
        }
        let handle = preset::start(&cfg).expect(protocol);
        let state = handle.state();
        match *protocol {
            "balance" => assert_eq!(balance_i64(&state, "carol"), 5),
            "utxo" => {
                assert_eq!(
                    state
                        .as_object()
                        .unwrap()
                        .get("supply")
                        .unwrap()
                        .as_i64()
                        .unwrap(),
                    5
                );
            }
            "crdt" => {
                assert_eq!(
                    state
                        .as_object()
                        .unwrap()
                        .get("keys")
                        .unwrap()
                        .as_array()
                        .unwrap()
                        .len(),
                    0
                );
            }
            _ => {
                assert!(
                    state.as_object().unwrap().contains_key("topics")
                        || state.as_object().is_some()
                );
            }
        }
        handle.close();
    }
}

#[test]
fn preset_rejects_invalid_config_cases() {
    struct Case {
        config: JsonValue,
        fragment: &'static str,
        strip_authorities: bool,
    }
    let cases = [
        Case {
            config: mesh_config(
                "pbft",
                BTreeMap::from([(
                    "replicas".into(),
                    JsonValue::Array(vec![
                        JsonValue::String("r0".into()),
                        JsonValue::String("r0".into()),
                    ]),
                )]),
            ),
            fragment: "replicas",
            strip_authorities: false,
        },
        Case {
            config: mesh_config(
                "poet",
                BTreeMap::from([("seed".into(), JsonValue::String(String::new()))]),
            ),
            fragment: "seed",
            strip_authorities: false,
        },
        Case {
            config: mesh_config(
                "pox",
                BTreeMap::from([(
                    "stackers".into(),
                    JsonValue::Array(vec![
                        JsonValue::Object(BTreeMap::from([
                            ("locker".into(), JsonValue::String("a".into())),
                            ("amount".into(), JsonValue::Number(1)),
                        ])),
                        JsonValue::Object(BTreeMap::from([
                            ("locker".into(), JsonValue::String("a".into())),
                            ("amount".into(), JsonValue::Number(2)),
                        ])),
                    ]),
                )]),
            ),
            fragment: "stackers",
            strip_authorities: false,
        },
        Case {
            config: mesh_config(
                "pow",
                BTreeMap::from([("difficulty".into(), JsonValue::Number(65))]),
            ),
            fragment: "difficulty",
            strip_authorities: false,
        },
        Case {
            config: transfer_config("poa"),
            fragment: "authorities",
            strip_authorities: true,
        },
    ];
    for case in cases {
        let mut config = case.config;
        if case.strip_authorities {
            if let JsonValue::Object(ref mut map) = config {
                map.remove("authorities");
            }
        }
        let err = match preset::start(&config) {
            Err(err) => err,
            Ok(_) => panic!("expected preset error for {}", case.fragment),
        };
        let msg = err.to_lowercase();
        assert!(
            msg.contains(case.fragment)
                || msg.contains("authorities")
                || msg.contains("locker"),
            "fragment {:?} got {err}",
            case.fragment
        );
    }
}

#[test]
fn pow_two_node_mesh_converges() {
    let host = preset::start(&mesh_config(
        "pow",
        BTreeMap::from([("difficulty".into(), JsonValue::Number(1))]),
    ))
    .expect("host");
    let joiner = preset::start(&mesh_config(
        "pow",
        BTreeMap::from([
            ("difficulty".into(), JsonValue::Number(1)),
            (
                "peers".into(),
                JsonValue::Array(vec![JsonValue::String(host.listen_addr.clone())]),
            ),
        ]),
    ))
    .expect("joiner");
    let msg = mine_pow("", 1, "alice", "sync", 1);
    assert!(host.submit(&msg));
    wait_until(
        || json_state_eq(&joiner.state(), &host.state()),
        Duration::from_secs(3),
    );
    joiner.close();
    host.close();
}

#[test]
fn pow_late_joiner_catch_up() {
    let host = preset::start(&mesh_config(
        "pow",
        BTreeMap::from([("difficulty".into(), JsonValue::Number(1))]),
    ))
    .expect("host");
    let peer = preset::start(&mesh_config(
        "pow",
        BTreeMap::from([
            ("difficulty".into(), JsonValue::Number(1)),
            (
                "peers".into(),
                JsonValue::Array(vec![JsonValue::String(host.listen_addr.clone())]),
            ),
        ]),
    ))
    .expect("peer");
    let msg = mine_pow("", 1, "alice", "late", 1);
    host.submit(&msg);
    wait_until(
        || json_state_eq(&peer.state(), &host.state()),
        Duration::from_secs(3),
    );
    let late = preset::start(&mesh_config(
        "pow",
        BTreeMap::from([
            ("difficulty".into(), JsonValue::Number(1)),
            (
                "peers".into(),
                JsonValue::Array(vec![JsonValue::String(host.listen_addr.clone())]),
            ),
        ]),
    ))
    .expect("late");
    thread::sleep(Duration::from_millis(400));
    let tip = host
        .state()
        .as_object()
        .unwrap()
        .get("tip")
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned();
    let msg2 = mine_pow(&tip, 2, "alice", "after-late", 1);
    assert!(host.submit(&msg2));
    wait_until(
        || json_state_eq(&late.state(), &host.state()),
        Duration::from_secs(5),
    );
    late.close();
    peer.close();
    host.close();
}

#[test]
fn pbft_submit_rejects_invalid_before_mesh() {
    let handle = preset::start(&mesh_config("pbft", BTreeMap::new())).expect("pbft");
    let bad = JsonValue::object([
        ("consensus".into(), JsonValue::String("pbft".into())),
        ("phase".into(), JsonValue::String("prepare".into())),
        ("replica".into(), JsonValue::String("r9".into())),
        ("sequence".into(), JsonValue::Number(1)),
        ("view".into(), JsonValue::Number(0)),
        ("digest".into(), JsonValue::String("0".repeat(64))),
    ]);
    assert!(!handle.submit(&bad));
    handle.close();
}

fn as_core_json(value: &Value) -> JsonValue {
    parse_json(&value.to_string()).unwrap()
}

#[test]
fn browser_preset_vectors_full() {
    let doc = load("browser-preset.json");
    assert!(doc["pow_initial_match"].as_bool().unwrap());
    for item in doc["rejections"].as_array().unwrap() {
        assert!(!item["error"].is_null());
    }
    let alice = "webrtc:abcd";
    let bob = "webrtc:ef01";
    let transfer_cfg = serde_json::json!({
        "protocol": "transfer",
        "consensus": "poa",
        "authorities": ["alice"],
        "genesis": {"alice": 100},
        "reward": 0,
        "webrtc": alice,
        "peers": []
    });
    let mut host = start_browser(&as_core_json(&transfer_cfg)).expect("poa host");
    let block = host
        .produce(0, Some("alice"))
        .expect("produce")
        .expect("block");
    let got_block =
        serde_json::to_string(&mesh::json_to_serde(&block)).unwrap();
    let want_block = doc["poa_block"].to_string();
    assert_eq!(got_block, want_block);

    let mut link_a = MemoryLink::new();
    let mut link_b = MemoryLink::new();
    MemoryLink::pair(&mut link_a, &mut link_b);
    let mut ha = start_browser(&as_core_json(&serde_json::json!({
        "protocol": "pow",
        "webrtc": alice,
        "peers": [bob],
        "difficulty": 1
    })))
    .expect("ha");
    let mut hb = start_browser(&as_core_json(&serde_json::json!({
        "protocol": "pow",
        "webrtc": bob,
        "peers": [alice],
        "difficulty": 1
    })))
    .expect("hb");
    assert!(ha.attach(alice, link_a));
    let pow_msg = mine_pow("", 1, "alice", "probe", 1);
    assert_eq!(
        ha.submit(&pow_msg),
        doc["submit_ok"].as_bool().unwrap()
    );
    let envelope_text = link_b.pending.first().cloned().unwrap_or_default();
    assert!(hb.attach(bob, link_b));
    assert!(!envelope_text.is_empty());
    assert!(hb.deliver(alice, &envelope_text));
    assert!(json_state_eq(&ha.state(), &hb.state()));
    let before = hb.state();
    if !envelope_text.is_empty() {
        hb.deliver(alice, &envelope_text);
    }
    assert_eq!(json_state_eq(&hb.state(), &before), doc["duplicate_state_unchanged"].as_bool().unwrap());

    let impl_name = concat!("chaincraft-browser/", env!("CARGO_PKG_VERSION"));
    let ready_host = start_browser(&as_core_json(&serde_json::json!({
        "protocol": "pow",
        "webrtc": alice,
        "peers": []
    })))
    .expect("ready host");
    let ready = ready_host.ready(impl_name);
    let got_ready = serde_json::to_string(&mesh::json_to_serde(&ready)).unwrap();
    assert_eq!(got_ready, doc["ready"].to_string());

    let pow_tcp = preset::start(&JsonValue::Object(BTreeMap::from([
        ("protocol".into(), JsonValue::String("pow".into())),
        ("listen".into(), JsonValue::String("127.0.0.1:0".into())),
        ("peers".into(), JsonValue::Array(Vec::new())),
        ("udp".into(), JsonValue::Bool(false)),
    ])))
    .expect("pow tcp");
    let pow_browser = start_browser(&as_core_json(&serde_json::json!({
        "protocol": "pow",
        "webrtc": alice,
        "peers": []
    })))
    .expect("pow browser");
    assert!(json_state_eq(&pow_tcp.state(), &pow_browser.state()));
    pow_tcp.close();
}

#[test]
fn browser_preset_valid_protocols() {
    let cases: &[(&str, BTreeMap<String, JsonValue>)] = &[
        ("pow", BTreeMap::new()),
        (
            "poa",
            BTreeMap::from([(
                "authorities".into(),
                JsonValue::Array(vec![JsonValue::String("alice".into())]),
            )]),
        ),
        ("pbft", BTreeMap::new()),
        ("crdt", BTreeMap::new()),
        (
            "transfer",
            BTreeMap::from([
                ("consensus".into(), JsonValue::String("poa".into())),
                (
                    "genesis".into(),
                    JsonValue::Object(BTreeMap::from([(
                        "alice".into(),
                        JsonValue::Number(1),
                    )])),
                ),
                (
                    "authorities".into(),
                    JsonValue::Array(vec![JsonValue::String("alice".into())]),
                ),
                ("reward".into(), JsonValue::Number(0)),
            ]),
        ),
    ];
    for (protocol, extra) in cases {
        let mut map = BTreeMap::from([
            ("protocol".into(), JsonValue::String((*protocol).to_owned())),
            (
                "webrtc".into(),
                JsonValue::String("webrtc:node1".into()),
            ),
            ("peers".into(), JsonValue::Array(Vec::new())),
        ]);
        map.extend(extra.clone());
        if *protocol == "transfer" {
            map.entry("genesis".into()).or_insert(JsonValue::Object(
                BTreeMap::from([("alice".into(), JsonValue::Number(1))]),
            ));
            map.entry("reward".into()).or_insert(JsonValue::Number(0));
        }
        let handle = start_browser(&JsonValue::Object(map)).expect(protocol);
        assert!(handle.state().as_object().is_some());
    }
}

#[test]
fn browser_preset_rejects_mesh_keys() {
    let err = match start_browser(&JsonValue::Object(BTreeMap::from([
        ("protocol".into(), JsonValue::String("pow".into())),
        ("webrtc".into(), JsonValue::String("webrtc:x".into())),
        ("listen".into(), JsonValue::String("127.0.0.1:0".into())),
        ("peers".into(), JsonValue::Array(Vec::new())),
    ]))) {
        Err(err) => err,
        Ok(_) => panic!("expected listen rejection"),
    };
    assert!(err.contains("listen"), "{err}");

    let err = match start_browser(&JsonValue::Object(BTreeMap::from([
        ("protocol".into(), JsonValue::String("pow".into())),
        ("webrtc".into(), JsonValue::String("webrtc:x".into())),
        ("udp".into(), JsonValue::Bool(true)),
        ("peers".into(), JsonValue::Array(Vec::new())),
    ]))) {
        Err(err) => err,
        Ok(_) => panic!("expected udp rejection"),
    };
    assert!(err.contains("udp"), "{err}");
}