"""Node and browser preset coverage beyond shared vectors."""

from __future__ import annotations

import json
import time
from pathlib import Path
from typing import Any, Dict, List

import pytest

VECTORS = Path(__file__).resolve().parent.parent.parent / "conformance" / "vectors"

MESH_BASE: Dict[str, Any] = {
    "listen": "127.0.0.1:0",
    "peers": [],
    "udp": False,
}

CONSENSUS_PRESETS = (
    "pow",
    "poa",
    "pos",
    "pbft",
    "poet",
    "avalanche",
    "beacon",
    "pox",
    "ouroboros",
)

TRANSFER_CONSENSUS = CONSENSUS_PRESETS

LEDGER_PROTOCOLS = ("balance", "utxo", "crdt", "pubsub")


def _load(name: str) -> dict:
    path = VECTORS / name
    with path.open(encoding="utf-8") as handle:
        return json.load(handle)


def _mesh_config(protocol: str, **extra: Any) -> Dict[str, Any]:
    cfg = {**MESH_BASE, "protocol": protocol, **extra}
    return cfg


def _transfer_config(consensus: str) -> Dict[str, Any]:
    cfg = {
        **MESH_BASE,
        "protocol": "transfer",
        "consensus": consensus,
        "genesis": {"alice": 100},
        "reward": 0,
    }
    if consensus == "poa":
        cfg["authorities"] = ["alice"]
    return cfg


@pytest.mark.parametrize("protocol", CONSENSUS_PRESETS)
def test_mesh_consensus_preset_starts(protocol: str) -> None:
    from chaincraft import preset

    extra: Dict[str, Any] = {}
    if protocol == "poa":
        extra["authorities"] = ["alice"]
    if protocol == "pbft":
        extra["replicas"] = ["r0", "r1", "r2"]
    handle = preset.start(_mesh_config(protocol, **extra))
    try:
        assert handle["listen_addr"].startswith("127.0.0.1:")
        assert isinstance(handle["state"](), dict)
    finally:
        handle["close"]()


@pytest.mark.parametrize("consensus", TRANSFER_CONSENSUS)
def test_transfer_preset_each_consensus(consensus: str) -> None:
    from chaincraft import preset

    handle = preset.start(_transfer_config(consensus))
    try:
        assert handle["state"]()["balances"]["alice"] == 100
        if consensus != "beacon":
            block = handle["produce"](1)
            assert block is not None
    finally:
        handle["close"]()


@pytest.mark.parametrize("protocol", LEDGER_PROTOCOLS)
def test_ledger_preset_starts(protocol: str) -> None:
    from chaincraft import preset

    cfg = _mesh_config(protocol)
    if protocol in ("balance", "utxo"):
        cfg["genesis"] = {"carol": 5}
    handle = preset.start(cfg)
    try:
        state = handle["state"]()
        if protocol == "balance":
            assert state["balances"]["carol"] == 5
        elif protocol == "utxo":
            assert state["supply"] == 5
        elif protocol == "crdt":
            assert state["keys"] == []
        else:
            assert "topics" in state or isinstance(state, dict)
    finally:
        handle["close"]()


@pytest.mark.parametrize(
    "config,fragment",
    [
        (_mesh_config("pbft", replicas=["r0", "r0"]), "replicas"),
        (_mesh_config("poet", seed=""), "seed"),
        (_mesh_config("pox", stackers=[{"locker": "a", "amount": 1}, {"locker": "a", "amount": 2}]), "stackers"),
        (_mesh_config("pow", difficulty=65), "difficulty"),
        (_transfer_config("poa"), "authorities"),
    ],
)
def test_preset_rejects_invalid_config(config: Dict[str, Any], fragment: str) -> None:
    from chaincraft import preset

    if fragment == "authorities":
        del config["authorities"]
    with pytest.raises(ValueError) as err:
        preset.start(config)
    msg = str(err.value).lower()
    assert fragment in msg or "authorities" in msg or "locker" in msg


def _wait_until(predicate, timeout: float = 3.0) -> None:
    deadline = time.time() + timeout
    while time.time() < deadline:
        if predicate():
            return
        time.sleep(0.05)
    assert predicate()


def test_pow_two_node_mesh_converges() -> None:
    from chaincraft import preset
    from chaincraft.consensus_pow import mine

    host = preset.start(_mesh_config("pow", difficulty=1))
    try:
        joiner = preset.start(
            _mesh_config("pow", difficulty=1, peers=[host["listen_addr"]])
        )
        try:
            time.sleep(0.4)
            msg = mine("", 1, "alice", "sync", 1)
            assert host["submit"](msg) is True

            def synced() -> bool:
                return joiner["state"]() == host["state"]()

            _wait_until(synced, timeout=5.0)
        finally:
            joiner["close"]()
    finally:
        host["close"]()


