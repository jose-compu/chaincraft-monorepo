"""Tests and conformance vector checks for protocol.lxmf, channel.reticulum.transport, and channel.reticulum.live."""

from __future__ import annotations

import json
import threading
from pathlib import Path

import pytest

from chaincraft import (
    box,
    lxmf,
    reticulum_live,
    reticulum_transport,
)
from chaincraft.envelope import ProtocolError
from chaincraft.hybrid import LinkMesh

VECTORS = Path(__file__).resolve().parents[2] / "conformance" / "vectors"


def test_protocol_lxmf_vectors() -> None:
    vec = json.loads((VECTORS / "protocol-lxmf.json").read_text())
    keys = vec["keys"]
    alice_box_sec = bytes.fromhex(keys["alice_box_sec"])
    bob_box_sec = bytes.fromhex(keys["bob_box_sec"])
    bob_box_pub = bytes.fromhex(keys["bob_box_pub"])
    alice_sign_sec = bytes.fromhex(keys["alice_sign_sec"])
    bob_sign_sec = bytes.fromhex(keys["bob_sign_sec"])

    built = []
    for item in vec["envelopes"]:
        expected = item["envelope"]
        got = lxmf.seal_lxmf(
            source=expected["source"],
            destination=expected["destination"],
            title=item["title"],
            content=item["content"],
            timestamp=expected["timestamp"],
            nonce=bytes.fromhex(item["nonce"]),
            sender_sign_sec=alice_sign_sec,
            sender_box_sec=alice_box_sec,
            recipient_box_pub=bob_box_pub,
            stamp_difficulty=expected["stamp_difficulty"],
        )
        assert got == expected
        assert lxmf.verify_lxmf(got, min_difficulty=expected["stamp_difficulty"])
        opened = lxmf.open_lxmf(got, bob_box_sec, min_difficulty=expected["stamp_difficulty"])
        assert opened == {
            "content": item["content"],
            "source": expected["source"],
            "timestamp": expected["timestamp"],
            "title": item["title"],
        }
        # Wrong recipient key cannot open
        assert lxmf.open_lxmf(got, alice_box_sec) is None
        built.append(got)

    # Insufficient difficulty rejected
    assert not lxmf.verify_lxmf(built[0], min_difficulty=4)

    # Receipt verification without plaintext
    rec_vec = vec["receipt"]
    rec = lxmf.create_receipt(
        built[0]["digest"],
        keys["bob_dest"],
        bob_sign_sec,
        rec_vec["delivered_at"],
    )
    assert rec == rec_vec
    assert lxmf.verify_receipt(
        rec,
        built[0]["digest"],
        keys["bob_dest"],
        keys["bob_sign_pub"],
    )

    # PropagationNode dedup + deterministic sync order
    node = lxmf.PropagationNode(min_difficulty=0, capacity=8)
    assert node.store(built[1]) == vec["propagation"]["store_first"]
    assert node.store(built[1]) == vec["propagation"]["store_dup"]
    assert node.store(built[0]) == vec["propagation"]["store_second"]
    assert node.record_receipt(rec)
    assert node.get_receipt(built[0]["digest"]) == rec
    synced = node.sync(keys["bob_dest"])
    assert [e["digest"] for e in synced] == vec["propagation"]["sync_order"]
    assert node.pending_count(keys["bob_dest"]) == 0


