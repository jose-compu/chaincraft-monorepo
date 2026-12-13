//! DHT mesh client — DhtTable on top of the Level 0 mesh.

use std::io::BufRead;
use std::sync::{Arc, Mutex};

use chaincraft::canonical::JsonValue;
use chaincraft::dht::{DhtTable, WIRE_TYPE};
use chaincraft::features::IMPL;
use chaincraft::mesh::{emit, json_to_serde, to_json_value, Mesh, DEFAULT_LISTEN};
use chaincraft::object::Protocol;
use serde_json::{json, Value};

const MAX_STDIN_LINE: usize = 1_048_576;

struct Client {
    self_id: String,
    inner: Mutex<DhtTable>,
    mesh: Arc<Mutex<Mesh>>,
}

impl Client {
    fn new(self_id: String, mesh: Arc<Mutex<Mesh>>) -> Result<Arc<Self>, String> {
        let table = DhtTable::new(&self_id).map_err(|err| err.to_string())?;
        Ok(Arc::new(Self {
            self_id,
            inner: Mutex::new(table),
            mesh,
        }))
    }

    fn on_app(self: &Arc<Self>, type_name: &str, data: &JsonValue) {
        if type_name == WIRE_TYPE {
            let mut table = self.inner.lock().unwrap();
            if table.accept(data) {
                table.receive(data);
            }
        }
    }
}

fn main() {
    let self_id = std::env::args().nth(1).unwrap_or_else(|| "0".repeat(64));
    let listen = std::env::args()
        .nth(2)
        .unwrap_or_else(|| DEFAULT_LISTEN.to_string());
    let mesh = Mesh::bind(&listen).expect("bind");
    let client = match Client::new(self_id.clone(), Arc::clone(&mesh)) {
        Ok(client) => client,
        Err(err) => {
            emit(json!({"event": "error", "message": err}));
            std::process::exit(1);
        }
    };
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
            Some("ping") | Some("store") | Some("find_node") | Some("find_value") => {
                match dht_command(&client, &cmd) {
                    Ok(event) => emit(event),
                    Err(err) => emit(json!({"event":"error","message":err})),
                }
            }
            Some("state") => {
                let state = client.inner.lock().unwrap().state_value();
                emit(json!({"event":"dht.state","state":json_to_serde(&state)}));
            }
            Some("quit") => break,
            Some(other) => emit(json!({"event":"error","message":format!("unknown cmd {other}")})),
            None => emit(json!({"event":"error","message":"missing cmd"})),
        }
    }
    Mesh::close(&mesh);
}

fn dht_command(client: &Client, cmd: &Value) -> Result<Value, String> {
    let name = cmd.get("cmd").and_then(Value::as_str).unwrap_or("");
    let message = match name {
        "ping" => JsonValue::object([
            ("app".into(), JsonValue::String("dht".into())),
            ("from".into(), JsonValue::String(client.self_id.clone())),
            ("op".into(), JsonValue::String("ping".into())),
            (
                "to".into(),
                JsonValue::String(cmd["to"].as_str().unwrap_or("").to_owned()),
            ),
        ]),
        "store" => JsonValue::object([
            ("app".into(), JsonValue::String("dht".into())),
            ("from".into(), JsonValue::String(client.self_id.clone())),
            ("op".into(), JsonValue::String("store".into())),
            (
                "key".into(),
                JsonValue::String(cmd["key"].as_str().unwrap_or("").to_owned()),
            ),
            (
                "value".into(),
                JsonValue::String(cmd["value"].as_str().unwrap_or("").to_owned()),
            ),
        ]),
        "find_node" => JsonValue::object([
            ("app".into(), JsonValue::String("dht".into())),
            ("from".into(), JsonValue::String(client.self_id.clone())),
            ("op".into(), JsonValue::String("find_node".into())),
            (
                "target".into(),
                JsonValue::String(cmd["target"].as_str().unwrap_or("").to_owned()),
            ),
        ]),
        "find_value" => JsonValue::object([
            ("app".into(), JsonValue::String("dht".into())),
            ("from".into(), JsonValue::String(client.self_id.clone())),
            ("op".into(), JsonValue::String("find_value".into())),
            (
                "key".into(),
                JsonValue::String(cmd["key"].as_str().unwrap_or("").to_owned()),
            ),
        ]),
        _ => return Err(format!("unknown cmd {name}")),
    };
    let mut table = client.inner.lock().unwrap();
    if !table.accept(&message) {
        return Err("invalid dht message".into());
    }
    table.receive(&message);
    drop(table);
    let id = Mesh::broadcast(&client.mesh, WIRE_TYPE, message).map_err(|err| err.to_string())?;
    Ok(json!({"event":"dht.sent","id":id}))
}
