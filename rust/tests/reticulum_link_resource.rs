//! Conformance and unit tests for channel.reticulum.link and channel.reticulum.resource.

use std::collections::BTreeSet;
use std::path::PathBuf;

use chaincraft::canonical::{bytes_to_hex, hex_to_bytes};
use chaincraft::crypto::{self, Algorithm};
use chaincraft::reticulum_link::{
    derive_session_keys, keepalive_interval_ms, BufferMux, LinkChannel, LinkEvent, LinkRelayTable,
    LinkState, ReplayWindow, ReticulumLink, CIPHER_SUITE_X25519_CHACHA20_POLY1305,
    DEFAULT_LINK_MTU,
};
use chaincraft::reticulum_resource::{
    compress_raw_deflate, decode_sack_bitmap, decompress_raw_deflate, encode_sack_bitmap,
    LinkSpeed, ResourceEvent, ResourceReceiver, ResourceSender, DEFAULT_MAX_CONCURRENT_RESOURCES,
    DEFAULT_MAX_RESOURCE_BYTES, DEFAULT_RESOURCE_MAX_RETRIES,
};

fn vectors_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("conformance")
        .join("vectors")
}

fn arr16(hex: &str) -> [u8; 16] {
    hex_to_bytes(hex).unwrap().try_into().unwrap()
}

fn arr32(hex: &str) -> [u8; 32] {
    hex_to_bytes(hex).unwrap().try_into().unwrap()
}

fn make_active_pair() -> (ReticulumLink, ReticulumLink) {
    let dest = arr16("0102030405060708090a0b0c0d0e0f10");
    let resp_sec = [0x11u8; 32];
    let resp_pub: [u8; 32] = crypto::public_key(Algorithm::Ed25519, &resp_sec)
        .unwrap()
        .try_into()
        .unwrap();
    let init_ephem = [0x33u8; 32];
    let resp_ephem = [0x44u8; 32];
    let nonce = arr16("a0a1a2a3a4a5a6a7a8a9aaabacadaeaf");
    let (mut init_link, req) = ReticulumLink::initiate(
        dest,
        resp_pub,
        init_ephem,
        nonce,
        1000,
        DEFAULT_LINK_MTU,
        &[CIPHER_SUITE_X25519_CHACHA20_POLY1305],
    )
    .unwrap();
    let (mut resp_link, proof) =
        ReticulumLink::respond(dest, &resp_sec, resp_ephem, &req, 1025).unwrap();
    let rtt = init_link.handle_proof(&proof, 1080).unwrap();
    resp_link.handle_frame(&rtt, 1120).unwrap();
    (init_link, resp_link)
}

