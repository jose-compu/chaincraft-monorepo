"""Golden conformance vector generators for protocol.lxmf, channel.reticulum.transport, and channel.reticulum.live."""

from __future__ import annotations

from typing import Any, Dict

from chaincraft import (
    box,
    crypto,
    lxmf,
    reticulum_live,
    reticulum_transport,
)
from chaincraft.hybrid import LinkMesh

ALICE_BOX_SEC = bytes.fromhex(
    "77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a"
)
BOB_BOX_SEC = bytes.fromhex(
    "5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb"
)
ALICE_SIGN_SEC = bytes.fromhex(
    "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60"
)
BOB_SIGN_SEC = bytes.fromhex(
    "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb"
)
NONCE_1 = bytes.fromhex("000000000000000000000001")
NONCE_2 = bytes.fromhex("000000000000000000000002")

ALICE_DEST = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
BOB_DEST = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
RELAY_A = "11111111111111111111111111111111"
RELAY_B = "22222222222222222222222222222222"


def protocol_lxmf_vectors() -> Dict[str, Any]:
    alice_box_pub = box.public_key(ALICE_BOX_SEC)
    bob_box_pub = box.public_key(BOB_BOX_SEC)
    alice_sign_pub = crypto.public_key(crypto.ED25519, ALICE_SIGN_SEC)
    bob_sign_pub = crypto.public_key(crypto.ED25519, BOB_SIGN_SEC)

    env1 = lxmf.seal_lxmf(
        source=ALICE_DEST,
        destination=BOB_DEST,
        title="hello",
        content="offline store and forward",
        timestamp=1700000000,
        nonce=NONCE_1,
        sender_sign_sec=ALICE_SIGN_SEC,
        sender_box_sec=ALICE_BOX_SEC,
        recipient_box_pub=bob_box_pub,
        stamp_difficulty=0,
    )
    env2 = lxmf.seal_lxmf(
        source=ALICE_DEST,
        destination=BOB_DEST,
        title="stamped",
        content="anti-spam proof of work",
        timestamp=1700000010,
        nonce=NONCE_2,
        sender_sign_sec=ALICE_SIGN_SEC,
        sender_box_sec=ALICE_BOX_SEC,
        recipient_box_pub=bob_box_pub,
        stamp_difficulty=8,
    )
    receipt1 = lxmf.create_receipt(
        env1["digest"],
        BOB_DEST,
        BOB_SIGN_SEC,
        1700000050,
    )

    node = lxmf.PropagationNode(min_difficulty=0, capacity=8)
    s1 = node.store(env2)
    s1_dup = node.store(env2)
    s2 = node.store(env1)
    synced = node.sync(BOB_DEST)

    return {
        "feature": "protocol.lxmf",
        "spec": "SPEC/features/protocol-lxmf.md",
        "description": "LXMF sealed envelopes, PoW stamps, propagation sync, and delivery receipts.",
        "generator": "conformance/generate_vectors.py",
        "wire_version": 1,
        "keys": {
            "alice_box_sec": ALICE_BOX_SEC.hex(),
            "alice_box_pub": alice_box_pub.hex(),
            "bob_box_sec": BOB_BOX_SEC.hex(),
            "bob_box_pub": bob_box_pub.hex(),
            "alice_sign_sec": ALICE_SIGN_SEC.hex(),
            "alice_sign_pub": alice_sign_pub.hex(),
            "bob_sign_sec": BOB_SIGN_SEC.hex(),
            "bob_sign_pub": bob_sign_pub.hex(),
            "alice_dest": ALICE_DEST,
            "bob_dest": BOB_DEST,
        },
        "envelopes": [
            {
                "name": "basic",
                "nonce": NONCE_1.hex(),
                "title": "hello",
                "content": "offline store and forward",
                "envelope": env1,
            },
            {
                "name": "stamped_8bit",
                "nonce": NONCE_2.hex(),
                "title": "stamped",
                "content": "anti-spam proof of work",
                "envelope": env2,
            },
        ],
        "receipt": receipt1,
        "propagation": {
            "store_first": s1,
            "store_dup": s1_dup,
            "store_second": s2,
            "sync_order": [e["digest"] for e in synced],
            "after_sync_count": node.pending_count(BOB_DEST),
        },
    }


