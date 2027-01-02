"""Conformance and unit tests for channel.reticulum.link and channel.reticulum.resource."""

from __future__ import annotations

import json
from pathlib import Path
import pytest

from chaincraft import crypto
from chaincraft.envelope import ProtocolError
from chaincraft.reticulum_link import (
    BufferMux,
    DEFAULT_LINK_MTU,
    LinkChannel,
    LinkRelayTable,
    ReplayWindow,
    ReticulumLink,
    derive_session_keys,
    keepalive_interval_ms,
)
from chaincraft.reticulum_resource import (
    COMP_DEFLATE_RAW,
    COMP_NONE,
    ResourceAdvertisement,
    ResourceReceiver,
    ResourceSender,
    compress_raw_deflate,
    decode_sack_bitmap,
    decompress_raw_deflate,
    encode_sack_bitmap,
)

VECTORS = Path(__file__).resolve().parents[2] / "conformance" / "vectors"


def _make_active_pair():
    dest = bytes.fromhex("0102030405060708090a0b0c0d0e0f10")
    resp_sec = bytes.fromhex("11" * 32)
    resp_pub = crypto.public_key(crypto.ED25519, resp_sec)
    init_ephem = bytes.fromhex("33" * 32)
    resp_ephem = bytes.fromhex("44" * 32)
    nonce = bytes.fromhex("a0a1a2a3a4a5a6a7a8a9aaabacadaeaf")
    init_link, req = ReticulumLink.initiate(dest, resp_pub, init_ephem, nonce, now_ms=1000)
    resp_link, proof = ReticulumLink.respond(dest, resp_sec, resp_ephem, req, now_ms=1025)
    rtt = init_link.handle_proof(proof, now_ms=1080)
    resp_link.handle_frame(rtt, now_ms=1120)
    return init_link, resp_link


def test_link_conformance_vectors():
    vec = json.loads((VECTORS / "channel-reticulum-link.json").read_text())
    hs = vec["handshake"]
    dest = bytes.fromhex(hs["destination"])
    resp_sec = bytes.fromhex(hs["responder_sign_sec"])
    resp_pub = bytes.fromhex(hs["responder_sign_pub"])
    init_sec = bytes.fromhex(hs["initiator_sign_sec"])
    init_ephem = bytes.fromhex(hs["initiator_ephem_sec"])
    resp_ephem = bytes.fromhex(hs["responder_ephem_sec"])
    nonce = bytes.fromhex(hs["nonce"])

    init_link, req = ReticulumLink.initiate(
        dest, resp_pub, init_ephem, nonce, now_ms=hs["t_init_ms"], mtu=hs["mtu"]
    )
    assert req.hex() == hs["request_frame"]
    assert init_link.link_id.hex() == hs["link_id"]

    resp_link, proof = ReticulumLink.respond(
        dest, resp_sec, resp_ephem, req, now_ms=hs["t_respond_ms"]
    )
    assert proof.hex() == hs["proof_frame"]
    assert resp_link.transcript_hash.hex() == hs["transcript_hash"]

    rtt = init_link.handle_proof(proof, now_ms=hs["t_proof_ms"])
    assert rtt.hex() == hs["rtt_frame"]
    assert init_link.rtt_ms == hs["expected_initiator_rtt_ms"]

    rtt_ev = resp_link.handle_frame(rtt, now_ms=hs["t_rtt_ms"])
    assert rtt_ev["rtt_ms"] == hs["expected_responder_rtt_ms"]

    id_frame = init_link.send_identify(init_sec, now_ms=1130)
    assert id_frame.hex() == hs["identify_frame"]
    id_ev = resp_link.handle_frame(id_frame, now_ms=1140)
    assert id_ev["sign_pub"].hex() == hs["initiator_sign_pub"]

    data_frame = init_link.send_data(bytes.fromhex(hs["data_payload"]), now_ms=1150)
    assert data_frame.hex() == hs["data_frame"]
    data_ev = resp_link.handle_frame(data_frame, now_ms=1160)
    assert data_ev["payload"].hex() == hs["data_payload"]

    td = resp_link.close(now_ms=1200, reason=hs["teardown_reason"])
    assert td.hex() == hs["teardown_frame"]
    td_ev = init_link.handle_frame(td, now_ms=1210)
    assert td_ev["reason"] == hs["teardown_reason"]
    assert init_link.state == "CLOSED"
    assert resp_link.state == "CLOSED"

    for case in vec["keepalive_cases"]:
        assert keepalive_interval_ms(case["rtt_ms"]) == case["expected_ms"]