#[test]
fn link_conformance_vectors() {
    let raw = std::fs::read_to_string(vectors_dir().join("channel-reticulum-link.json")).unwrap();
    let vec: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let hs = &vec["handshake"];

    let dest = arr16(hs["destination"].as_str().unwrap());
    let resp_sec = arr32(hs["responder_sign_sec"].as_str().unwrap());
    let resp_pub = arr32(hs["responder_sign_pub"].as_str().unwrap());
    let init_sec = arr32(hs["initiator_sign_sec"].as_str().unwrap());
    let init_ephem = arr32(hs["initiator_ephem_sec"].as_str().unwrap());
    let resp_ephem = arr32(hs["responder_ephem_sec"].as_str().unwrap());
    let nonce = arr16(hs["nonce"].as_str().unwrap());
    let mtu = hs["mtu"].as_u64().unwrap() as u16;

    let (mut init_link, req) = ReticulumLink::initiate(
        dest,
        resp_pub,
        init_ephem,
        nonce,
        hs["t_init_ms"].as_u64().unwrap(),
        mtu,
        &[CIPHER_SUITE_X25519_CHACHA20_POLY1305],
    )
    .unwrap();
    assert_eq!(bytes_to_hex(&req), hs["request_frame"].as_str().unwrap());
    assert_eq!(
        bytes_to_hex(&init_link.link_id),
        hs["link_id"].as_str().unwrap()
    );

    let (mut resp_link, proof) = ReticulumLink::respond(
        dest,
        &resp_sec,
        resp_ephem,
        &req,
        hs["t_respond_ms"].as_u64().unwrap(),
    )
    .unwrap();
    assert_eq!(bytes_to_hex(&proof), hs["proof_frame"].as_str().unwrap());
    assert_eq!(
        bytes_to_hex(&resp_link.transcript_hash.unwrap()),
        hs["transcript_hash"].as_str().unwrap()
    );

    let rtt = init_link
        .handle_proof(&proof, hs["t_proof_ms"].as_u64().unwrap())
        .unwrap();
    assert_eq!(bytes_to_hex(&rtt), hs["rtt_frame"].as_str().unwrap());
    assert_eq!(
        init_link.rtt_ms,
        hs["expected_initiator_rtt_ms"].as_u64().unwrap()
    );

    let ev = resp_link
        .handle_frame(&rtt, hs["t_rtt_ms"].as_u64().unwrap())
        .unwrap();
    assert_eq!(
        ev,
        LinkEvent::Rtt {
            counter: 0,
            rtt_ms: hs["expected_responder_rtt_ms"].as_u64().unwrap()
        }
    );

    let id_frame = init_link.send_identify(&init_sec).unwrap();
    assert_eq!(
        bytes_to_hex(&id_frame),
        hs["identify_frame"].as_str().unwrap()
    );
    let id_ev = resp_link.handle_frame(&id_frame, 1140).unwrap();
    match id_ev {
        LinkEvent::Identify { sign_pub, .. } => {
            assert_eq!(
                bytes_to_hex(&sign_pub),
                hs["initiator_sign_pub"].as_str().unwrap()
            );
        }
        other => panic!("unexpected event: {other:?}"),
    }

    let payload = hex_to_bytes(hs["data_payload"].as_str().unwrap()).unwrap();
    let data_frame = init_link.send_data(&payload).unwrap();
    assert_eq!(
        bytes_to_hex(&data_frame),
        hs["data_frame"].as_str().unwrap()
    );
    let data_ev = resp_link.handle_frame(&data_frame, 1160).unwrap();
    assert_eq!(
        data_ev,
        LinkEvent::Data {
            counter: 2,
            payload
        }
    );

    let td = resp_link
        .close(hs["teardown_reason"].as_u64().unwrap() as u8)
        .unwrap();
    assert_eq!(bytes_to_hex(&td), hs["teardown_frame"].as_str().unwrap());
    let td_ev = init_link.handle_frame(&td, 1210).unwrap();
    assert_eq!(
        td_ev,
        LinkEvent::Teardown {
            counter: 0,
            reason: hs["teardown_reason"].as_u64().unwrap() as u8
        }
    );
    assert_eq!(init_link.state, LinkState::Closed);
    assert_eq!(resp_link.state, LinkState::Closed);

    for case in vec["keepalive_cases"].as_array().unwrap() {
        assert_eq!(
            keepalive_interval_ms(case["rtt_ms"].as_u64().unwrap()),
            case["expected_ms"].as_u64().unwrap()
        );
    }
}

