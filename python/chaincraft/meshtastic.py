"""Meshtastic LoRa channel and envelope fragments — SPEC/features/channel-meshtastic.md."""

from __future__ import annotations

import math
import re
from typing import Any, Dict, List, Optional, Tuple

from .adapters import AdapterBus, AdapterChannel
from .canonical import CanonicalError, canonical_json
from .envelope import Envelope, ProtocolError

__all__ = [
    "DATA_PAYLOAD_LEN",
    "MESHTASTIC_PORTNUM",
    "DEFAULT_MAX_FRAGMENTS",
    "DEFAULT_MAX_ENVELOPE_BYTES",
    "meshtastic_bus",
    "MeshtasticChannel",
    "parse_fragment",
    "split_envelope",
    "FragmentBuffer",
]

DATA_PAYLOAD_LEN = 237
MESHTASTIC_PORTNUM = 256
DEFAULT_MAX_FRAGMENTS = 16
DEFAULT_MAX_ENVELOPE_BYTES = 1024

_HEX64 = re.compile(r"^[0-9a-f]{64}$")
_HEX = re.compile(r"^[0-9a-f]+$")
_FRAGMENT_KEYS = frozenset({"count", "id", "index", "payload"})


def meshtastic_bus() -> AdapterBus:
    return AdapterBus("meshtastic", DATA_PAYLOAD_LEN)


MeshtasticChannel = AdapterChannel


def _slice_cap(max_count: int) -> int:
    if max_count < 1:
        raise ProtocolError("max_count must be at least 1")
    digit_width = len(str(max_count))
    overhead = 104 + 2 * digit_width
    cap = (DATA_PAYLOAD_LEN - overhead) // 2
    if cap < 1:
        raise ProtocolError("slice_cap must be at least 1")
    return cap


def split_envelope(
    body: bytes,
    max_count: int = DEFAULT_MAX_FRAGMENTS,
    max_envelope: int = DEFAULT_MAX_ENVELOPE_BYTES,
) -> List[bytes]:
    """Slice envelope bytes into fragment datagrams. Body must already be one envelope."""
    if max_envelope < 1:
        raise ProtocolError("max_envelope must be at least 1")
    slice_cap = _slice_cap(max_count)
    if not body:
        raise ProtocolError("empty envelope body")
    try:
        env = Envelope.parse(body)
    except ProtocolError as exc:
        raise ProtocolError("body is not an envelope") from exc
    if len(body) > max_envelope:
        raise ProtocolError("envelope exceeds max_envelope")
    n_frags = math.ceil(len(body) / slice_cap)
    if n_frags > max_count:
        raise ProtocolError("envelope needs too many fragments")
    out: List[bytes] = []
    for index in range(n_frags):
        chunk = body[index * slice_cap : (index + 1) * slice_cap]
        payload_hex = chunk.hex()
        obj = {
            "count": n_frags,
            "id": env.id,
            "index": index,
            "payload": payload_hex,
        }
        text = canonical_json(obj)
        raw = text.encode("utf-8")
        if len(raw) > DATA_PAYLOAD_LEN:
            raise ProtocolError("fragment datagram too large")
        out.append(raw)
    return out


def parse_fragment(datagram: bytes) -> Dict[str, Any]:
    """Parse one fragment datagram. Raises ProtocolError on rejection."""
    if len(datagram) > DATA_PAYLOAD_LEN:
        raise ProtocolError("datagram too large")
    try:
        text = datagram.decode("utf-8")
    except UnicodeDecodeError as exc:
        raise ProtocolError("datagram is not UTF-8") from exc
    if any(ch.isspace() for ch in text):
        raise ProtocolError("datagram contains whitespace")
    from .canonical import parse_json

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


class FragmentBuffer:
    def __init__(self) -> None:
        self._sets: Dict[str, Dict[str, Any]] = {}

    def push(self, datagram: bytes) -> Optional[bytes]:
        """Raises ProtocolError on a bad fragment. Returns body when complete."""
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
        try:
            env = Envelope.parse(body)
        except ProtocolError:
            return None
        if env.id != frag_id:
            return None
        return body