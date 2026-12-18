//! Automatic preset ticks — SPEC/features/node-preset.md § block_time_ms.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::canonical::{parse_json, payload_digest, JsonValue};
use crate::consensus_poa::proposer_for as poa_proposer_for;
use crate::consensus_pos::{default_validators, proposer_for as pos_proposer_for, DEFAULT_SEED};
use crate::consensus_pow::{block_id as pow_block_id, meets_work};

const PBFT_ROUND_STEPS: [(&str, &str); 7] = [
    ("pre-prepare", "r0"),
    ("prepare", "r0"),
    ("prepare", "r1"),
    ("prepare", "r2"),
    ("commit", "r0"),
    ("commit", "r1"),
    ("commit", "r2"),
];

fn beacon_pulses() -> Vec<JsonValue> {
    vec![
        parse_json(r#"{"consensus":"beacon","height":0,"output":"3accb300379f9878f003b44970f06547837d3b31479eb9f3e668e6a6192aa52c","pk":"02f9308a019258c31049344f85f89d5229b531c845836f99b08601f113bce036f9","previous":"0000000000000000000000000000000000000000000000000000000000000000","proof":"6435f4c6e9937a6be125861ae81d8da258659ee92e85a8483dda0eb2e304aa116ea2ab2c3b4a024408231aa14e18d97ddb4182a335ee2273e10e4ae065ccd61d"}"#).expect("beacon vector"),
        parse_json(r#"{"consensus":"beacon","height":1,"output":"c7a65d01e4bc67de0e9b90f36f559da569037a00dfa8a053914aeb3a85005014","pk":"032c8c31fc9f990c6b55e3865a184a4ce50e09481f2eaeb3e60ec1cea13a6ae645","previous":"3accb300379f9878f003b44970f06547837d3b31479eb9f3e668e6a6192aa52c","proof":"348b2925573bda3065c39199e97483ccd1675aed827eabed30ee27589a9e93b13c2ea3be935c53e1b03d46a1d76baddd7b0f57c3436ffee07c06832f5af03ee2"}"#).expect("beacon vector"),
    ]
}

fn ouro_blocks() -> Vec<JsonValue> {
    vec![
        parse_json(r#"{"consensus":"ouroboros","leader":"alice","output":"2887def627e432ef70dd01740cb622d4defeec4cba8565bd7fa486e74b4f30e5","parent":"","payload":"one","pk":"02f9308a019258c31049344f85f89d5229b531c845836f99b08601f113bce036f9","proof":"9a0785017bbe1d24c2b92985abba7ee1c2ac41f36aab918876dcc3a90732c74d5a3001e5b4c0313536cc07714b5bbc72a628a0a6e1118de31e06f3e790996784","slot":1}"#).expect("ouro vector"),
        parse_json(r#"{"consensus":"ouroboros","leader":"alice","output":"8fc770d30a2ea18ed205174d86fb36c4856b8d2ee3b2f2547684178f1fae7a52","parent":"0451901b26bee78dad916f545b817b176a6633c8f48c99e81be7b42e5f0325ba","payload":"two","pk":"02f9308a019258c31049344f85f89d5229b531c845836f99b08601f113bce036f9","proof":"6e98757c8d5792e975bd1688592432d649ea8e1d8a82de53750e3fe95856b16d371a753e174fc5d43df71f15309e99e65c21a5356395978388b47bd6564f7cf9","slot":2}"#).expect("ouro vector"),
    ]
}

fn poet_tickets() -> Vec<JsonValue> {
    vec![
        JsonValue::object([
            ("author".into(), JsonValue::String("alice".into())),
            ("consensus".into(), JsonValue::String("poet".into())),
            ("payload".into(), JsonValue::String("one".into())),
            (
                "proof".into(),
                JsonValue::String(
                    "6ff6800f0397aee1c8406dfd6d12ddb502af5335ef18052e18ab3d71438f3a1a".into(),
                ),
            ),
            ("wait".into(), JsonValue::Number(2)),
        ]),
        JsonValue::object([
            ("author".into(), JsonValue::String("bob".into())),
            ("consensus".into(), JsonValue::String("poet".into())),
            ("payload".into(), JsonValue::String("two".into())),
            (
                "proof".into(),
                JsonValue::String(
                    "6a0977045afb8f07bb35a868de75122052e6e8cb77e0ca2ea4d7a9d4081a9588".into(),
                ),
            ),
            ("wait".into(), JsonValue::Number(1)),
        ]),
    ]
}

pub struct PresetAutoContext {
    pub poet_idx: usize,
    pub beacon_idx: usize,
    pub ouro_idx: usize,
    pub crdt_n: i64,
    pub pub_n: i64,
    pub ava_init: bool,
    pub ava_flip: bool,
    pub pbft_seq: i64,
    pub pbft_value: String,
    pub pbft_digest: String,
    pub pbft_queue: Vec<(String, String)>,
    pub transfer_time: i64,
    pub actor: String,
}

impl PresetAutoContext {
    pub fn new(actor: &str) -> Self {
        Self {
            poet_idx: 0,
            beacon_idx: 0,
            ouro_idx: 0,
            crdt_n: 0,
            pub_n: 0,
            ava_init: false,
            ava_flip: false,
            pbft_seq: 0,
            pbft_value: String::new(),
            pbft_digest: String::new(),
            pbft_queue: Vec::new(),
            transfer_time: 0,
            actor: actor.to_owned(),
        }
    }
}

pub fn parse_block_time_ms(config: &BTreeMap<String, JsonValue>) -> Result<Option<i64>, String> {
    match config.get("block_time_ms") {
        None => Ok(None),
        Some(raw) => {
            let n = raw
                .as_i64()
                .filter(|v| *v >= 1)
                .ok_or_else(|| "block_time_ms must be a positive integer".to_string())?;
            Ok(Some(n))
        }
    }
}

fn wire_int(value: &JsonValue) -> Option<i64> {
    value.as_i64()
}

fn authorities(config: &BTreeMap<String, JsonValue>) -> Vec<String> {
    config
        .get("authorities")
        .and_then(JsonValue::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(JsonValue::as_str)
                .map(str::to_owned)
                .collect()
        })
        .filter(|v: &Vec<String>| !v.is_empty())
        .unwrap_or_else(|| vec!["alice".into(), "bob".into()])
}

fn pow_difficulty(config: &BTreeMap<String, JsonValue>) -> i64 {
    config.get("difficulty").and_then(wire_int).unwrap_or(2)
}

fn ensure_pbft(ctx: &mut PresetAutoContext, st: &JsonValue) {
    let sequence = st
        .as_object()
        .and_then(|o| o.get("sequence"))
        .and_then(JsonValue::as_i64)
        .unwrap_or(1);
    if ctx.pbft_seq != sequence || ctx.pbft_queue.is_empty() {
        ctx.pbft_seq = sequence;
        ctx.pbft_value = format!("preset-auto-pbft-seq-{sequence}");
        ctx.pbft_digest =
            payload_digest(&JsonValue::String(ctx.pbft_value.clone())).unwrap_or_default();
        ctx.pbft_queue = PBFT_ROUND_STEPS
            .iter()
            .map(|(p, r)| (p.to_string(), r.to_string()))
            .collect();
    }
}

fn mine_pow(st: &JsonValue, miner: &str, difficulty: i64) -> Option<JsonValue> {
    let obj = st.as_object()?;
    let parent = obj.get("tip").and_then(JsonValue::as_str).unwrap_or("");
    let height = obj.get("height").and_then(JsonValue::as_i64).unwrap_or(0) + 1;
    let payload = format!("auto {height}");
    for nonce in 0..5_000_000 {
        let id = pow_block_id(height, miner, nonce, parent, &payload);
        if meets_work(&id, difficulty as u32) {
            return Some(JsonValue::object([
                ("consensus".into(), JsonValue::String("pow".into())),
                ("height".into(), JsonValue::Number(height)),
                ("miner".into(), JsonValue::String(miner.into())),
                ("nonce".into(), JsonValue::Number(nonce)),
                ("parent".into(), JsonValue::String(parent.into())),
                ("payload".into(), JsonValue::String(payload)),
            ]));
        }
    }
    None
}

#[allow(clippy::type_complexity)]
pub fn advance_preset_auto(
    config: &BTreeMap<String, JsonValue>,
    ctx: &mut PresetAutoContext,
    state: &JsonValue,
    submit: &mut dyn FnMut(&JsonValue) -> bool,
    produce: &mut Option<&mut dyn FnMut(i64, Option<&str>) -> Option<JsonValue>>,
) -> bool {
    let protocol = match config.get("protocol").and_then(JsonValue::as_str) {
        Some(p) => p,
        None => return false,
    };
    let st = state;

    if protocol == "transfer" {
        let prod = match produce {
            Some(p) => p,
            None => return false,
        };
        ctx.transfer_time += 1;
        return prod(ctx.transfer_time, Some(&ctx.actor)).is_some();
    }

    let st_map = st.as_object();

    if protocol == "pow" {
        let Some(msg) = mine_pow(st, &ctx.actor, pow_difficulty(config)) else {
            return false;
        };
        return submit(&msg);
    }

    if protocol == "poa" {
        let height = st_map
            .and_then(|o| o.get("height"))
            .and_then(JsonValue::as_i64)
            .unwrap_or(0)
            + 1;
        let parent = st_map
            .and_then(|o| o.get("tip"))
            .and_then(JsonValue::as_str)
            .unwrap_or("");
        let auths = authorities(config);
        let proposer = poa_proposer_for(height, &auths).to_owned();
        let payload = format!("auto {height}");
        return submit(&JsonValue::object([
            ("consensus".into(), JsonValue::String("poa".into())),
            ("height".into(), JsonValue::Number(height)),
            ("parent".into(), JsonValue::String(parent.into())),
            ("payload".into(), JsonValue::String(payload)),
            ("proposer".into(), JsonValue::String(proposer)),
        ]));
    }

    if protocol == "pos" {
        let slot = st_map
            .and_then(|o| o.get("slot"))
            .and_then(JsonValue::as_i64)
            .unwrap_or(0)
            + 1;
        let payload = format!("auto slot {slot}");
        for proposer in ["alice", "bob", "carol"] {
            let validators = default_validators();
            let want = pos_proposer_for(slot, DEFAULT_SEED, &validators);
            if proposer != want {
                continue;
            }
            let msg = JsonValue::object([
                ("consensus".into(), JsonValue::String("pos".into())),
                ("slot".into(), JsonValue::Number(slot)),
                ("proposer".into(), JsonValue::String(proposer.into())),
                ("payload".into(), JsonValue::String(payload.clone())),
            ]);
            if submit(&msg) {
                return true;
            }
        }
        return false;
    }

    if protocol == "pbft" {
        ensure_pbft(ctx, st);
        let Some((phase, replica)) = ctx.pbft_queue.first().cloned() else {
            return false;
        };
        ctx.pbft_queue.remove(0);
        let view = st_map
            .and_then(|o| o.get("view"))
            .and_then(JsonValue::as_i64)
            .unwrap_or(0);
        let mut msg = BTreeMap::from([
            ("consensus".into(), JsonValue::String("pbft".into())),
            ("phase".into(), JsonValue::String(phase.clone())),
            ("view".into(), JsonValue::Number(view)),
            ("sequence".into(), JsonValue::Number(ctx.pbft_seq)),
            ("digest".into(), JsonValue::String(ctx.pbft_digest.clone())),
            ("replica".into(), JsonValue::String(replica)),
        ]);
        if phase == "pre-prepare" {
            msg.insert("value".into(), JsonValue::String(ctx.pbft_value.clone()));
        }
        return submit(&JsonValue::Object(msg));
    }

    if protocol == "poet" {
        let tickets = poet_tickets();
        let t = tickets[ctx.poet_idx % tickets.len()].clone();
        ctx.poet_idx += 1;
        return submit(&t);
    }

    if protocol == "avalanche" {
        if !ctx.ava_init {
            ctx.ava_init = true;
            return submit(&JsonValue::object([
                ("consensus".into(), JsonValue::String("avalanche".into())),
                ("op".into(), JsonValue::String("init".into())),
                ("color".into(), JsonValue::String("blue".into())),
            ]));
        }
        let votes = if ctx.ava_flip {
            vec![
                JsonValue::String("blue".into()),
                JsonValue::String("red".into()),
            ]
        } else {
            vec![
                JsonValue::String("blue".into()),
                JsonValue::String("blue".into()),
            ]
        };
        ctx.ava_flip = !ctx.ava_flip;
        return submit(&JsonValue::object([
            ("consensus".into(), JsonValue::String("avalanche".into())),
            ("op".into(), JsonValue::String("round".into())),
            ("votes".into(), JsonValue::Array(votes)),
        ]));
    }

    if protocol == "beacon" {
        let pulses = beacon_pulses();
        let pulse = pulses[ctx.beacon_idx % pulses.len()].clone();
        ctx.beacon_idx += 1;
        return submit(&pulse);
    }

    if protocol == "pox" {
        let block_height = st_map
            .and_then(|o| o.get("open_height"))
            .and_then(JsonValue::as_i64)
            .unwrap_or(1);
        return submit(&JsonValue::object([
            ("consensus".into(), JsonValue::String("pox".into())),
            ("kind".into(), JsonValue::String("bid".into())),
            ("miner".into(), JsonValue::String("alice".into())),
            ("block_height".into(), JsonValue::Number(block_height)),
            ("btc_out".into(), JsonValue::Number(7)),
        ]));
    }

    if protocol == "ouroboros" {
        let blocks = ouro_blocks();
        let block = blocks[ctx.ouro_idx % blocks.len()].clone();
        ctx.ouro_idx += 1;
        return submit(&block);
    }

    if protocol == "crdt" {
        ctx.crdt_n += 1;
        return submit(&JsonValue::object([
            ("app".into(), JsonValue::String("crdt".into())),
            ("op".into(), JsonValue::String("set".into())),
            ("key".into(), JsonValue::String("note".into())),
            ("writer".into(), JsonValue::String(ctx.actor.clone())),
            ("ts".into(), JsonValue::Number(ctx.crdt_n)),
            (
                "value".into(),
                JsonValue::String(format!("auto {}", ctx.crdt_n)),
            ),
        ]));
    }

    if protocol == "pubsub" {
        ctx.pub_n += 1;
        let _ = submit(&JsonValue::object([
            ("app".into(), JsonValue::String("pubsub".into())),
            ("op".into(), JsonValue::String("subscribe".into())),
            ("room".into(), JsonValue::String("playground".into())),
            ("author".into(), JsonValue::String(ctx.actor.clone())),
        ]));
        return submit(&JsonValue::object([
            ("app".into(), JsonValue::String("pubsub".into())),
            ("op".into(), JsonValue::String("publish".into())),
            ("room".into(), JsonValue::String("playground".into())),
            ("author".into(), JsonValue::String(ctx.actor.clone())),
            (
                "text".into(),
                JsonValue::String(format!("auto {}", ctx.pub_n)),
            ),
            ("seq".into(), JsonValue::Number(ctx.pub_n)),
        ]));
    }

    if protocol == "balance" {
        let nonce = st_map
            .and_then(|o| o.get("nonces"))
            .and_then(JsonValue::as_object)
            .and_then(|n| n.get("alice"))
            .and_then(JsonValue::as_i64)
            .unwrap_or(0);
        return submit(&JsonValue::object([
            ("ledger".into(), JsonValue::String("balance".into())),
            ("sender".into(), JsonValue::String("alice".into())),
            ("recipient".into(), JsonValue::String("bob".into())),
            ("amount".into(), JsonValue::Number(1)),
            ("fee".into(), JsonValue::Number(0)),
            ("nonce".into(), JsonValue::Number(nonce)),
        ]));
    }

    if protocol == "utxo" {
        let coin = st_map
            .and_then(|o| o.get("utxos"))
            .and_then(JsonValue::as_array)
            .and_then(|a| a.first())
            .and_then(JsonValue::as_object)
            .and_then(|u| u.get("id"))
            .and_then(JsonValue::as_str)
            .unwrap_or("genesis:alice");
        return submit(&JsonValue::object([
            ("ledger".into(), JsonValue::String("utxo".into())),
            ("fee".into(), JsonValue::Number(0)),
            (
                "inputs".into(),
                JsonValue::Array(vec![JsonValue::String(coin.into())]),
            ),
            (
                "outputs".into(),
                JsonValue::Array(vec![
                    JsonValue::object([
                        ("owner".into(), JsonValue::String("bob".into())),
                        ("value".into(), JsonValue::Number(1)),
                    ]),
                    JsonValue::object([
                        ("owner".into(), JsonValue::String("alice".into())),
                        ("value".into(), JsonValue::Number(49)),
                    ]),
                ]),
            ),
        ]));
    }

    false
}

pub struct PresetAutoProducer {
    paused: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    block_time_ms: Arc<Mutex<Option<i64>>>,
    handle: Option<JoinHandle<()>>,
}

impl PresetAutoProducer {
    pub fn spawn(tick: Arc<Mutex<dyn FnMut() + Send>>, block_time_ms: i64) -> Self {
        let paused = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let block_ms = Arc::new(Mutex::new(Some(block_time_ms)));
        let paused_t = paused.clone();
        let stop_t = stop.clone();
        let block_t = block_ms.clone();
        let tick_t = tick;
        let handle = thread::spawn(move || {
            while !stop_t.load(Ordering::SeqCst) {
                let ms = *block_t.lock().expect("lock");
                if let Some(interval) = ms {
                    if !paused_t.load(Ordering::SeqCst) {
                        if let Ok(mut f) = tick_t.lock() {
                            f();
                        }
                    }
                    thread::sleep(Duration::from_millis(interval as u64));
                } else {
                    break;
                }
            }
        });
        Self {
            paused,
            stop,
            block_time_ms: block_ms,
            handle: Some(handle),
        }
    }

    pub fn pause_auto_produce(&self) {
        self.paused.store(true, Ordering::SeqCst);
    }

    pub fn resume_auto_produce(&self) {
        self.paused.store(false, Ordering::SeqCst);
    }

    pub fn is_auto_produce_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    pub fn set_block_time_ms(&self, ms: i64) -> Result<(), String> {
        if ms < 1 {
            return Err("block_time_ms must be a positive integer".into());
        }
        *self.block_time_ms.lock().expect("lock") = Some(ms);
        Ok(())
    }

    pub fn block_time_ms(&self) -> Option<i64> {
        *self.block_time_ms.lock().expect("lock")
    }

    pub fn stop_auto_produce(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        *self.block_time_ms.lock().expect("lock") = None;
    }
}

impl Drop for PresetAutoProducer {
    fn drop(&mut self) {
        self.stop_auto_produce();
    }
}