#[test]
fn link_security_channel_and_buffer_mux() {
    assert!(derive_session_keys(&[0u8; 32], &[0u8; 32], &[0u8; 32]).is_err());

    let (mut init_link, mut resp_link) = make_active_pair();
    let f0 = init_link.send_data(b"m0").unwrap();
    let f1 = init_link.send_data(b"m1").unwrap();
    let mut tampered = f1.clone();
    *tampered.last_mut().unwrap() ^= 0xff;
    assert!(resp_link.handle_frame(&tampered, 2002).is_err());
    assert!(matches!(
        resp_link.handle_frame(&f1, 2003).unwrap(),
        LinkEvent::Data { payload, .. } if payload == b"m1"
    ));
    assert!(matches!(
        resp_link.handle_frame(&f0, 2004).unwrap(),
        LinkEvent::Data { payload, .. } if payload == b"m0"
    ));
    assert!(resp_link.handle_frame(&f0, 2005).is_err());

    let mut rw = ReplayWindow::new(64).unwrap();
    rw.accept(100).unwrap();
    assert!(!rw.check(36));
    assert!(rw.check(37));

    let mut rt = LinkRelayTable::new(2, 1000);
    assert!(rt.record([1u8; 16], "peerA", 2, 100));
    assert!(rt.record([2u8; 16], "peerB", 1, 100));
    assert!(!rt.record([3u8; 16], "peerC", 1, 100));
    assert!(rt.lookup(&[2u8; 16], 1101).is_none());

    let (init2, resp2) = make_active_pair();
    let mut ch_a = LinkChannel::new(init2, 8, 2).unwrap();
    let mut ch_b = LinkChannel::new(resp2, 8, 2).unwrap();
    let (_, cf0) = ch_a.send(42, b"first", 2000).unwrap();
    let (_, cf1) = ch_a.send(42, b"second", 2001).unwrap();
    let LinkEvent::Data { payload: p1, .. } = ch_b.link.handle_frame(&cf1, 2002).unwrap() else {
        panic!("expected data");
    };
    let (d1, acks1) = ch_b.receive_payload(&p1).unwrap();
    assert!(d1.is_empty());
    let LinkEvent::Data { payload: p0, .. } = ch_b.link.handle_frame(&cf0, 2003).unwrap() else {
        panic!("expected data");
    };
    let (d0, acks0) = ch_b.receive_payload(&p0).unwrap();
    assert_eq!(d0.len(), 2);
    for ack in acks1.into_iter().chain(acks0) {
        let LinkEvent::Data { payload, .. } = ch_a.link.handle_frame(&ack, 2005).unwrap() else {
            panic!("expected ack data");
        };
        ch_a.receive_payload(&payload).unwrap();
    }

    let mut mux_a = BufferMux::new(ch_a, 16, 32, 16);
    let mut mux_b = BufferMux::new(ch_b, 16, 32, 16);
    assert!(mux_a.write(1, &[b'x'; 17], 2010, false).is_err());
    let frames = mux_a.write(1, b"hello world!", 2010, true).unwrap();
    for fr in frames {
        let LinkEvent::Data { payload, .. } = mux_b.channel.link.handle_frame(&fr, 2011).unwrap()
        else {
            panic!("expected data");
        };
        let (delivs, _) = mux_b.channel.receive_payload(&payload).unwrap();
        for (_, mt, pl) in delivs {
            mux_b.on_channel_message(mt, &pl).unwrap();
        }
    }
    let (c1, eof1, cred) = mux_b.read(1, 5, 2012).unwrap();
    assert_eq!(c1, b"hello");
    assert!(!eof1);
    assert_eq!(cred.len(), 1);
    let (c2, eof2, _) = mux_b.read(1, 32, 2013).unwrap();
    assert_eq!(c2, b" world!");
    assert!(eof2);
}

