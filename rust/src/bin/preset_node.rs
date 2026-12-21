//! JSON-lines CLI for node.preset transfer mesh (mixed-runtime interop).

use std::fs;
use std::io::BufRead;
use std::path::PathBuf;

use chaincraft::canonical::JsonValue;
use chaincraft::mesh::{emit, json_to_serde, to_json_value};
use chaincraft::preset;
use serde_json::{json, Value};

const MAX_STDIN_LINE: usize = 1_048_576;

fn main() {
    let path: PathBuf = std::env::args()
        .nth(1)
        .expect("usage: chaincraft-preset-node CONFIG.json")
        .into();
    let text = fs::read_to_string(&path).expect("read config");
    let raw: Value = serde_json::from_str(&text).expect("parse config");
    let config = to_json_value(&raw).expect("config");
    let handle = preset::start(&config).expect("preset start");
    let listen_addr = handle.listen_addr.clone();
    emit(json!({
        "event": "ready",
        "addr": listen_addr,
        "impl": chaincraft::features::IMPL,
        "protocol": "transfer",
    }));

    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.len() > MAX_STDIN_LINE {
            emit(json!({"event":"error","message":"line too long"}));
            continue;
        }
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let cmd: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(err) => {
                emit(json!({"event":"error","message":err.to_string()}));
                continue;
            }
        };
        match cmd.get("cmd").and_then(Value::as_str) {
            Some("connect") => {
                let addr = cmd["addr"].as_str().unwrap_or("");
                match handle.connect(addr) {
                    Ok(()) => emit(json!({"event":"connected","addr":addr})),
                    Err(err) => emit(json!({"event":"error","message":err})),
                }
            }
            Some("submit") => {
                let tx_raw = cmd.get("tx").or_else(|| cmd.get("message"));
                let Ok(tx) = tx_raw
                    .map(|v| to_json_value(v))
                    .unwrap_or(Ok(JsonValue::Null))
                else {
                    emit(json!({"event":"error","message":"invalid tx"}));
                    continue;
                };
                let ok = handle.submit(&tx);
                emit(json!({"event":"submitted","ok":ok}));
            }
            Some("produce") => {
                let time_val = cmd["time"].as_i64().unwrap_or(0);
                let producer = cmd.get("producer").and_then(Value::as_str);
                match handle.produce(time_val, producer) {
                    Ok(block) => {
                        let block_val = block.as_ref().map(json_to_serde).unwrap_or(Value::Null);
                        emit(json!({"event":"produced","block":block_val}));
                    }
                    Err(err) => emit(json!({"event":"error","message":err})),
                }
            }
            Some("state") => {
                let st = handle.state();
                emit(json!({"event":"state","state":json_to_serde(&st)}));
            }
            Some("quit") => break,
            other => emit(json!({"event":"error","message":format!("unknown cmd {other:?}")})),
        }
    }
    handle.close();
}