def test_link_security_replay_and_lifecycle():
    # Zero shared secret rejected
    with pytest.raises(ProtocolError):
        derive_session_keys(bytes(32), bytes(32), bytes(32))

    init_link, resp_link = _make_active_pair()
    f0 = init_link.send_data(b"m0", now_ms=2000)
    f1 = init_link.send_data(b"m1", now_ms=2001)
    # Tampered frame must fail and NOT advance replay window
    tampered = bytearray(f1)
    tampered[-1] ^= 0xFF
    with pytest.raises(ProtocolError):
        resp_link.handle_frame(bytes(tampered), now_ms=2002)
    # Out-of-order valid f1 then f0 both succeed; replay of f0 fails
    assert resp_link.handle_frame(f1, now_ms=2003)["payload"] == b"m1"
    assert resp_link.handle_frame(f0, now_ms=2004)["payload"] == b"m0"
    with pytest.raises(ProtocolError):
        resp_link.handle_frame(f0, now_ms=2005)

    # Keepalive stale -> closed
    ka = resp_link.keepalive_ms()
    probes = resp_link.tick(2004 + 2 * ka)
    assert len(probes) == 1 and resp_link.state == "STALE"
    resp_link.tick(2004 + 3 * ka)
    assert resp_link.state == "CLOSED"

    # ReplayWindow edge cases
    rw = ReplayWindow(64)
    rw.accept(100)
    assert not rw.check(36)
    assert rw.check(37)

    # Relay table capacity and expiry
    rt = LinkRelayTable(max_pending=2, timeout_per_hop_ms=1000)
    assert rt.record(b"\x01" * 16, "peerA", 2, now_ms=100)
    assert rt.record(b"\x02" * 16, "peerB", 1, now_ms=100)
    assert not rt.record(b"\x03" * 16, "peerC", 1, now_ms=100)
    assert rt.lookup(b"\x02" * 16, now_ms=1101) is None
    assert rt.record(b"\x03" * 16, "peerC", 1, now_ms=1101)


def test_channel_and_buffer_mux():
    init_link, resp_link = _make_active_pair()
    ch_a = LinkChannel(init_link, window=8, max_retries=2)
    ch_b = LinkChannel(resp_link, window=8, max_retries=2)

    _, f0 = ch_a.send(42, b"first", now_ms=2000)
    _, f1 = ch_a.send(42, b"second", now_ms=2001)
    # Deliver out of order: f1 then f0
    ev1 = resp_link.handle_frame(f1, now_ms=2002)
    deliv1, acks1 = ch_b.receive_payload(ev1["payload"], now_ms=2002)
    assert deliv1 == []
    ev0 = resp_link.handle_frame(f0, now_ms=2003)
    deliv0, acks0 = ch_b.receive_payload(ev0["payload"], now_ms=2003)
    assert [(s, mt, pl) for s, mt, pl in deliv0] == [(0, 42, b"first"), (1, 42, b"second")]

    # Identical duplicate re-acked without redelivery
    deliv_dup, acks_dup = ch_b.receive_payload(ev0["payload"], now_ms=2004)
    assert deliv_dup == [] and len(acks_dup) == 1

    # BufferMux streams + credit flow control
    for ack in acks1 + acks0 + acks_dup:
        ev = init_link.handle_frame(ack, now_ms=2005)
        ch_a.receive_payload(ev["payload"], now_ms=2005)

    mux_a = BufferMux(ch_a, stream_credit=16, link_credit=32)
    mux_b = BufferMux(ch_b, stream_credit=16, link_credit=32)
    with pytest.raises(ProtocolError):
        mux_a.write(1, b"x" * 17, now_ms=2010)  # exceeds stream credit, state unchanged
    frames = mux_a.write(1, b"hello world!", now_ms=2010, eof=True)
    for fr in frames:
        ev = resp_link.handle_frame(fr, now_ms=2011)
        delivs, acks = ch_b.receive_payload(ev["payload"], now_ms=2011)
        for _, mt, pl in delivs:
            mux_b.on_channel_message(mt, pl)
    chunk1, eof1, cred_frames = mux_b.read(1, 5, now_ms=2012)
    assert chunk1 == b"hello" and not eof1 and len(cred_frames) == 1
    chunk2, eof2, _ = mux_b.read(1, 32, now_ms=2013)
    assert chunk2 == b" world!" and eof2

    # Conflicting duplicate closes link
    bad = bytearray(ev0["payload"])
    bad[-1] ^= 0x01
    with pytest.raises(ProtocolError):
        ch_b.receive_payload(bytes(bad), now_ms=2020)
    assert resp_link.state == "CLOSED"


