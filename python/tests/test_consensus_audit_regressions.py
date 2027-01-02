"""Regression tests for consensus safety, soundness, and parity audit fixes (1.23.1)."""

from __future__ import annotations

import pytest

from chaincraft import crypto, vrf
from chaincraft.chain import TransferChain, block_id as chain_block_id
from chaincraft.consensus_avalanche import Avalanche
from chaincraft.consensus_ouroboros import Ouroboros, eligible
from chaincraft.consensus_pos import proposer_for
from chaincraft.consensus_tendermint import Tendermint
from chaincraft.object import merkle_digest


def test_tendermint_precommit_requires_current_round_polka() -> None:
    tm = Tendermint(["r0", "r1", "r2", "r3"])
    val = "block-a"
    digest = merkle_digest(val)

    # Round 0: propose + quorum prevotes locks on digest at round 0.
    tm.add_message({
        "consensus": "tendermint",
        "phase": "propose",
        "height": 1,
        "round": 0,
        "digest": digest,
        "replica": tm.proposer_for(1, 0),
        "value": val,
    })
    for r in ("r0", "r1", "r2"):
        tm.add_message({
            "consensus": "tendermint",
            "phase": "prevote",
            "height": 1,
            "round": 0,
            "digest": digest,
            "replica": r,
        })
    assert tm.locked_digest == digest
    assert tm.locked_round == 0

    # Timeout to round 1 (clears prevotes/precommits, retains lock from round 0).
    tm.add_message({"consensus": "tendermint", "phase": "tick", "height": 1, "round": 0})
    assert tm.round == 1

    # Round 1: propose the locked digest, send ZERO prevotes, try to precommit directly.
    tm.add_message({
        "consensus": "tendermint",
        "phase": "propose",
        "height": 1,
        "round": 1,
        "digest": digest,
        "replica": tm.proposer_for(1, 1),
        "value": val,
    })
    for r in ("r0", "r1", "r2"):
        tm.add_message({
            "consensus": "tendermint",
            "phase": "precommit",
            "height": 1,
            "round": 1,
            "digest": digest,
            "replica": r,
        })
    assert tm.decided == []
    assert tm.height == 1
    assert tm.state()["precommits"] == 0

    # After a real round-1 polka (quorum prevotes), precommits decide normally.
    for r in ("r0", "r1", "r2"):
        tm.add_message({
            "consensus": "tendermint",
            "phase": "prevote",
            "height": 1,
            "round": 1,
            "digest": digest,
            "replica": r,
        })
    assert tm.locked_round == 1
    for r in ("r0", "r1", "r2"):
        tm.add_message({
            "consensus": "tendermint",
            "phase": "precommit",
            "height": 1,
            "round": 1,
            "digest": digest,
            "replica": r,
        })
    assert len(tm.decided) == 1
    assert tm.decided[0] == {"digest": digest, "height": 1, "round": 1}
    assert tm.height == 2


def test_avalanche_snowball_requires_consecutive_rounds_not_cumulative_confidence() -> None:
    av = Avalanche(phase="snowball", k=2, alpha=2, beta=3)
    # Oscillating sequence: blue, red, blue, red, blue -> d[blue]=3, d[red]=2, never 3 consecutive.
    for color in ("blue", "red", "blue", "red", "blue"):
        av.add_message({"consensus": "avalanche", "op": "round", "votes": [color, color]})
    st = av.state()
    assert st["d"] == {"blue": 3, "red": 2}
    assert st["cnt"] == 1
    assert st["final"] is False

    # Failed round resets consecutive counter to 0.
    av.add_message({"consensus": "avalanche", "op": "round", "votes": ["blue", "red"]})
    assert av.state()["cnt"] == 0
    assert av.state()["final"] is False

    # Three consecutive blue rounds finalize.
    for _ in range(2):
        av.add_message({"consensus": "avalanche", "op": "round", "votes": ["blue", "blue"]})
        assert av.state()["final"] is False
    av.add_message({"consensus": "avalanche", "op": "round", "votes": ["blue", "blue"]})
    assert av.state()["cnt"] == 3
    assert av.state()["final"] is True


def test_ouroboros_get_state_digests_returns_tip_hash_and_eligible_guards() -> None:
    sk = bytes([7] * 32)
    _, _, pk = vrf.evaluate(b"probe", sk)
    pk_hex = pk.hex()
    nonce = "00" * 32
    ouro = Ouroboros(nonce, 4, [("alice", 10, pk_hex)])
    vrf_msg = ouro._vrf_message(0, nonce, 1, "alice")
    proof, output, _ = vrf.evaluate(vrf_msg, sk)
    block = {
        "consensus": "ouroboros",
        "slot": 1,
        "parent": "",
        "payload": "b1",
        "leader": "alice",
        "pk": pk_hex,
        "proof": proof.hex(),
        "output": output.hex(),
    }
    assert ouro.is_valid(block)
    ouro.add_message(block)
    digests = ouro.get_state_digests()
    assert len(digests) == 1
    assert isinstance(digests[0], str)
    assert digests[0] == ouro.state()["tip"]

    # eligible() rejects zero/negative stakes and wrong-length outputs.
    assert eligible(b"\x00" * 32, 0, 0) is False
    assert eligible(b"\x00" * 32, 0, 10) is False
    assert eligible(b"\x00" * 32, -1, 10) is False
    assert eligible(b"\x00" * 32, 5, -5) is False
    assert eligible(b"\x00" * 16, 10, 10) is False
    assert eligible(b"\xff" * 32, 10, 10) is True


def test_pos_proposer_for_large_stakes() -> None:
    large = (1 << 52)
    proposer = proposer_for(1, "seed-large", {"alice": large, "bob": large, "carol": large})
    assert proposer in ("alice", "bob", "carol")


def test_transfer_chain_rejects_height_skip_fork_hijack() -> None:
    sk = bytes([11] * 32)
    _, pk = crypto.sign(crypto.SCHNORR, b"\x00" * 32, sk)
    alice = pk.hex()
    chain = TransferChain({alice: 100})
    b1 = chain.produce(1, alice)
    assert b1 is not None
    b1_id = chain_block_id(b1["header"])
    assert chain.state()["height"] == 1

    # Craft a block claiming height=999 directly on top of height=1 parent.
    fake_header = dict(b1["header"])
    fake_header["height"] = 999
    fake_header["parent"] = b1_id
    fake_header["time"] = 2
    fake_block = {
        "chain": "transfer",
        "header": fake_header,
        "transactions": [],
        "proof": None,
    }
    assert chain.accept_block(fake_block) is False
    assert chain.state()["height"] == 1
    assert chain.state()["tip"] == b1_id
