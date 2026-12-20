"""Block reward schedules — SPEC/features/chain-rewards.md."""

from __future__ import annotations

from dataclasses import dataclass
from typing import Any, Dict, Mapping, Optional, Union

from .canonical import MAX_SAFE_INT

__all__ = [
    "RewardSchedule",
    "parse_reward_schedule",
    "legacy_schedule_report",
    "NAMED_SCHEDULES",
]

BPS = 10_000

NAMED_SCHEDULES: Dict[str, Dict[str, Any]] = {
    "fixed": {"kind": "fixed", "initial": 1},
    "halving": {"kind": "halving", "initial": 50, "interval": 4},
    "tail": {"kind": "tail", "initial": 50, "interval": 4, "tail": 1},
    "linear": {"kind": "linear", "initial": 20, "decay": 2, "floor": 1},
    "geometric": {"kind": "geometric", "initial": 100, "decay_bps": 1000, "floor": 1},
}

_KIND_KEYS: Dict[str, frozenset] = {
    "fixed": frozenset({"kind", "initial", "cap"}),
    "halving": frozenset({"kind", "initial", "interval", "cap"}),
    "tail": frozenset({"kind", "initial", "interval", "tail", "cap"}),
    "linear": frozenset({"kind", "initial", "decay", "floor", "cap"}),
    "geometric": frozenset({"kind", "initial", "decay_bps", "floor", "cap"}),
}


def _is_int(value: Any) -> bool:
    return isinstance(value, int) and value is not True and value is not False


def checked_mul(a: int, b: int) -> Optional[int]:
    if a == 0 or b == 0:
        return 0
    if a > MAX_SAFE_INT // b:
        return None
    return a * b


def era(h: int, interval: int) -> int:
    return (h - 1) // interval


def legacy_schedule_report(reward: int) -> Dict[str, Any]:
    return {"kind": "legacy", "reward": reward}


@dataclass(frozen=True)
class RewardSchedule:
    normalized: Dict[str, Any]
    cap: Optional[int]

    def raw(self, h: int) -> int:
        kind = self.normalized["kind"]
        if kind == "fixed":
            return int(self.normalized["initial"])
        if kind == "halving":
            return self._raw_halving(h)
        if kind == "tail":
            return max(int(self.normalized["tail"]), self._raw_halving(h))
        if kind == "linear":
            return self._raw_linear(h)
        if kind == "geometric":
            return self._raw_geometric(h)
        raise ValueError("invalid schedule kind")

    def _raw_halving(self, h: int) -> int:
        initial = int(self.normalized["initial"])
        interval = int(self.normalized["interval"])
        e = era(h, interval)
        if e >= 53:
            return 0
        return initial // (2**e)

    def _raw_linear(self, h: int) -> int:
        initial = int(self.normalized["initial"])
        decay = int(self.normalized["decay"])
        floor = int(self.normalized.get("floor", 0))
        delta = checked_mul(decay, h - 1)
        if delta is None:
            return floor
        if initial <= delta:
            return floor
        return max(floor, initial - delta)

    def _raw_geometric(self, h: int) -> int:
        initial = int(self.normalized["initial"])
        decay_bps = int(self.normalized["decay_bps"])
        floor = int(self.normalized.get("floor", 0))
        r = initial
        for _ in range(1, h):
            num = checked_mul(r, BPS - decay_bps)
            if num is None:
                return floor
            r = num // BPS
            if r < floor:
                return floor
        return max(floor, r)

    def mint(self, h: int, circulating_before: int) -> int:
        raw = self.raw(h)
        if self.cap is None:
            return raw
        room = self.cap - circulating_before
        if room <= 0:
            return 0
        return min(raw, room)


def _normalize_object(
    obj: Mapping[str, Any], genesis_supply: int
) -> RewardSchedule:
    kind = obj.get("kind")
    if not isinstance(kind, str) or kind not in _KIND_KEYS:
        raise ValueError("unknown reward schedule kind")
    allowed = _KIND_KEYS[kind]
    for key in obj:
        if key not in allowed:
            raise ValueError(f"unknown reward schedule key: {key}")
    cap: Optional[int] = None
    if "cap" in obj:
        cap = obj["cap"]
        if not _is_int(cap) or cap < genesis_supply or cap > MAX_SAFE_INT:
            raise ValueError("cap out of range")
    initial = obj["initial"]
    if not _is_int(initial) or not (0 <= initial <= MAX_SAFE_INT):
        raise ValueError("initial out of range")
    normalized: Dict[str, Any] = {"kind": kind, "initial": initial}
    if cap is not None:
        normalized["cap"] = cap
    if kind == "halving":
        interval = obj["interval"]
        if not _is_int(interval) or interval < 1:
            raise ValueError("interval must be >= 1")
        normalized["interval"] = interval
    elif kind == "tail":
        interval = obj["interval"]
        tail = obj["tail"]
        if not _is_int(interval) or interval < 1:
            raise ValueError("interval must be >= 1")
        if not _is_int(tail) or tail < 0:
            raise ValueError("tail must be >= 0")
        normalized["interval"] = interval
        normalized["tail"] = tail
    elif kind == "linear":
        decay = obj["decay"]
        if not _is_int(decay) or decay < 0:
            raise ValueError("decay must be >= 0")
        normalized["decay"] = decay
        if "floor" in obj:
            floor = obj["floor"]
            if not _is_int(floor) or floor < 0:
                raise ValueError("floor must be >= 0")
            normalized["floor"] = floor
    elif kind == "geometric":
        decay_bps = obj["decay_bps"]
        if not _is_int(decay_bps) or not (0 <= decay_bps <= 9999):
            raise ValueError("decay_bps out of range")
        normalized["decay_bps"] = decay_bps
        if "floor" in obj:
            floor = obj["floor"]
            if not _is_int(floor) or floor < 0:
                raise ValueError("floor must be >= 0")
            normalized["floor"] = floor
    sched = RewardSchedule(normalized=normalized, cap=cap)
    if sched.raw(1) > MAX_SAFE_INT:
        raise ValueError("schedule overflow")
    return sched


def parse_reward_schedule(
    value: Union[str, Mapping[str, Any]], genesis_supply: int
) -> RewardSchedule:
    if isinstance(value, str):
        if value not in NAMED_SCHEDULES:
            raise ValueError("unknown reward schedule name")
        value = NAMED_SCHEDULES[value]
    if not isinstance(value, Mapping):
        raise ValueError("reward_schedule must be an object or name")
    return _normalize_object(dict(value), genesis_supply)