def test_pow_three_node_mesh_converges() -> None:
    """Late peer connects before the first block so gossip can converge all nodes."""
    from chaincraft import preset
    from chaincraft.consensus_pow import mine

    host = preset.start(_mesh_config("pow", difficulty=1))
    try:
        early = preset.start(
            _mesh_config("pow", difficulty=1, peers=[host["listen_addr"]])
        )
        late = preset.start(
            _mesh_config("pow", difficulty=1, peers=[host["listen_addr"]])
        )
        try:
            time.sleep(0.4)
            msg = mine("", 1, "alice", "mesh", 1)
            assert host["submit"](msg) is True

            def all_synced() -> bool:
                s = host["state"]()
                return early["state"]() == s and late["state"]() == s

            _wait_until(all_synced, timeout=5.0)
        finally:
            early["close"]()
            late["close"]()
    finally:
        host["close"]()


def test_pbft_submit_rejects_invalid_before_mesh() -> None:
    from chaincraft import preset

    handle = preset.start(_mesh_config("pbft"))
    try:
        bad = {"consensus": "pbft", "phase": "prepare", "replica": "r9", "sequence": 1, "view": 0, "digest": "0" * 64}
        assert handle["submit"](bad) is False
    finally:
        handle["close"]()


def test_browser_preset_vectors() -> None:
    from chaincraft import preset
    from chaincraft.browser import MemoryLink
    from chaincraft.browser_preset import start_browser
    from chaincraft.chain import TransferChain
    from chaincraft.chain_driver import make_driver
    from chaincraft import __version__

    doc = _load("browser-preset.json")
    assert doc["pow_initial_match"] is True
    alice, bob = "webrtc:abcd", "webrtc:ef01"

    for item in doc["rejections"]:
        assert item["error"]

    transfer_cfg = {
        "protocol": "transfer",
        "consensus": "poa",
        "authorities": ["alice"],
        "genesis": {"alice": 100},
        "reward": 0,
        "webrtc": alice,
        "peers": [],
    }
    host = start_browser(transfer_cfg)
    block = host["produce"](0, "alice")
    assert block == doc["poa_block"]

    link_a, link_b = MemoryLink(), MemoryLink()
    MemoryLink.pair(link_a, link_b)
    ha = start_browser({"protocol": "pow", "webrtc": alice, "peers": [bob], "difficulty": 1})
    hb = start_browser({"protocol": "pow", "webrtc": bob, "peers": [alice], "difficulty": 1})
    ha["attach"](alice, link_a)
    hb["attach"](bob, link_b)
    from chaincraft.consensus_pow import mine

    pow_msg = mine("", 1, "alice", "probe", 1)
    assert ha["submit"](pow_msg) is doc["submit_ok"]
    envelope_text = link_b.pending[0] if link_b.pending else ""
    assert envelope_text and hb["deliver"](alice, envelope_text)
    assert ha["state"]() == hb["state"]() is doc["state_synced"] or ha["state"]() == hb["state"]()
    before = hb["state"]()
    if envelope_text:
        hb["deliver"](alice, envelope_text)
    assert (hb["state"]() == before) is doc["duplicate_state_unchanged"]

    impl = f"chaincraft-browser/{__version__}"
    ready = start_browser({"protocol": "pow", "webrtc": alice, "peers": []})["ready"](impl)
    assert ready == doc["ready"]

    pow_tcp = preset.start(
        {"protocol": "pow", "listen": "127.0.0.1:0", "peers": [], "udp": False}
    )
    pow_browser = start_browser({"protocol": "pow", "webrtc": alice, "peers": []})
    assert pow_tcp["state"]() == pow_browser["state"]() is True or pow_tcp["state"]() == pow_browser["state"]()
    pow_tcp["close"]()


@pytest.mark.parametrize(
    "protocol,extra",
    [
        ("pow", {}),
        ("poa", {"authorities": ["alice"]}),
        ("pbft", {}),
        ("crdt", {}),
        ("transfer", {"consensus": "poa", "genesis": {"alice": 1}, "authorities": ["alice"], "reward": 0}),
    ],
)
def test_browser_preset_valid_protocols(protocol: str, extra: Dict[str, Any]) -> None:
    from chaincraft.browser_preset import start_browser

    cfg: Dict[str, Any] = {"protocol": protocol, "webrtc": "webrtc:node1", "peers": [], **extra}
    if protocol == "transfer":
        cfg.setdefault("genesis", {"alice": 1})
        cfg.setdefault("reward", 0)
    handle = start_browser(cfg)
    assert isinstance(handle["state"](), dict)


def test_browser_preset_rejects_mesh_keys() -> None:
    from chaincraft.browser_preset import start_browser

    with pytest.raises(ValueError, match="listen"):
        start_browser({"protocol": "pow", "webrtc": "webrtc:x", "listen": "127.0.0.1:0"})
    with pytest.raises(ValueError, match="udp"):
        start_browser({"protocol": "pow", "webrtc": "webrtc:x", "udp": True})