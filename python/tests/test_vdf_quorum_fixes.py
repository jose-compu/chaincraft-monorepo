"""Regression tests for #170 (VDF delay soundness) and #171 (BFT quorum threshold)."""

from __future__ import annotations

from chaincraft import vdf
from chaincraft.consensus_hotstuff import HotStuff
from chaincraft.consensus_pbft import PBFT
from chaincraft.consensus_tendermint import Tendermint
from chaincraft.object import merkle_digest


def _collapsed_shortcut(seed: bytes, t: int) -> int:
    q = (vdf.P - 1) // 2
    x = int.from_bytes(seed, "big") % vdf.P
    if pow(x, q, vdf.P) != 1:
        x = (-x) % vdf.P
    return pow(x, pow((vdf.P + 1) // 4, t, q), vdf.P)


def test_vdf_rejects_collapsed_exponent_shortcut() -> None:
    for seed, t in ((b"demo", 16), (b"TestVDF", 8), (b"poet-round", 4)):
        real_proof = vdf.evaluate(seed, t)
        shortcut = _collapsed_shortcut(seed, t)
        assert real_proof != shortcut
        assert vdf.verify(seed, t, real_proof) is True
        assert vdf.verify(seed, t, shortcut) is False


def test_vdf_bijection_and_boundary_seeds() -> None:
    # Empty seed (x = 0) is no longer a fixed point at 0.
    empty_proof = vdf.evaluate(b"", 4)
    assert empty_proof != 0
    assert vdf.verify(b"", 4, empty_proof) is True
    assert vdf.verify(b"", 4, 0) is False

    # Boundary seed x = P - 1 exercises u = (x + 1) % P == 0.
    p_minus_1 = (vdf.P - 0x9E3779B97F4A7C15).to_bytes(32, "big")
    p_proof = vdf.evaluate(p_minus_1, 3)
    assert vdf.verify(p_minus_1, 3, p_proof) is True
    assert vdf.verify(p_minus_1, 3, (-p_proof) % vdf.P) is False
    assert vdf.verify(p_minus_1, 3, (p_proof + 1) % vdf.P) is False


def test_bft_quorum_strictly_above_two_thirds() -> None:
    for n in range(1, 13):
        replicas = [f"r{i}" for i in range(n)]
        expected = (2 * n) // 3 + 1
        assert Tendermint(replicas).quorum == expected
        assert PBFT(replicas).quorum == expected
        assert HotStuff(replicas).quorum == expected
        # Any two quorums must overlap by at least f + 1 honest replicas.
        f = (n - 1) // 3
        assert 2 * expected - n > f


def test_tendermint_n5_prevents_split_decision() -> None:
    replicas = [f"r{i}" for i in range(5)]

    def run(voters: list[str], value: str) -> list[str]:
        node = Tendermint(replicas)
        base = {
            "consensus": "tendermint",
            "height": 1,
            "round": 0,
            "digest": merkle_digest(value),
        }
        node.add_message({**base, "phase": "propose", "replica": "r0", "value": value})
        for phase in ("prevote", "precommit"):
            for r in voters:
                node.add_message({**base, "phase": phase, "replica": r})
        return [d["digest"] for d in node.decided]

    # Faulty proposer r0 + 2 honest voters (3 of 5) cannot decide on either side.
    assert run(["r0", "r1", "r2"], "A") == []
    assert run(["r0", "r3", "r4"], "B") == []
    # A safe quorum of 4 of 5 decides.
    assert run(["r0", "r1", "r2", "r3"], "A") == [merkle_digest("A")]


def test_pbft_and_hotstuff_n5_require_four_votes() -> None:
    replicas = [f"r{i}" for i in range(5)]
    digest = merkle_digest("A")

    pbft = PBFT(replicas)
    pbft.add_message(
        {
            "consensus": "pbft",
            "view": 0,
            "sequence": 1,
            "phase": "pre-prepare",
            "replica": "r0",
            "digest": digest,
            "value": "A",
        }
    )
    for r in ("r0", "r1", "r2"):
        pbft.add_message(
            {"consensus": "pbft", "view": 0, "sequence": 1, "phase": "prepare", "replica": r, "digest": digest}
        )
        pbft.add_message(
            {"consensus": "pbft", "view": 0, "sequence": 1, "phase": "commit", "replica": r, "digest": digest}
        )
    assert pbft.executed == []
    pbft.add_message(
        {"consensus": "pbft", "view": 0, "sequence": 1, "phase": "prepare", "replica": "r3", "digest": digest}
    )
    pbft.add_message(
        {"consensus": "pbft", "view": 0, "sequence": 1, "phase": "commit", "replica": "r3", "digest": digest}
    )
    assert len(pbft.executed) == 1

    hs = HotStuff(replicas)
    for phase in ("prepare", "pre-commit", "commit", "decide"):
        for r in ("r0", "r1", "r2"):
            msg = {"consensus": "hotstuff", "view": 0, "phase": phase, "replica": r, "digest": digest}
            if phase == "prepare" and r == "r0":
                msg["value"] = "A"
            hs.add_message(msg)
    assert hs.decided == []
