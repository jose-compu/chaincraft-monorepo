"""Reticulum-style channel — SPEC/features/channel-reticulum.md."""

from __future__ import annotations

import hashlib
import math
import re
from typing import Any, Dict, List, Optional, Tuple

from . import box
from .adapters import AdapterBus, AdapterChannel
from .canonical import CanonicalError, canonical_json, parse_json
from .envelope import ProtocolError

__all__ = [
    "MAX_PACKET_BYTES",
    "DEFAULT_MAX_CHUNKS",
    "DEFAULT_MAX_FILE_BYTES",
    "MSG_AAD",
    "FILE_AAD",
    "reticulum_bus",
    "ReticulumChannel",
    "AutoDirectory",
    "seal_message",
    "open_message",
    "split_file",
    "FileBuffer",
    "open_file",
    "route",
    "parse_fragment",
]

MAX_PACKET_BYTES = 512
DEFAULT_MAX_CHUNKS = 32
DEFAULT_MAX_FILE_BYTES = 4096
MSG_AAD = b"channel.reticulum.msg"
FILE_AAD = b"channel.reticulum.file"

_HEX64 = re.compile(r"^[0-9a-f]{64}$")
_HEX32 = re.compile(r"^[0-9a-f]{32}$")
_HEX = re.compile(r"^[0-9a-f]+$")
_FRAGMENT_KEYS = frozenset({"count", "id", "index", "payload"})
_SEGMENTS = frozenset({"auto", "rnode"})


def reticulum_bus() -> AdapterBus:
    return AdapterBus("reticulum", MAX_PACKET_BYTES)


ReticulumChannel = AdapterChannel


def _slice_cap(max_chunks: int) -> int:
    if max_chunks < 1:
        raise ProtocolError("max_chunks must be at least 1")
    digit_width = len(str(max_chunks))
    overhead = 104 + 2 * digit_width
    cap = (MAX_PACKET_BYTES - overhead) // 2
    if cap < 1:
        raise ProtocolError("slice_cap must be at least 1")
    return cap


def seal_message(
    plaintext: bytes,
    nonce: bytes,
    recipient_public: bytes,
    sender_secret: bytes,
) -> bytes:
    return box.seal(plaintext, nonce, recipient_public, sender_secret, MSG_AAD)


def open_message(
    sealed: bytes,
    sender_public: bytes,
    recipient_secret: bytes,
) -> Optional[bytes]:
    return box.open_box(sealed, sender_public, recipient_secret, MSG_AAD)


def open_file(
    sealed: bytes,
    sender_public: bytes,
    recipient_secret: bytes,
) -> Optional[bytes]:
    return box.open_box(sealed, sender_public, recipient_secret, FILE_AAD)


def split_file(
    file_body: bytes,
    nonce: bytes,
    recipient_public: bytes,
    sender_secret: bytes,
    max_chunks: int = DEFAULT_MAX_CHUNKS,
    max_file: int = DEFAULT_MAX_FILE_BYTES,
) -> List[bytes]:
    if max_file < 1:
        raise ProtocolError("max_file must be at least 1")
    if not file_body:
        raise ProtocolError("empty file")
    if len(file_body) > max_file:
        raise ProtocolError("file exceeds max_file")
    slice_cap = _slice_cap(max_chunks)
    sealed = box.seal(file_body, nonce, recipient_public, sender_secret, FILE_AAD)
    frag_id = hashlib.sha256(sealed).hexdigest()
    n_frags = math.ceil(len(sealed) / slice_cap)
    if n_frags > max_chunks:
        raise ProtocolError("file needs too many chunks")
    out: List[bytes] = []
    for index in range(n_frags):
        chunk = sealed[index * slice_cap : (index + 1) * slice_cap]
        payload_hex = chunk.hex()
        obj = {
            "count": n_frags,
            "id": frag_id,
            "index": index,
            "payload": payload_hex,
        }
        text = canonical_json(obj)
        raw = text.encode("utf-8")
        if len(raw) > MAX_PACKET_BYTES:
            raise ProtocolError("fragment datagram too large")
        out.append(raw)
    return out


