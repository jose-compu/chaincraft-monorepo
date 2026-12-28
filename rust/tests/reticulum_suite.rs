use std::fs;
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use chaincraft::canonical::{bytes_to_hex, hex_to_bytes, parse_json, JsonValue};
use chaincraft::hybrid::LinkMesh;
use chaincraft::lxmf::{
    self, create_receipt, open_lxmf, seal_lxmf, verify_lxmf, verify_receipt, PropagationNode,
};
use chaincraft::reticulum_live::{
    kiss_decode, kiss_encode, KissStreamDecoder, TcpReticulumBridge, UdpReticulumBridge,
    KISS_CMD_DATA, RNODE_LORA_MTU,
};
use chaincraft::reticulum_transport::{
    create_announce, forward_announce, path_request, verify_announce, PathTable,
    ReticulumMeshBridge, TransportRelay,
};

fn vector_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../conformance/vectors")
        .join(name)
}

fn load_vector(name: &str) -> JsonValue {
    let raw = fs::read_to_string(vector_path(name)).expect("read vector");
    parse_json(&raw).expect("parse vector")
}

fn str_field<'a>(v: &'a JsonValue, key: &str) -> &'a str {
    match v.as_object().unwrap().get(key).unwrap() {
        JsonValue::String(s) => s.as_str(),
        _ => panic!("expected string for {key}"),
    }
}

fn int_field(v: &JsonValue, key: &str) -> i64 {
    match v.as_object().unwrap().get(key).unwrap() {
        JsonValue::Number(n) => *n,
        _ => panic!("expected int for {key}"),
    }
}

#[test]
fn protocol_lxmf_conformance() {
    let vec = load_vector("protocol-lxmf.json");
    let keys = vec.as_object().unwrap().get("keys").unwrap();
    let alice_box_sec = hex_to_bytes(str_field(keys, "alice_box_sec")).unwrap();
    let bob_box_sec = hex_to_bytes(str_field(keys, "bob_box_sec")).unwrap();
    let bob_box_pub = hex_to_bytes(str_field(keys, "bob_box_pub")).unwrap();
    let alice_sign_sec = hex_to_bytes(str_field(keys, "alice_sign_sec")).unwrap();
    let bob_sign_sec = hex_to_bytes(str_field(keys, "bob_sign_sec")).unwrap();

    let envelopes = vec
        .as_object()
        .unwrap()
        .get("envelopes")
        .unwrap()
        .as_array()
        .unwrap();
    let mut built = Vec::new();
    for item in envelopes {
        let exp = item.as_object().unwrap().get("envelope").unwrap();
        let diff = int_field(exp, "stamp_difficulty") as u32;
        let got = seal_lxmf(
            str_field(exp, "source"),
            str_field(exp, "destination"),
            str_field(item, "title"),
            str_field(item, "content"),
            int_field(exp, "timestamp"),
            &hex_to_bytes(str_field(item, "nonce")).unwrap(),
            &alice_sign_sec,
            &alice_box_sec,
            &bob_box_pub,
            diff,
        )
        .unwrap();
        assert_eq!(got.digest, str_field(exp, "digest"));
        assert_eq!(got.signature, str_field(exp, "signature"));
        assert_eq!(got.ciphertext, str_field(exp, "ciphertext"));
        assert_eq!(got.stamp, int_field(exp, "stamp") as u64);
        assert!(verify_lxmf(&got, diff));
        let opened = open_lxmf(&got, &bob_box_sec, diff).unwrap();
        assert_eq!(opened.title, str_field(item, "title"));
        assert_eq!(opened.content, str_field(item, "content"));
        assert!(open_lxmf(&got, &alice_box_sec, 0).is_none());
        built.push(got);
    }

    assert!(!verify_lxmf(&built[0], 4));

    let rec_v = vec.as_object().unwrap().get("receipt").unwrap();
    let rec = create_receipt(
        &built[0].digest,
        str_field(keys, "bob_dest"),
        &bob_sign_sec,
        int_field(rec_v, "delivered_at"),
    )
    .unwrap();
    assert_eq!(rec.signature, str_field(rec_v, "signature"));
    assert!(verify_receipt(
        &rec,
        &built[0].digest,
        str_field(keys, "bob_dest"),
        str_field(keys, "bob_sign_pub"),
    ));

    let prop = vec.as_object().unwrap().get("propagation").unwrap();
    let mut node = PropagationNode::new(0, 8).unwrap();
    assert_eq!(
        node.store(built[1].clone()).unwrap(),
        str_field(prop, "store_first")
    );
    assert_eq!(
        node.store(built[1].clone()).unwrap(),
        str_field(prop, "store_dup")
    );
    assert_eq!(
        node.store(built[0].clone()).unwrap(),
        str_field(prop, "store_second")
    );
    assert!(node.record_receipt(rec.clone()));
    assert_eq!(node.get_receipt(&built[0].digest), Some(rec));
    let synced = node.sync(str_field(keys, "bob_dest")).unwrap();
    let expected_order: Vec<&str> = prop
        .as_object()
        .unwrap()
        .get("sync_order")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|v| match v {
            JsonValue::String(s) => s.as_str(),
            _ => panic!("expected string"),
        })
        .collect();
    let got_order: Vec<&str> = synced.iter().map(|e| e.digest.as_str()).collect();
    assert_eq!(got_order, expected_order);
    assert_eq!(node.pending_count(Some(str_field(keys, "bob_dest"))), 0);
    assert_eq!(lxmf::MAX_STAMP_DIFFICULTY, 24);
}