def test_channel_reticulum_transport_vectors() -> None:
    vec = json.loads((VECTORS / "channel-reticulum-transport.json").read_text())
    keys = vec["keys"]
    ann = reticulum_transport.create_announce(
        destination=keys["bob_dest"],
        sign_sec=bytes.fromhex(keys["bob_sign_sec"]),
        box_pub=keys["bob_box_pub"],
        segment="rnode",
        timestamp=vec["announce"]["timestamp"],
        ttl=vec["announce"]["expires_at"] - vec["announce"]["timestamp"],
    )
    assert ann == vec["announce"]
    assert reticulum_transport.verify_announce(ann, now=ann["timestamp"])
    assert not reticulum_transport.verify_announce(ann, now=ann["expires_at"] + 1)

    fwd1 = reticulum_transport.forward_announce(ann, "auto", now=ann["timestamp"] + 10)
    assert fwd1 == vec["forwarded_1"]
    fwd2 = reticulum_transport.forward_announce(fwd1, "rnode", now=ann["timestamp"] + 20)
    assert fwd2 == vec["forwarded_2"]

    table = reticulum_transport.PathTable()
    now = ann["timestamp"] + 20
    assert table.ingest(fwd2, keys["relay_b"], now=now) == vec["path_table"]["ingest_2hop"]
    assert table.ingest(fwd1, keys["relay_b"], now=now) == vec["path_table"]["ingest_1hop_b"]
    assert table.ingest(fwd1, keys["relay_a"], now=now) == vec["path_table"]["ingest_1hop_a"]
    chosen = table.lookup(keys["bob_dest"], now=now)
    assert chosen is not None
    assert chosen["next_hop"] == vec["path_table"]["chosen_next_hop"]
    assert chosen["hops"] == vec["path_table"]["chosen_hops"]
    assert table.lookup(keys["bob_dest"], now=ann["expires_at"] + 100) is None

    req = reticulum_transport.path_request(keys["bob_dest"], keys["alice_dest"], "req-1")
    assert req == vec["path_request"]
    resp = table.path_response(req, now=now, relay_id=keys["relay_a"], out_segment="auto")
    assert resp == vec["path_response"]

    relay = reticulum_transport.TransportRelay(keys["relay_a"], table)
    assert relay.forward("pkt-1", keys["bob_dest"], now=now) == vec["relay"]["forward"]
    assert relay.forward("pkt-1", keys["bob_dest"], now=now) == vec["relay"]["duplicate"]
    assert relay.forward("pkt-2", keys["alice_dest"], now=now) == vec["relay"]["no_path"]

    mesh = LinkMesh()
    assert mesh.join("tcp://10.0.0.1:4242")
    assert mesh.join("tcp://10.0.0.2:4242")
    bridge = reticulum_transport.ReticulumMeshBridge(relay)
    bridge.register_gateway(keys["relay_a"], "tcp://10.0.0.2:4242")
    routed = bridge.route_gossip(
        mesh,
        "tcp://10.0.0.1:4242",
        keys["bob_dest"],
        "pkt-mesh-1",
        "app.ping",
        {"msg": "hop"},
        now=now,
    )
    assert routed == vec["mesh_bridge"]
    assert len(mesh.take("tcp://10.0.0.2:4242")) == 1
    assert table.prune(ann["expires_at"] + 100) == 1


def test_channel_reticulum_live_vectors_and_loopback() -> None:
    vec = json.loads((VECTORS / "channel-reticulum-live.json").read_text())
    c0, c1, c2, c3 = vec["cases"]
    enc = reticulum_live.kiss_encode(bytes.fromhex(c0["payload_hex"]))
    assert enc.hex() == c0["frame_hex"]
    dec = reticulum_live.kiss_decode(enc)
    assert dec["cmd"] == c0["cmd"]
    assert dec["payload"].hex() == c0["decoded_hex"]

    cmd_enc = reticulum_live.kiss_encode(bytes.fromhex(c1["payload_hex"]), cmd=c1["cmd"])
    assert cmd_enc.hex() == c1["frame_hex"]

    max_enc = reticulum_live.kiss_encode(bytes([0x41] * c2["payload_len"]))
    assert len(max_enc) == c2["frame_len"]

    stream = bytes.fromhex(c3["stream_hex"])
    sdec = reticulum_live.KissStreamDecoder()
    frames = sdec.feed(stream[: c3["split_at"]]) + sdec.feed(stream[c3["split_at"] :])
    assert len(frames) == c3["frame_count"]
    assert [f["cmd"] for f in frames] == c3["cmds"]
    assert [f["payload"].hex() for f in frames] == c3["payloads_hex"]

    for rej in vec["rejects"]:
        if "frame_hex" in rej:
            with pytest.raises(ProtocolError):
                reticulum_live.kiss_decode(bytes.fromhex(rej["frame_hex"]))
        else:
            with pytest.raises(ProtocolError):
                reticulum_live.kiss_encode(bytes([0x42] * rej["payload_len"]))

    # Live TCP loopback exchange
    tcp_a = reticulum_live.TcpReticulumBridge()
    tcp_b = reticulum_live.TcpReticulumBridge()
    try:
        payload = b"\x01\xc0\xdbreticulum-tcp-ping"
        received: list[bytes | None] = []

        def _rx() -> None:
            received.append(tcp_b.recv(timeout=2.0))

        t = threading.Thread(target=_rx)
        t.start()
        tcp_a.send_to(tcp_b.address[0], tcp_b.address[1], payload)
        t.join(timeout=3.0)
        assert received == [payload]
    finally:
        tcp_a.close()
        tcp_b.close()

    # Live UDP loopback exchange
    udp_a = reticulum_live.UdpReticulumBridge()
    udp_b = reticulum_live.UdpReticulumBridge()
    try:
        payload = b"\xc0\xdbreticulum-udp-ping"
        udp_a.send_to(udp_b.address[0], udp_b.address[1], payload)
        got = udp_b.recv(timeout=2.0)
        assert got is not None
        assert got[0] == payload
    finally:
        udp_a.close()
        udp_b.close()
