"""Sloth VDF — SPEC/features/crypto-vdf.md."""

from __future__ import annotations

P = 64106875808534963770974826322234655855469213855659218736479077548818158667371
_STEP_C = 0x9E3779B97F4A7C15
_EXP_RESIDUE = (P - 1) // 2
_EXP_SQRT = (P + 1) // 4

__all__ = ["P", "evaluate", "verify", "proof_to_hex", "hex_to_proof"]


def _is_residue(x: int) -> bool:
    return pow(x, _EXP_RESIDUE, P) == 1


def _sloth_step(x: int) -> int:
    u = (x + _STEP_C) % P
    if u == 0:
        return 0
    if _is_residue(u):
        r = pow(u, _EXP_SQRT, P)
        return P - r if (r & 1) else r
    r = pow(P - u, _EXP_SQRT, P)
    return r if (r & 1) else P - r


def _seed_int(seed: bytes) -> int:
    return int.from_bytes(seed, "big") % P


def evaluate(seed: bytes, t: int) -> int:
    if t < 1:
        raise ValueError("t must be a positive integer")
    x = _seed_int(seed)
    for _ in range(t):
        x = _sloth_step(x)
    return x


def verify(seed: bytes, t: int, proof: int) -> bool:
    try:
        if t < 1 or proof < 0 or proof >= P:
            return False
        x = _seed_int(seed)
        y = proof
        for _ in range(t):
            sq = (y * y) % P
            u = (-sq) % P if (y & 1) else sq
            y = (u - _STEP_C) % P
        return y == x
    except Exception:
        return False


def proof_to_hex(proof: int) -> str:
    if proof == 0:
        return "0"
    return format(proof, "x")


def hex_to_proof(text: str) -> int:
    return int(text, 16)
