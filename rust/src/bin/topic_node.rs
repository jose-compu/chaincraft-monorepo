//! Topic pub/sub mesh client — TopicGroup on top of the Level 0 mesh.

use std::collections::BTreeSet;
use std::io::BufRead;
use std::sync::{Arc, Mutex};

use chaincraft::canonical::{canonical_bytes, JsonValue};
use chaincraft::crypto_box;
use chaincraft::features::IMPL;
use chaincraft::mesh::{emit, json_to_serde, to_json_value, Mesh, DEFAULT_LISTEN};
use chaincraft::object::Protocol;
use chaincraft::topic::{relay_targets, TopicGroup, WIRE_TYPE};
use serde_json::{json, Value};

const MAX_STDIN_LINE: usize = 1_048_576;

fn topic_aad(peer: &str, topic: &str, seq: i64) -> Result<Vec<u8>, String> {
    let value = JsonValue::object([
        ("app".into(), JsonValue::String("topic".into())),
        ("op".into(), JsonValue::String("publish".into())),
        ("peer".into(), JsonValue::String(peer.to_owned())),
        ("seq".into(), JsonValue::Number(seq)),
        ("topic".into(), JsonValue::String(topic.to_owned())),
    ]);
    canonical_bytes(&value).map_err(|err| err.to_string())
}

struct Client {
    inner: Mutex<TopicGroup>,
    mesh: Arc<Mutex<Mesh>>,
    mode: Mutex<String>,
    peers: Mutex<BTreeSet<String>>,
}

impl Client {
    fn new(mesh: Arc<Mutex<Mesh>>) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(TopicGroup::new()),
            mesh,
            mode: Mutex::new("flood".into()),
            peers: Mutex::new(BTreeSet::new()),
        })
    }

    fn on_app(self: &Arc<Self>, type_name: &str, data: &chaincraft::JsonValue) {
        if type_name == WIRE_TYPE {
            let mut group = self.inner.lock().unwrap();
            if group.accept(data) {
                group.receive(data);
            }
        }
    }
}

fn main() {
    let listen = std::env::args()
        .nth(1)
        .unwrap_or_else(|| DEFAULT_LISTEN.to_string());
    let mesh = Mesh::bind(&listen).expect("bind");
    let client = Client::new(Arc::clone(&mesh));
    {
        let client_for_app = Arc::clone(&client);
        mesh.lock()
            .unwrap()
            .set_on_app(Arc::new(move |type_name, data| {
                client_for_app.on_app(type_name, data);
            }));
    }
    let listen_addr = mesh.lock().unwrap().listen_addr().to_string();
    emit(json!({"event":"ready","addr":listen_addr,"impl":IMPL}));

    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.len() > MAX_STDIN_LINE {
            emit(json!({"event":"error","message":"line too long"}));
            continue;
        }
        let line = line.trim().to_string();
        if line.is_empty() {
            continue;
        }
        let cmd: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(err) => {
                emit(json!({"event":"error","message":err.to_string()}));
                continue;
            }
        };
        match cmd.get("cmd").and_then(Value::as_str) {
            Some("connect") => {
                let addr = cmd["addr"].as_str().unwrap_or("");
                match Mesh::connect(&mesh, addr) {
                    Ok(()) => emit(json!({"event":"connected","addr":addr})),
                    Err(err) => emit(json!({"event":"error","message":err})),
                }
            }
            Some("send") => {
                let type_name = cmd["type"].as_str().unwrap_or("app.interop");
                match to_json_value(&cmd["data"]) {
                    Ok(data) => match Mesh::broadcast(&mesh, type_name, data) {
                        Ok(id) => emit(json!({"event":"sent","id":id})),
                        Err(err) => emit(json!({"event":"error","message":err})),
                    },
                    Err(err) => emit(json!({"event":"error","message":err})),
                }
            }
            Some("ids") => {
                let ids = mesh.lock().unwrap().ids();
                emit(json!({"event":"ids","ids":ids}));
            }
            Some("mode") => {
                let mode = cmd["mode"].as_str().unwrap_or("");
                if mode != "flood" && mode != "scoped" {
                    emit(json!({"event":"error","message":"mode must be flood or scoped"}));
                    continue;
                }
                *client.mode.lock().unwrap() = mode.to_owned();
                emit(json!({"event":"topic.mode","mode":mode}));
            }
            Some("peer_add") => {
                let peer = cmd["peer"].as_str().unwrap_or("").to_owned();
                client.peers.lock().unwrap().insert(peer.clone());
                emit(json!({"event":"topic.peer","peer":peer}));
            }
            Some("relay") => {
                let topic = cmd["topic"].as_str().unwrap_or("");
                let peers: Vec<String> =
                    if let Some(arr) = cmd.get("peers").and_then(Value::as_array) {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    } else {
                        client.peers.lock().unwrap().iter().cloned().collect()
                    };
                let mode = client.mode.lock().unwrap().clone();
                let subs = client.inner.lock().unwrap().subscriber_map();
                let targets = relay_targets(&mode, topic, &subs, &peers);
                emit(json!({"event":"topic.relay","targets":targets}));
            }
            Some("open") => match topic_open(&cmd) {
                Ok(event) => emit(event),
                Err(err) => emit(json!({"event":"error","message":err})),
            },
            Some("subscribe") | Some("unsubscribe") | Some("publish") => {
                match topic_command(&client, &cmd) {
                    Ok(event) => emit(event),
                    Err(err) => emit(json!({"event":"error","message":err})),
                }
            }
            Some("state") => {
                let state = client.inner.lock().unwrap().state_value();
                emit(json!({"event":"topic.state","state":json_to_serde(&state)}));
            }
            Some("quit") => break,
            Some(other) => emit(json!({"event":"error","message":format!("unknown cmd {other}")})),
            None => emit(json!({"event":"error","message":"missing cmd"})),
        }
    }
    Mesh::close(&mesh);
}

