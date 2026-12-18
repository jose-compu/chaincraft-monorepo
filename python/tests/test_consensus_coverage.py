"""Extra consensus engine coverage: twin convergence, mementos, and rejections."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any, Callable, Dict, List, Tuple

import pytest

from chaincraft.canonical import parse_json

VECTORS = Path(__file__).resolve().parent.parent.parent / "conformance" / "vectors"

ENGINE_VECTORS: Tuple[Tuple[str, str], ...] = (
    ("pow", "consensus-pow.json"),
    ("poa", "consensus-poa.json"),
    ("pos", "consensus-pos.json"),
    ("pbft", "consensus-pbft.json"),
    ("poet", "consensus-poet.json"),
    ("avalanche", "consensus-avalanche.json"),
    ("beacon", "consensus-beacon.json"),
    ("pox", "consensus-pox.json"),
    ("ouroboros", "consensus-ouroboros.json"),
    ("tendermint", "consensus-tendermint.json"),
    ("hotstuff", "consensus-hotstuff.json"),
)


def _load(name: str) -> dict:
    path = VECTORS / name
    if not path.exists():
        pytest.skip(f"{name} not generated")
    with path.open(encoding="utf-8") as handle:
        return json.load(handle)


def _make(engine: str) -> Any:
    doc_cache: Dict[str, dict] = {}

    def doc_for(vector: str) -> dict:
        if vector not in doc_cache:
            doc_cache[vector] = _load(vector)
        return doc_cache[vector]

    if engine == "pow":
        from chaincraft.consensus_pow import ProofOfWork

        difficulty = _load("consensus-pow.json")["difficulty"]
        return ProofOfWork(difficulty)
    if engine == "poa":
        from chaincraft.consensus_poa import ProofOfAuthority

        authorities = _load("consensus-poa.json")["authorities"]
        return ProofOfAuthority(authorities)
    if engine == "pos":
        from chaincraft.consensus_pos import ProofOfStake

        return ProofOfStake()
    if engine == "pbft":
        from chaincraft.consensus_pbft import PBFT

        return PBFT()
    if engine == "poet":
        from chaincraft.consensus_poet import ProofOfElapsedTime

        return ProofOfElapsedTime(_load("consensus-poet.json")["seed"])
    if engine == "avalanche":
        from chaincraft.consensus_avalanche import Avalanche

        return Avalanche("snowball")
    if engine == "beacon":
        from chaincraft.consensus_beacon import RandomnessBeacon

        return RandomnessBeacon()
    if engine == "pox":
        from chaincraft.consensus_pox import ProofOfTransfer

        doc = _load("consensus-pox.json")
        stackers = [(s["locker"], s["amount"]) for s in doc["stackers"]]
        return ProofOfTransfer(doc["seed"], doc["cycle_length"], stackers)
    if engine == "ouroboros":
        from chaincraft.consensus_ouroboros import Ouroboros

        doc = _load("consensus-ouroboros.json")
        stakeholders = [(s["id"], s["stake"], s["pk"]) for s in doc["stakeholders"]]
        return Ouroboros(doc["nonce"], doc["epoch_length"], stakeholders)
    if engine == "tendermint":
        from chaincraft.consensus_tendermint import Tendermint

        return Tendermint()
    if engine == "hotstuff":
        from chaincraft.consensus_hotstuff import HotStuff

        return HotStuff()
    raise AssertionError(engine)


def _avalanche_factory(case: dict) -> Any:
    from chaincraft.consensus_avalanche import Avalanche

    return Avalanche(case["steps"][0]["phase"])


def _replay_twin(steps: List[dict], factory: Callable[[], Any]) -> None:
    left = factory()
    right = factory()
    assert left.emit_state_memento().canonical_digest == right.emit_state_memento().canonical_digest
    for index, step in enumerate(steps):
        message = parse_json(step["message_json"])
        accepted = left.is_valid(message)
        assert accepted is step["accepted"], f"step {index}"
        assert right.is_valid(message) is accepted
        if accepted:
            left.add_message(message)
            right.add_message(message)
        assert left.state() == right.state(), f"step {index}"
        assert left.emit_state_memento().canonical_digest == right.emit_state_memento().canonical_digest


def _replay_params():
    params = []
    ids: List[str] = []
    for engine, vector in ENGINE_VECTORS:
        doc = _load(vector)
        for case in doc.get("replay", []):
            name = case.get("name", str(len(ids)))
            params.append((engine, case))
            ids.append(f"{engine}:{name}")
    return params, ids


_REPLAY_PARAMS, _REPLAY_IDS = _replay_params()


@pytest.mark.parametrize("engine,case", _REPLAY_PARAMS, ids=_REPLAY_IDS)
def test_replay_twin_convergence(engine: str, case: dict) -> None:
    if engine == "avalanche":
        factory = lambda: _avalanche_factory(case)  # noqa: E731
    else:
        factory = lambda e=engine: _make(e)  # noqa: E731
    _replay_twin(case["steps"], factory)


@pytest.mark.parametrize("engine", [e for e, _ in ENGINE_VECTORS])
def test_empty_memento_matches_pair(engine: str) -> None:
    a = _make(engine)
    b = _make(engine)
    da = a.emit_state_memento().canonical_digest
    db = b.emit_state_memento().canonical_digest
    assert da == db
    if engine != "pos":
        assert da
    assert a.is_merkelized() is True


@pytest.mark.parametrize("engine", [e for e, _ in ENGINE_VECTORS])
def test_rejects_non_object(engine: str) -> None:
    obj = _make(engine)
    for bad in (None, [], "", 1, True):
        assert obj.is_valid(bad) is False


@pytest.mark.parametrize("engine", [e for e, _ in ENGINE_VECTORS])
def test_rejects_wrong_consensus_tag(engine: str) -> None:
    obj = _make(engine)
    assert obj.is_valid({"consensus": "not-a-real-engine", "phase": "x"}) is False


def test_pbft_duplicate_prepare_does_not_double_count() -> None:
    from chaincraft.consensus_pbft import PBFT
    from chaincraft.object import merkle_digest

    obj = PBFT()
    digest = merkle_digest("hello")
    base = {
        "consensus": "pbft",
        "digest": digest,
        "sequence": 1,
        "view": 0,
    }
    pre = {
        **base,
        "phase": "pre-prepare",
        "replica": "r0",
        "value": "hello",
    }
    prep = {**base, "phase": "prepare", "replica": "r0"}
    assert obj.is_valid(pre) and obj.add_message(pre)
    assert obj.is_valid(prep) and obj.add_message(prep)
    assert obj.is_valid(prep) and obj.add_message(prep)
    assert obj.state()["prepares"] == 1


def test_pbft_unknown_replica_rejected() -> None:
    from chaincraft.consensus_pbft import PBFT
    from chaincraft.object import merkle_digest

    obj = PBFT()
    digest = merkle_digest("v")
    msg = {
        "consensus": "pbft",
        "phase": "prepare",
        "replica": "r9",
        "sequence": 1,
        "view": 0,
        "digest": digest,
    }
    assert obj.is_valid(msg) is False


def test_tendermint_wrong_height_round_ignored() -> None:
    from chaincraft.consensus_tendermint import Tendermint
    from chaincraft.object import merkle_digest

    obj = Tendermint()
    digest = merkle_digest("v")
    msg = {
        "consensus": "tendermint",
        "phase": "prevote",
        "replica": "r0",
        "height": 9,
        "round": 0,
        "digest": digest,
    }
    assert obj.is_valid(msg) is True
    before = obj.state()
    obj.add_message(msg)
    assert obj.state() == before


def test_pow_rejects_bad_work() -> None:
    from chaincraft.consensus_pow import ProofOfWork

    obj = ProofOfWork(4)
    msg = {
        "consensus": "pow",
        "height": 1,
        "id": "f" * 64,
        "miner": "alice",
        "nonce": 0,
        "parent": "",
        "payload": "x",
    }
    assert obj.is_valid(msg) is False


def test_avalanche_constructor_bounds() -> None:
    from chaincraft.consensus_avalanche import Avalanche

    with pytest.raises(ValueError):
        Avalanche("nope")
    with pytest.raises(ValueError):
        Avalanche("slush", k=0)
    with pytest.raises(ValueError):
        Avalanche("slush", k=2, alpha=1)


def test_hotstuff_empty_merkle_head_stable() -> None:
    from chaincraft.consensus_hotstuff import HotStuff

    a = HotStuff()
    b = HotStuff()
    assert a.get_state_digests() == b.get_state_digests()