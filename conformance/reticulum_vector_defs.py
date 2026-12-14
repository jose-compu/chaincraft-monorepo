"""Vector builders for channel.reticulum — imported by generate_vectors.py."""

from __future__ import annotations

from typing import Any, Dict, List

from chaincraft import box, channel
from chaincraft.adapters import AdapterChannel
from chaincraft.envelope import ProtocolError
from chaincraft.hybrid import LinkMesh
from chaincraft.reticulum import (
    MAX_PACKET_BYTES,
    DEFAULT_MAX_CHUNKS,
    DEFAULT_MAX_FILE_BYTES,
    AutoDirectory,
    FileBuffer,
    open_file,
    open_message,
    reticulum_bus,
    route,
    seal_message,
    split_file,
)

ALICE_SECRET = bytes.fromhex(
    "77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a"
)
ALICE_PUBLIC = bytes.fromhex(
    "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a"
)
BOB_SECRET = bytes.fromhex(
    "5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb"
)
BOB_PUBLIC = bytes.fromhex(
    "de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f"
)


def channel_reticulum_vectors(header) -> Dict[str, Any]:
    parse_cases: List[Dict[str, Any]] = []
    for name, raw, ok, scheme, canonical, cap in [
        (
            "zeros",
            "reticulum:00000000000000000000000000000000",
            True,
            "reticulum",
            "reticulum:00000000000000000000000000000000",
            "reticulum",
        ),
        (
            "mixed hex",
            "reticulum:0123456789abcdef0123456789abcdef",
            True,
            "reticulum",
            "reticulum:0123456789abcdef0123456789abcdef",
            "reticulum",
        ),
        (
            "upper scheme",
            "Reticulum:00000000000000000000000000000000",
            False,
            "",
            "",
            "",
        ),
        ("upper hex", "reticulum:0000000000000000000000000000000A", False, "", "", ""),
        ("31 hex", "reticulum:0000000000000000000000000000000", False, "", "", ""),
        ("33 hex", "reticulum:000000000000000000000000000000000", False, "", "", ""),
        ("empty", "reticulum:", False, "", "", ""),
        (
            "authority",
            "reticulum://00000000000000000000000000000000",
            False,
            "",
            "",
            "",
        ),
        (
            "userinfo",
            "reticulum:user@00000000000000000000000000000000",
            False,
            "",
            "",
            "",
        ),
        ("query", "reticulum:00000000000000000000000000000000?x", False, "", "", ""),
        ("fragment", "reticulum:00000000000000000000000000000000#x", False, "", "", ""),
        (
            "trailing slash",
            "reticulum:00000000000000000000000000000000/",
            False,
            "",
            "",
            "",
        ),
        (
            "auto path",
            "reticulum:00000000000000000000000000000000/auto",
            False,
            "",
            "",
            "",
        ),
        (
            "rnode path",
            "reticulum:00000000000000000000000000000000/rnode",
            False,
            "",
            "",
            "",
        ),
        ("meshtastic shape", "reticulum:!00000001", False, "", "", ""),
    ]:
        got = channel.parse_address(raw)
        parse_cases.append(
            {
                "name": name,
                "input": raw,
                "ok": ok,
                "scheme": scheme,
                "canonical": canonical,
                "cap": cap,
            }
        )
        assert got == {
            "ok": ok,
            "scheme": scheme,
            "canonical": canonical,
            "cap": cap,
        }, name

    connect = []
    for name, raw, allowed in [
        ("ok", "reticulum:00000000000000000000000000000000", True),
        ("reject", "reticulum:ZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ", False),
    ]:
        connect.append(
            {"name": name, "input": raw, "allowed": channel.is_connect_allowed(raw)}
        )
        assert connect[-1]["allowed"] is allowed

    bus = reticulum_bus()
    peers = {"a": AdapterChannel(bus), "b": AdapterChannel(bus)}
    addr_a = "reticulum:00000000000000000000000000000001"
    addr_a2 = "reticulum:00000000000000000000000000000002"
    addr_b = "reticulum:00000000000000000000000000000003"
    payload = "ab"
    max_ok = "ab" + ("00" * (MAX_PACKET_BYTES - 1))
    over = "00" * (MAX_PACKET_BYTES + 1)
    odd = "abc"
    upper = "AB"
    exchange_steps: List[Dict[str, Any]] = []

    def snap() -> Dict[str, Any]:
        return {
            "a_inbox": peers["a"].inbox(),
            "a_listen": peers["a"].listen_addr,
            "b_inbox": peers["b"].inbox(),
            "b_listen": peers["b"].listen_addr,
        }

    for op in [
        ("listen", "a", addr_a, None),
        ("listen", "b", addr_b, None),
        ("dial", "a", addr_b, None),
        ("send", "a", addr_b, payload),
        ("recv", "b", None, None),
        ("close", "b", None, None),
        ("send", "a", addr_b, payload),
    ]:
        kind = op[0]
        who = op[1]
        actor = peers[who]
        step: Dict[str, Any] = {"op": kind, "who": who}
        if kind == "listen":
            step["addr"] = op[2]
            step["ok"] = actor.listen(op[2])
        elif kind == "dial":
            step["addr"] = op[2]
            step["ok"] = actor.dial(op[2])
        elif kind == "send":
            step["addr"] = op[2]
            step["data"] = op[3]
            step["ok"] = actor.send(op[2], op[3])
        elif kind == "recv":
            step["returned"] = actor.recv()
        elif kind == "close":
            actor.close()
        exchange_steps.append(step)
        step.update(snap())

    separate_bus = reticulum_bus()
    ca = AdapterChannel(separate_bus)
    cb = AdapterChannel(separate_bus)
    ca.listen(addr_a)
    cb.listen(addr_a2)
    ca.send(addr_a2, payload)
    separate_inbox = cb.inbox()

    mesh = LinkMesh()
    join_ok = mesh.join(addr_a)

    payload_cases = []
    for name, hex_data, expect_ok in [
        ("512 ok", max_ok, True),
        ("513 reject", over, False),
        ("odd reject", odd, False),
        ("upper reject", upper, False),
    ]:
        ch = AdapterChannel(reticulum_bus())
        ch.listen(addr_a)
        got_ok = ch.send(addr_a, hex_data)
        assert got_ok is expect_ok, name
        payload_cases.append({"name": name, "hex": hex_data, "send_ok": got_ok})

    return {
        **header(
            "channel.reticulum",
            "SPEC/features/channel-reticulum.md",
            "Reticulum-style channel URI and in-memory bus.",
        ),
        "max_packet_bytes": MAX_PACKET_BYTES,
        "parse": parse_cases,
        "connect": connect,
        "exchange": exchange_steps,
        "separate_inbox": separate_inbox,
        "link_join": join_ok,
        "payload": payload_cases,
    }


