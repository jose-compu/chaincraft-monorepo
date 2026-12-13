"""Kademlia-style DHT table — SPEC/features/protocol-dht.md."""

from __future__ import annotations

import re
from typing import Any, Dict, List, Optional, Tuple

from .envelope import ProtocolError

__all__ = ["K", "MAX_VALUES", "MAX_VALUE_BYTES", "ID_HEX", "WIRE_TYPE", "DhtTable"]

K = 4
MAX_VALUES = 32
MAX_VALUE_BYTES = 256
ID_HEX = 64
WIRE_TYPE = "app.dht"

_HEX64 = re.compile(r"^[0-9a-f]{64}$")
_HEX_EVEN = re.compile(r"^[0-9a-f]*$")


def _parse_id(value: Any) -> Optional[bytes]:
    if not isinstance(value, str) or _HEX64.fullmatch(value) is None:
        return None
    return bytes.fromhex(value)


def _id_hex(raw: bytes) -> str:
    return raw.hex()


def _distance(a: bytes, b: bytes) -> int:
    out = 0
    for x, y in zip(a, b):
        out = (out << 8) | (x ^ y)
    return out


def _bucket_index(distance: int) -> Optional[int]:
    if distance == 0:
        return None
    return distance.bit_length() - 1


def _parse_hex_value(value: Any) -> Optional[bytes]:
    if not isinstance(value, str) or not value:
        return None
    if len(value) % 2 != 0 or _HEX_EVEN.fullmatch(value) is None:
        return None
    try:
        raw = bytes.fromhex(value)
    except ValueError:
        return None
    if not (1 <= len(raw) <= MAX_VALUE_BYTES):
        return None
    return raw


class DhtTable:
    def __init__(self, self_id: str) -> None:
        raw = _parse_id(self_id)
        if raw is None:
            raise ProtocolError("invalid self id")
        self._self = raw
        self._self_hex = self_id
        self._buckets: Dict[int, List[str]] = {}
        self._values: Dict[str, str] = {}
        self._last: Optional[Dict[str, Any]] = None

    def is_valid(self, message: Any) -> bool:
        return self._validate(message) is not None

    def receive(self, message: Any) -> None:
        parsed = self._validate(message)
        if parsed is None:
            return
        from_hex, op, data = parsed
        self._maybe_insert(from_hex)
        if op == "ping":
            self._last = {"op": "ping", "from": from_hex}
        elif op == "store":
            key_hex, value_hex = data
            self._values[key_hex] = value_hex
            self._last = {"op": "store", "key": key_hex}
        elif op == "find_node":
            target_hex = data
            nodes = self._closest(target_hex)
            self._last = {"op": "find_node", "target": target_hex, "nodes": nodes}
        elif op == "find_value":
            key_hex = data
            if key_hex in self._values:
                self._last = {
                    "op": "find_value",
                    "key": key_hex,
                    "value": self._values[key_hex],
                }
            else:
                nodes = self._closest(key_hex)
                self._last = {"op": "find_value", "key": key_hex, "nodes": nodes}

    def state(self) -> Dict[str, Any]:
        buckets = []
        for index in sorted(self._buckets):
            ids = self._buckets[index]
            if ids:
                buckets.append({"index": index, "ids": list(ids)})
        values = [
            {"key": key, "value": self._values[key]} for key in sorted(self._values)
        ]
        return {
            "self": self._self_hex,
            "buckets": buckets,
            "values": values,
            "last": self._last,
        }

    def _validate(self, message: Any) -> Optional[Tuple[str, str, Any]]:
        if not isinstance(message, dict) or message.get("app") != "dht":
            return None
        from_raw = _parse_id(message.get("from"))
        if from_raw is None or from_raw == self._self:
            return None
        from_hex = _id_hex(from_raw)
        op = message.get("op")
        if op == "ping":
            to_raw = _parse_id(message.get("to"))
            if to_raw is None or to_raw != self._self:
                return None
            return (from_hex, op, None)
        if op == "store":
            key_raw = _parse_id(message.get("key"))
            value_raw = _parse_hex_value(message.get("value"))
            if key_raw is None or value_raw is None:
                return None
            key_hex = _id_hex(key_raw)
            value_hex = value_raw.hex()
            if key_hex not in self._values and len(self._values) >= MAX_VALUES:
                return None
            return (from_hex, op, (key_hex, value_hex))
        if op == "find_node":
            target_raw = _parse_id(message.get("target"))
            if target_raw is None:
                return None
            return (from_hex, op, _id_hex(target_raw))
        if op == "find_value":
            key_raw = _parse_id(message.get("key"))
            if key_raw is None:
                return None
            return (from_hex, op, _id_hex(key_raw))
        return None

    def _maybe_insert(self, from_hex: str) -> None:
        from_raw = bytes.fromhex(from_hex)
        dist = _distance(self._self, from_raw)
        index = _bucket_index(dist)
        if index is None:
            return
        bucket = self._buckets.setdefault(index, [])
        if from_hex in bucket or len(bucket) >= K:
            return
        bucket.append(from_hex)

    def _closest(self, target_hex: str) -> List[str]:
        target = bytes.fromhex(target_hex)
        candidates: List[Tuple[int, str]] = []
        for ids in self._buckets.values():
            for node_hex in ids:
                node = bytes.fromhex(node_hex)
                if node == self._self:
                    continue
                candidates.append((_distance(target, node), node_hex))
        candidates.sort(key=lambda item: (item[0], item[1]))
        return [node_hex for _, node_hex in candidates[:K]]