#[test]
fn channel_reticulum_transport_conformance() {
    let vec = load_vector("channel-reticulum-transport.json");
    let keys = vec.as_object().unwrap().get("keys").unwrap();
    let ann_v = vec.as_object().unwrap().get("announce").unwrap();
    let ts = int_field(ann_v, "timestamp");
    let ttl = int_field(ann_v, "expires_at") - ts;
    let ann = create_announce(
        str_field(keys, "bob_dest"),
        &hex_to_bytes(str_field(keys, "bob_sign_sec")).unwrap(),
        str_field(keys, "bob_box_pub"),
        "rnode",
        ts,
        ttl,
    )
    .unwrap();
    assert_eq!(ann.signature, str_field(ann_v, "signature"));
    assert!(verify_announce(&ann, ts));
    assert!(!verify_announce(&ann, ann.expires_at + 1));

    let fwd1 = forward_announce(&ann, "auto", ts + 10).unwrap();
    assert_eq!(fwd1.hops, 1);
    let fwd2 = forward_announce(&fwd1, "rnode", ts + 20).unwrap();
    assert_eq!(fwd2.hops, 2);

    let now = ts + 20;
    let mut table = PathTable::new();
    assert!(table.ingest(&fwd2, str_field(keys, "relay_b"), now));
    assert!(table.ingest(&fwd1, str_field(keys, "relay_b"), now));
    assert!(table.ingest(&fwd1, str_field(keys, "relay_a"), now));
    let pt = vec.as_object().unwrap().get("path_table").unwrap();
    let chosen = table.lookup(str_field(keys, "bob_dest"), now).unwrap();
    assert_eq!(chosen.next_hop, str_field(pt, "chosen_next_hop"));
    assert_eq!(chosen.hops as i64, int_field(pt, "chosen_hops"));
    assert!(table
        .lookup(str_field(keys, "bob_dest"), ann.expires_at + 100)
        .is_none());

    let req = path_request(
        str_field(keys, "bob_dest"),
        str_field(keys, "alice_dest"),
        "req-1",
    )
    .unwrap();
    let resp = table
        .path_response(&req, now, str_field(keys, "relay_a"), "auto")
        .unwrap();
    let resp_v = vec.as_object().unwrap().get("path_response").unwrap();
    assert_eq!(resp.hops as i64, int_field(resp_v, "hops"));
    assert_eq!(resp.relay, str_field(resp_v, "relay"));

    let mut relay = TransportRelay::new(str_field(keys, "relay_a"), table).unwrap();
    let d1 = relay
        .forward("pkt-1", str_field(keys, "bob_dest"), now)
        .unwrap();
    assert_eq!(d1.action, "forward");
    let d1_dup = relay
        .forward("pkt-1", str_field(keys, "bob_dest"), now)
        .unwrap();
    assert_eq!(d1_dup.reason, "duplicate");
    let d_miss = relay
        .forward("pkt-2", str_field(keys, "alice_dest"), now)
        .unwrap();
    assert_eq!(d_miss.reason, "no_path");

    let mut mesh = LinkMesh::new();
    assert!(mesh.join("tcp://10.0.0.1:4242"));
    assert!(mesh.join("tcp://10.0.0.2:4242"));
    let mut bridge = ReticulumMeshBridge::new(relay);
    bridge
        .register_gateway(str_field(keys, "relay_a"), "tcp://10.0.0.2:4242")
        .unwrap();
    let mut data = std::collections::BTreeMap::new();
    data.insert("msg".into(), JsonValue::String("hop".into()));
    let routed = bridge
        .route_gossip(
            &mut mesh,
            "tcp://10.0.0.1:4242",
            str_field(keys, "bob_dest"),
            "pkt-mesh-1",
            "app.ping",
            JsonValue::Object(data),
            now,
        )
        .unwrap();
    let mb_v = vec.as_object().unwrap().get("mesh_bridge").unwrap();
    assert!(routed.routed);
    assert_eq!(routed.envelope_id, str_field(mb_v, "envelope_id"));
    assert_eq!(routed.gateway, str_field(mb_v, "gateway"));
}