def channel_reticulum_mesh_vectors(header) -> Dict[str, Any]:
    cases: List[Dict[str, Any]] = []
    dir1 = AutoDirectory()
    dir1.announce("auto", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", ALICE_PUBLIC.hex())
    dir1.announce("auto", "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", BOB_PUBLIC.hex())
    assert dir1.discover("rnode") == []
    assert len(dir1.discover("auto")) == 2
    dir1.announce("auto", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", BOB_PUBLIC.hex())
    assert dir1.discover("auto")[0]["public"] == BOB_PUBLIC.hex()
    try:
        dir1.discover("lan")
        bad_segment = False
    except ProtocolError:
        bad_segment = True
    cases.append(
        {
            "name": "discovery",
            "bad_segment": bad_segment,
            "auto_sorted": dir1.discover("auto"),
            "rnode_empty": dir1.discover("rnode") == [],
        }
    )

    nonce_msg = bytes(12)
    ping = b"ping"
    sealed = seal_message(ping, nonce_msg, BOB_PUBLIC, ALICE_SECRET)
    opened = open_message(sealed, ALICE_PUBLIC, BOB_SECRET)
    assert opened == ping
    wrong = open_message(sealed, BOB_PUBLIC, BOB_SECRET)
    cases.append(
        {
            "name": "seal_message",
            "ciphertext_hex": sealed.hex(),
            "opened_utf8": opened.decode("utf-8") if opened else None,
            "wrong_key": wrong is None,
        }
    )

    file_body = bytes([0x11]) * 300
    nonce_file = bytes([0x01]) * 12
    frags = split_file(file_body, nonce_file, BOB_PUBLIC, ALICE_SECRET)
    assert all(len(f) <= MAX_PACKET_BYTES for f in frags)
    buf = FileBuffer()
    sealed_file = None
    pushes = []
    order = list(range(len(frags)))
    order.reverse()
    frag_id = None
    for index in order:
        result = buf.push(frags[index])
        pushes.append({"index": index, "complete": result is not None})
        if result is not None:
            sealed_file = result
    import hashlib

    assert sealed_file is not None
    frag_id = hashlib.sha256(sealed_file).hexdigest()
    opened_file = open_file(sealed_file, ALICE_PUBLIC, BOB_SECRET)
    assert opened_file == file_body
    msg_on_file = open_message(sealed_file, ALICE_PUBLIC, BOB_SECRET)
    file_on_msg = open_file(sealed, ALICE_PUBLIC, BOB_SECRET)
    cases.append(
        {
            "name": "split_file",
            "fragment_id": frag_id,
            "fragment_count": len(frags),
            "pushes": pushes,
            "opened_len": len(opened_file) if opened_file else 0,
            "cross_aad_fail": msg_on_file is None and file_on_msg is None,
        }
    )

    buf2 = FileBuffer()
    buf2.push(frags[0])
    dup = buf2.push(frags[0])
    assert dup is None
    alt = bytearray(frags[0])
    alt[-2] ^= 0x01
    try:
        buf2.push(bytes(alt))
        conflict = False
    except ProtocolError:
        conflict = True
    bad_count = bytearray(frags[0])
    bad_count_str = bad_count.decode("utf-8").replace('"count":', '"count":99,', 1)
    try:
        buf2.push(bad_count_str.encode("utf-8"))
        count_conflict = False
    except ProtocolError:
        count_conflict = True
    cases.append(
        {
            "name": "fragment_rules",
            "dup_noop": True,
            "conflict_raises": conflict,
            "count_conflict_raises": count_conflict,
        }
    )

    rejects = []
    for name, fn in [
        ("empty file", lambda: split_file(b"", nonce_file, BOB_PUBLIC, ALICE_SECRET)),
        (
            "too large",
            lambda: split_file(
                bytes(DEFAULT_MAX_FILE_BYTES + 1),
                nonce_file,
                BOB_PUBLIC,
                ALICE_SECRET,
            ),
        ),
        (
            "max_chunks",
            lambda: split_file(
                file_body, nonce_file, BOB_PUBLIC, ALICE_SECRET, max_chunks=1
            ),
        ),
    ]:
        try:
            fn()
            rejects.append({"name": name, "ok": False})
        except (ProtocolError, ValueError):
            rejects.append({"name": name, "ok": True})

    route_dir = AutoDirectory()
    dest = "dddddddddddddddddddddddddddddddd"
    relay = "cccccccccccccccccccccccccccccccc"
    relay2 = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
    pub = ALICE_PUBLIC.hex()
    route_dir.announce("auto", dest, pub)
    route_dir.announce("auto", relay, pub)
    route_dir.announce("rnode", relay, pub)
    route_dir.announce("auto", relay2, pub)
    route_dir.announce("rnode", relay2, pub)
    route_dir.announce("rnode", dest, pub)
    r_direct = route(route_dir, "auto", dest)
    r_hop = route(route_dir, "auto", "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee")
    route_dir.announce("rnode", "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee", BOB_PUBLIC.hex())
    r_hop = route(route_dir, "auto", "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee")
    no_relay = AutoDirectory()
    no_relay.announce("rnode", "ffffffffffffffffffffffffffffffff", pub)
    r_none = route(no_relay, "auto", "ffffffffffffffffffffffffffffffff")
    mismatch = AutoDirectory()
    mismatch.announce("auto", relay, pub)
    mismatch.announce("rnode", relay, BOB_PUBLIC.hex())
    mismatch.announce("rnode", dest, pub)
    r_mismatch = route(mismatch, "auto", dest)
    two_relays = AutoDirectory()
    two_relays.announce("rnode", dest, pub)
    two_relays.announce("auto", relay, pub)
    two_relays.announce("rnode", relay, pub)
    two_relays.announce("auto", relay2, pub)
    two_relays.announce("rnode", relay2, pub)
    r_two = route(two_relays, "auto", dest)
    cases.append(
        {
            "name": "route",
            "direct": r_direct,
            "hop": r_hop,
            "none": r_none,
            "mismatch_none": r_mismatch,
            "two_relays": r_two,
        }
    )

    return {
        **header(
            "channel.reticulum.mesh",
            "SPEC/features/channel-reticulum.md",
            "Reticulum discovery, sealed messages, file chunks, and routing.",
        ),
        "cases": cases,
        "rejects": rejects,
        "keys": {
            "alice_secret": ALICE_SECRET.hex(),
            "alice_public": ALICE_PUBLIC.hex(),
            "bob_secret": BOB_SECRET.hex(),
            "bob_public": BOB_PUBLIC.hex(),
        },
    }