def test_resource_conformance_and_resume():
    vec = json.loads((VECTORS / "channel-reticulum-resource.json").read_text())
    tr = vec["transfer"]
    sack = vec["sack"]

    assert encode_sack_bitmap(set(sack["received"]), sack["base_index"], sack["total_parts"]).hex() == sack["bitmap_hex"]
    assert decode_sack_bitmap(bytes.fromhex(sack["bitmap_hex"]), sack["base_index"], sack["total_parts"]) == set(sack["received"])
    with pytest.raises(ProtocolError):
        decode_sack_bitmap(bytes.fromhex(sack["invalid_padding_hex"]), sack["base_index"], sack["total_parts"])

    # Golden transfer verification (out-of-order delivery)
    adv_frame = bytes.fromhex(tr["adv_frame"])
    part_frames = [bytes.fromhex(h) for h in tr["part_frames"]]
    rx = ResourceReceiver()
    out, ev = rx.handle_frame(adv_frame, now_ms=1000, peer_sign_pub=b"\xaa" * 32)
    assert ev is None and out[0][0] == 0x21

    # Deliver in reverse order
    proof_out = None
    complete_ev = None
    for pf in reversed(part_frames):
        out, ev = rx.handle_frame(pf, now_ms=1020, peer_sign_pub=b"\xaa" * 32)
        if ev is not None:
            complete_ev = ev
            proof_out = out[0]
    assert complete_ev is not None
    assert complete_ev["event"] == "complete"
    assert complete_ev["data"].hex() == tr["orig_payload_hex"]
    assert proof_out.hex() == tr["proof_frame"]

    # Resume via encrypted checkpoint
    rx2 = ResourceReceiver()
    rx2.handle_frame(adv_frame, now_ms=1000, peer_sign_pub=b"\xaa" * 32)
    rx2.handle_frame(part_frames[0], now_ms=1010, peer_sign_pub=b"\xaa" * 32)
    rx2.handle_frame(part_frames[2], now_ms=1011, peer_sign_pub=b"\xaa" * 32)
    storage_key = b"\x55" * 32
    cp = rx2.export_checkpoint(bytes.fromhex(tr["resource_id"]), storage_key, b"\x77" * 12)

    rx3 = ResourceReceiver()
    rx3.import_checkpoint(cp, storage_key)
    out_resume, _ = rx3.handle_frame(adv_frame, now_ms=1050, peer_sign_pub=b"\xaa" * 32)
    # Re-create sender and handle resume ACCEPT -> should only send missing parts 1 and 3
    sender = ResourceSender.create(
        bytes.fromhex(tr["orig_payload_hex"]),
        kind=tr["kind"],
        link_mtu=tr["link_mtu"],
        expires_at=tr["expires_at"],
    )
    missing_frames = sender.handle_frame(out_resume[0], now_ms=1060)
    assert len(missing_frames) == 2

    # Adaptive window growth & halving on timeout
    assert sender.window == 2
    timeout_frames = sender.tick(now_ms=3000, rto_ms=1000)
    assert len(timeout_frames) == 2 and sender.window == 2

    # Raw DEFLATE error handling: trailing bytes and expansion limit
    comp = compress_raw_deflate(b"hello " * 50)
    assert decompress_raw_deflate(comp, 300) == b"hello " * 50
    with pytest.raises(ProtocolError):
        decompress_raw_deflate(comp + b"\x00", 300)
    with pytest.raises(ProtocolError):
        decompress_raw_deflate(comp, 10)
    with pytest.raises(ProtocolError):
        decompress_raw_deflate(comp[:-2], 300)
