//! Topic pub/sub mesh client — TopicGroup on top of the Level 0 mesh.

use std::collections::BTreeSet;
use std::io::BufRead;
use std::sync::{Arc, Mutex};

use chaincraft::features::IMPL;
use chaincraft::mesh::{emit, json_to_serde, to_json_value, Mesh, DEFAULT_LISTEN};
use chaincraft::object::Protocol;
use chaincraft::topic::{relay_targets, TopicGroup, WIRE_TYPE};
use serde_json::{json, Value};

const MAX_STDIN_LINE: usize = 1_048_576;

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

fn topic_command(client: &Arc<Client>, cmd: &Value) -> Result<Value, String> {
    let message = match cmd.get("cmd").and_then(Value::as_str) {
        Some("subscribe") => json!({
            "app":"topic",
            "op":"subscribe",
            "topic":cmd["topic"],
            "peer":cmd["peer"],
        }),
        Some("unsubscribe") => json!({
            "app":"topic",
            "op":"unsubscribe",
            "topic":cmd["topic"],
            "peer":cmd["peer"],
        }),
        Some("publish") => json!({
            "app":"topic",
            "op":"publish",
            "topic":cmd["topic"],
            "peer":cmd["peer"],
            "text":cmd["text"],
            "seq":cmd["seq"],
        }),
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