#[test]
fn resource_conformance_and_resume() {
    let raw =
        std::fs::read_to_string(vectors_dir().join("channel-reticulum-resource.json")).unwrap();
    let vec: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let tr = &vec["transfer"];
    let sack = &vec["sack"];

    let received: BTreeSet<u32> = sack["received"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap() as u32)
        .collect();
    let base = sack["base_index"].as_u64().unwrap() as u32;
    let total = sack["total_parts"].as_u64().unwrap() as u32;
    let bm = encode_sack_bitmap(&received, base, total);
    assert_eq!(bytes_to_hex(&bm), sack["bitmap_hex"].as_str().unwrap());
    assert_eq!(decode_sack_bitmap(&bm, base, total).unwrap(), received);
    assert!(decode_sack_bitmap(
        &hex_to_bytes(sack["invalid_padding_hex"].as_str().unwrap()).unwrap(),
        base,
        total
    )
    .is_err());

    let adv_frame = hex_to_bytes(tr["adv_frame"].as_str().unwrap()).unwrap();
    let part_frames: Vec<Vec<u8>> = tr["part_frames"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| hex_to_bytes(v.as_str().unwrap()).unwrap())
        .collect();

    let mut rx =
        ResourceReceiver::new(DEFAULT_MAX_RESOURCE_BYTES, DEFAULT_MAX_CONCURRENT_RESOURCES);
    let (out, ev) = rx.handle_frame(&adv_frame, 1000, &[0xaau8; 32]).unwrap();
    assert!(ev.is_none());
    assert_eq!(out[0][0], 0x21);

    let mut proof_out = Vec::new();
    let mut completed = None;
    for pf in part_frames.iter().rev() {
        let (o, e) = rx.handle_frame(pf, 1020, &[0xaau8; 32]).unwrap();
        if let Some(ev) = e {
            completed = Some(ev);
            proof_out = o[0].clone();
        }
    }
    match completed.unwrap() {
        ResourceEvent::Complete { data, .. } => {
            assert_eq!(
                bytes_to_hex(&data),
                tr["orig_payload_hex"].as_str().unwrap()
            );
        }
        other => panic!("unexpected event: {other:?}"),
    }
    assert_eq!(
        bytes_to_hex(&proof_out),
        tr["proof_frame"].as_str().unwrap()
    );

    // Checkpoint resume
    let mut rx2 =
        ResourceReceiver::new(DEFAULT_MAX_RESOURCE_BYTES, DEFAULT_MAX_CONCURRENT_RESOURCES);
    rx2.handle_frame(&adv_frame, 1000, &[0xaau8; 32]).unwrap();
    rx2.handle_frame(&part_frames[0], 1010, &[0xaau8; 32])
        .unwrap();
    rx2.handle_frame(&part_frames[2], 1011, &[0xaau8; 32])
        .unwrap();
    let rid = arr16(tr["resource_id"].as_str().unwrap());
    let cp = rx2
        .export_checkpoint(&rid, &[0x55u8; 32], &[0x77u8; 12])
        .unwrap();

    let mut rx3 =
        ResourceReceiver::new(DEFAULT_MAX_RESOURCE_BYTES, DEFAULT_MAX_CONCURRENT_RESOURCES);
    rx3.import_checkpoint(&cp, &[0x55u8; 32]).unwrap();
    let (out_res, _) = rx3.handle_frame(&adv_frame, 1050, &[0xaau8; 32]).unwrap();

    let mut sender = ResourceSender::create(
        &hex_to_bytes(tr["orig_payload_hex"].as_str().unwrap()).unwrap(),
        tr["kind"].as_str().unwrap(),
        tr["link_mtu"].as_u64().unwrap() as u16,
        tr["expires_at"].as_u64().unwrap(),
        0,
        1,
        LinkSpeed::Slow,
        DEFAULT_RESOURCE_MAX_RETRIES,
        true,
    )
    .unwrap();
    let missing = sender.handle_frame(&out_res[0], 1060).unwrap();
    assert_eq!(missing.len(), 2);

    // Raw DEFLATE checks
    let raw_in = b"hello ".repeat(50);
    let comp = compress_raw_deflate(&raw_in).unwrap();
    assert_eq!(decompress_raw_deflate(&comp, raw_in.len()).unwrap(), raw_in);
    let mut with_trail = comp.clone();
    with_trail.push(0);
    assert!(decompress_raw_deflate(&with_trail, raw_in.len()).is_err());
    assert!(decompress_raw_deflate(&comp, 10).is_err());
    assert!(decompress_raw_deflate(&comp[..comp.len() - 2], raw_in.len()).is_err());
}