fn topic_open(cmd: &Value) -> Result<Value, String> {
    let peer = cmd["peer"].as_str().ok_or("peer required")?;
    let topic = cmd["topic"].as_str().ok_or("topic required")?;
    let seq = cmd["seq"].as_i64().ok_or("seq required")?;
    let boxed =
        hex::decode(cmd["box"].as_str().ok_or("box required")?).map_err(|e| e.to_string())?;
    let sk = hex::decode(cmd["sk"].as_str().ok_or("sk required")?).map_err(|e| e.to_string())?;
    let pk = hex::decode(cmd["pk"].as_str().ok_or("pk required")?).map_err(|e| e.to_string())?;
    let aad = topic_aad(peer, topic, seq)?;
    let plain = match crypto_box::open_box(&boxed, &pk, &sk, &aad) {
        Ok(value) => value,
        Err(_) => return Ok(json!({"event":"topic.open_failed"})),
    };
    let text = String::from_utf8(plain).map_err(|_| "invalid utf-8".to_string())?;
    Ok(json!({"event":"topic.opened","text":text}))
}

fn topic_command(client: &Arc<Client>, cmd: &Value) -> Result<Value, String> {
    let message = match cmd.get("cmd").and_then(Value::as_str) {
        Some("subscribe") => {
            let mut msg = json!({
                "app":"topic",
                "op":"subscribe",
                "topic":cmd["topic"],
                "peer":cmd["peer"],
            });
            if cmd.get("pk").is_some() {
                msg["pk"] = cmd["pk"].clone();
            }
            msg
        }
        Some("unsubscribe") => json!({
            "app":"topic",
            "op":"unsubscribe",
            "topic":cmd["topic"],
            "peer":cmd["peer"],
        }),
        Some("publish") => {
            if cmd.get("to").is_some() && cmd.get("sk").is_some() && cmd.get("nonce").is_some() {
                let peer = cmd["peer"].as_str().ok_or("peer required")?;
                let topic = cmd["topic"].as_str().ok_or("topic required")?;
                let seq = cmd["seq"].as_i64().ok_or("seq required")?;
                let to = hex::decode(cmd["to"].as_str().ok_or("to required")?)
                    .map_err(|e| e.to_string())?;
                let sk = hex::decode(cmd["sk"].as_str().ok_or("sk required")?)
                    .map_err(|e| e.to_string())?;
                let nonce = hex::decode(cmd["nonce"].as_str().ok_or("nonce required")?)
                    .map_err(|e| e.to_string())?;
                let text = cmd["text"].as_str().ok_or("text required")?;
                let aad = topic_aad(peer, topic, seq)?;
                let sealed = crypto_box::seal(text.as_bytes(), &nonce, &to, &sk, &aad)?;
                json!({
                    "app":"topic",
                    "op":"publish",
                    "topic":topic,
                    "peer":peer,
                    "seq":seq,
                    "box":hex::encode(sealed),
                })
            } else {
                json!({
                    "app":"topic",
                    "op":"publish",
                    "topic":cmd["topic"],
                    "peer":cmd["peer"],
                    "text":cmd["text"],
                    "seq":cmd["seq"],
                })
            }
        }
        _ => return Err("bad topic cmd".into()),
    };
    let data = to_json_value(&message)?;
    let mut group = client.inner.lock().unwrap();
    if !group.accept(&data) {
        return Err("invalid topic message".into());
    }
    group.receive(&data);
    let id = Mesh::broadcast(&client.mesh, WIRE_TYPE, data)?;
    Ok(json!({"event":"topic.sent","id":id}))
}