#[test]
fn channel_reticulum_live_conformance_and_loopback() {
    let vec = load_vector("channel-reticulum-live.json");
    let cases = vec
        .as_object()
        .unwrap()
        .get("cases")
        .unwrap()
        .as_array()
        .unwrap();
    let c0 = &cases[0];
    let enc = kiss_encode(
        &hex_to_bytes(str_field(c0, "payload_hex")).unwrap(),
        KISS_CMD_DATA,
        RNODE_LORA_MTU,
    )
    .unwrap();
    assert_eq!(bytes_to_hex(&enc), str_field(c0, "frame_hex"));
    let dec = kiss_decode(&enc, RNODE_LORA_MTU).unwrap();
    assert_eq!(bytes_to_hex(&dec.payload), str_field(c0, "decoded_hex"));

    let c1 = &cases[1];
    let cmd_enc = kiss_encode(
        &hex_to_bytes(str_field(c1, "payload_hex")).unwrap(),
        int_field(c1, "cmd") as u8,
        RNODE_LORA_MTU,
    )
    .unwrap();
    assert_eq!(bytes_to_hex(&cmd_enc), str_field(c1, "frame_hex"));

    let c2 = &cases[2];
    let max_enc = kiss_encode(
        &vec![0x41u8; int_field(c2, "payload_len") as usize],
        KISS_CMD_DATA,
        RNODE_LORA_MTU,
    )
    .unwrap();
    assert_eq!(max_enc.len() as i64, int_field(c2, "frame_len"));

    let c3 = &cases[3];
    let stream = hex_to_bytes(str_field(c3, "stream_hex")).unwrap();
    let split_at = int_field(c3, "split_at") as usize;
    let mut sdec = KissStreamDecoder::new(RNODE_LORA_MTU).unwrap();
    let mut frames = sdec.feed(&stream[..split_at]).unwrap();
    frames.extend(sdec.feed(&stream[split_at..]).unwrap());
    assert_eq!(frames.len() as i64, int_field(c3, "frame_count"));

    let rejects = vec
        .as_object()
        .unwrap()
        .get("rejects")
        .unwrap()
        .as_array()
        .unwrap();
    for rej in rejects {
        let obj = rej.as_object().unwrap();
        if let Some(JsonValue::String(fh)) = obj.get("frame_hex") {
            assert!(kiss_decode(&hex_to_bytes(fh).unwrap(), RNODE_LORA_MTU).is_err());
        } else {
            let n = int_field(rej, "payload_len") as usize;
            assert!(kiss_encode(&vec![0x42u8; n], KISS_CMD_DATA, RNODE_LORA_MTU).is_err());
        }
    }

    // Live TCP loopback
    let tcp_a = TcpReticulumBridge::bind_default().unwrap();
    let tcp_b = TcpReticulumBridge::bind_default().unwrap();
    let b_addr = tcp_b.local_addr().unwrap();
    let payload = b"\x01\xc0\xdbreticulum-rust-tcp".to_vec();
    let handle = thread::spawn(move || tcp_b.recv(Duration::from_secs(2)).unwrap());
    tcp_a
        .send_to(b_addr, &payload, Duration::from_secs(2))
        .unwrap();
    let got = handle.join().unwrap();
    assert_eq!(got, Some(payload));

    // Live UDP loopback
    let udp_a = UdpReticulumBridge::bind_default().unwrap();
    let udp_b = UdpReticulumBridge::bind_default().unwrap();
    let ub_addr = udp_b.local_addr().unwrap();
    let upayload = b"\xc0\xdbreticulum-rust-udp".to_vec();
    udp_a.send_to(ub_addr, &upayload).unwrap();
    let (ugot, _) = udp_b.recv(Duration::from_secs(2)).unwrap().unwrap();
    assert_eq!(ugot, upayload);
}