def channel_reticulum_transport_vectors() -> Dict[str, Any]:
    bob_box_pub_hex = box.public_key(BOB_BOX_SEC).hex()
    ann = reticulum_transport.create_announce(
        destination=BOB_DEST,
        sign_sec=BOB_SIGN_SEC,
        box_pub=bob_box_pub_hex,
        segment="rnode",
        timestamp=1700000000,
        ttl=600,
    )
    fwd1 = reticulum_transport.forward_announce(ann, "auto", now=1700000010)
    assert fwd1 is not None
    fwd2 = reticulum_transport.forward_announce(fwd1, "rnode", now=1700000020)
    assert fwd2 is not None

    table = reticulum_transport.PathTable()
    ing_2hop = table.ingest(fwd2, RELAY_B, now=1700000020)
    ing_1hop_b = table.ingest(fwd1, RELAY_B, now=1700000020)
    ing_1hop_a = table.ingest(fwd1, RELAY_A, now=1700000020)
    chosen = table.lookup(BOB_DEST, now=1700000020)
    assert chosen is not None

    req = reticulum_transport.path_request(BOB_DEST, ALICE_DEST, "req-1")
    resp = table.path_response(req, now=1700000020, relay_id=RELAY_A, out_segment="auto")
    assert resp is not None

    relay = reticulum_transport.TransportRelay(RELAY_A, table)
    d1 = relay.forward("pkt-1", BOB_DEST, now=1700000020)
    d1_dup = relay.forward("pkt-1", BOB_DEST, now=1700000020)
    d_miss = relay.forward("pkt-2", ALICE_DEST, now=1700000020)

    mesh = LinkMesh()
    mesh.join("tcp://10.0.0.1:4242")
    mesh.join("tcp://10.0.0.2:4242")
    bridge = reticulum_transport.ReticulumMeshBridge(relay)
    bridge.register_gateway(RELAY_A, "tcp://10.0.0.2:4242")
    routed = bridge.route_gossip(
        mesh,
        "tcp://10.0.0.1:4242",
        BOB_DEST,
        "pkt-mesh-1",
        "app.ping",
        {"msg": "hop"},
        now=1700000020,
    )

    return {
        "feature": "channel.reticulum.transport",
        "spec": "SPEC/features/channel-reticulum-transport.md",
        "description": "Signed Reticulum announces, multi-hop PathTable, path discovery, relay forwarding, and LinkMesh bridge.",
        "generator": "conformance/generate_vectors.py",
        "wire_version": 1,
        "keys": {
            "bob_sign_sec": BOB_SIGN_SEC.hex(),
            "bob_box_pub": bob_box_pub_hex,
            "alice_dest": ALICE_DEST,
            "bob_dest": BOB_DEST,
            "relay_a": RELAY_A,
            "relay_b": RELAY_B,
        },
        "announce": ann,
        "forwarded_1": fwd1,
        "forwarded_2": fwd2,
        "path_table": {
            "ingest_2hop": ing_2hop,
            "ingest_1hop_b": ing_1hop_b,
            "ingest_1hop_a": ing_1hop_a,
            "chosen_next_hop": chosen["next_hop"],
            "chosen_hops": chosen["hops"],
            "expired_lookup_none": table.lookup(BOB_DEST, now=1700000700) is None,
        },
        "path_request": req,
        "path_response": resp,
        "relay": {
            "forward": d1,
            "duplicate": d1_dup,
            "no_path": d_miss,
        },
        "mesh_bridge": routed,
    }


def channel_reticulum_live_vectors() -> Dict[str, Any]:
    plain = bytes.fromhex("0102c003db04c0db05")
    encoded = reticulum_live.kiss_encode(plain, cmd=reticulum_live.KISS_CMD_DATA, mtu=reticulum_live.RNODE_LORA_MTU)
    decoded = reticulum_live.kiss_decode(encoded, mtu=reticulum_live.RNODE_LORA_MTU)

    cmd_frame = reticulum_live.kiss_encode(b"\x28", cmd=reticulum_live.KISS_CMD_TXDELAY, mtu=reticulum_live.RNODE_LORA_MTU)
    max_payload = bytes([0x41] * reticulum_live.RNODE_LORA_MTU)
    max_frame = reticulum_live.kiss_encode(max_payload, cmd=reticulum_live.KISS_CMD_DATA, mtu=reticulum_live.RNODE_LORA_MTU)

    stream = bytes([reticulum_live.KISS_FEND]) + encoded + cmd_frame
    dec = reticulum_live.KissStreamDecoder(mtu=reticulum_live.RNODE_LORA_MTU)
    part1 = dec.feed(stream[:5])
    part2 = dec.feed(stream[5:])
    all_frames = part1 + part2

    return {
        "feature": "channel.reticulum.live",
        "spec": "SPEC/features/channel-reticulum-live.md",
        "description": "Deterministic RNode KISS framing, escaping, stream decoding, and 500-byte LoRa MTU enforcement.",
        "generator": "conformance/generate_vectors.py",
        "wire_version": 1,
        "cases": [
            {
                "name": "escape_fend_and_fesc",
                "cmd": reticulum_live.KISS_CMD_DATA,
                "payload_hex": plain.hex(),
                "frame_hex": encoded.hex(),
                "decoded_hex": decoded["payload"].hex(),
            },
            {
                "name": "txdelay_command",
                "cmd": reticulum_live.KISS_CMD_TXDELAY,
                "payload_hex": "28",
                "frame_hex": cmd_frame.hex(),
            },
            {
                "name": "exact_500_mtu",
                "payload_len": len(max_payload),
                "frame_len": len(max_frame),
            },
            {
                "name": "stream_split",
                "stream_hex": stream.hex(),
                "split_at": 5,
                "frame_count": len(all_frames),
                "cmds": [f["cmd"] for f in all_frames],
                "payloads_hex": [f["payload"].hex() for f in all_frames],
            },
        ],
        "rejects": [
            {"name": "empty_data", "frame_hex": "c000c0"},
            {"name": "missing_fend", "frame_hex": "000102c0"},
            {"name": "unescaped_fend", "frame_hex": "c00001c002c0"},
            {"name": "dangling_fesc", "frame_hex": "c00001dbc0"},
            {"name": "bad_escape", "frame_hex": "c00001dbaa02c0"},
            {"name": "over_mtu_501", "payload_len": 501},
        ],
    }