def parse_fragment(datagram: bytes) -> Dict[str, Any]:
    if len(datagram) > MAX_PACKET_BYTES:
        raise ProtocolError("datagram too large")
    try:
        text = datagram.decode("utf-8")
    except UnicodeDecodeError as exc:
        raise ProtocolError("datagram is not UTF-8") from exc
    if any(ch.isspace() for ch in text):
        raise ProtocolError("datagram contains whitespace")
    try:
        obj = parse_json(text)
    except CanonicalError as exc:
        raise ProtocolError(str(exc)) from exc
    if canonical_json(obj) != text:
        raise ProtocolError("datagram is not canonical JSON")
    if not isinstance(obj, dict):
        raise ProtocolError("fragment must be a JSON object")
    keys = set(obj.keys())
    if keys != _FRAGMENT_KEYS:
        raise ProtocolError("fragment keys must be count, id, index, payload")
    count = obj["count"]
    index = obj["index"]
    frag_id = obj["id"]
    payload = obj["payload"]
    if count is True or count is False or not isinstance(count, int):
        raise ProtocolError("count must be an integer")
    if index is True or index is False or not isinstance(index, int):
        raise ProtocolError("index must be an integer")
    if count < 1:
        raise ProtocolError("count must be at least 1")
    if index < 0 or index >= count:
        raise ProtocolError("index out of range")
    if not isinstance(frag_id, str) or _HEX64.fullmatch(frag_id) is None:
        raise ProtocolError("id must be 64 lowercase hex characters")
    if not isinstance(payload, str) or not payload or _HEX.fullmatch(payload) is None:
        raise ProtocolError("payload must be non-empty lowercase hex")
    if len(payload) % 2 != 0:
        raise ProtocolError("payload hex length must be even")
    return {
        "count": count,
        "id": frag_id,
        "index": index,
        "payload": payload,
    }


class FileBuffer:
    def __init__(self) -> None:
        self._sets: Dict[str, Dict[str, Any]] = {}

    def push(self, datagram: bytes) -> Optional[bytes]:
        frag = parse_fragment(datagram)
        frag_id = frag["id"]
        count = frag["count"]
        index = frag["index"]
        payload_hex = frag["payload"]
        slice_bytes = bytes.fromhex(payload_hex)

        state = self._sets.get(frag_id)
        if state is None:
            state = {"count": count, "parts": {}}
            self._sets[frag_id] = state
        elif state["count"] != count:
            raise ProtocolError("conflicting fragment count for id")
        parts: Dict[int, bytes] = state["parts"]
        if index in parts:
            if parts[index] == slice_bytes:
                return None
            raise ProtocolError("conflicting fragment payload for index")
        parts[index] = slice_bytes
        if len(parts) < count:
            return None
        body = b"".join(parts[i] for i in range(count))
        del self._sets[frag_id]
        if hashlib.sha256(body).hexdigest() != frag_id:
            return None
        return body


class AutoDirectory:
    def __init__(self) -> None:
        self._by_segment: Dict[str, Dict[str, str]] = {
            "auto": {},
            "rnode": {},
        }

    def announce(self, segment: str, destination_hex: str, public_hex: str) -> None:
        if segment not in _SEGMENTS:
            raise ProtocolError("segment must be auto or rnode")
        if _HEX32.fullmatch(destination_hex) is None:
            raise ProtocolError("destination must be 32 lowercase hex")
        if _HEX64.fullmatch(public_hex) is None:
            raise ProtocolError("public must be 64 lowercase hex")
        self._by_segment[segment][destination_hex] = public_hex

    def discover(self, segment: str) -> List[Dict[str, str]]:
        if segment not in _SEGMENTS:
            raise ProtocolError("segment must be auto or rnode")
        items = [
            {"destination": dest, "public": pub}
            for dest, pub in sorted(self._by_segment[segment].items())
        ]
        return items


def route(
    directory: AutoDirectory,
    origin_segment: str,
    dest_hex: str,
) -> Dict[str, str]:
    if origin_segment not in _SEGMENTS:
        raise ProtocolError("segment must be auto or rnode")
    if _HEX32.fullmatch(dest_hex) is None:
        raise ProtocolError("destination must be 32 lowercase hex")
    auto_map = directory._by_segment["auto"]
    rnode_map = directory._by_segment["rnode"]
    if dest_hex in directory._by_segment[origin_segment]:
        return {"mode": "direct", "via": ""}
    other = "rnode" if origin_segment == "auto" else "auto"
    if dest_hex not in directory._by_segment[other]:
        return {"mode": "none", "via": ""}
    relay_candidates: List[str] = []
    for relay_hash, auto_pub in auto_map.items():
        if relay_hash == dest_hex:
            continue
        rnode_pub = rnode_map.get(relay_hash)
        if rnode_pub is None or rnode_pub != auto_pub:
            continue
        relay_candidates.append(relay_hash)
    if not relay_candidates:
        return {"mode": "none", "via": ""}
    via = min(relay_candidates)
    return {"mode": "hop", "via": via}
