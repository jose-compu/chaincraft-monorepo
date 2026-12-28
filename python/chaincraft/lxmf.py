"""LXMF store-and-forward messaging over channel.reticulum — SPEC/features/protocol-lxmf.md."""

from __future__ import annotations

import hashlib
import re
from typing import Any, Dict, List, Optional

from . import box, crypto
from .canonical import CanonicalError, canonical_bytes, canonical_json, parse_json
from .envelope import ProtocolError

__all__ = [
    "LXMF_AAD",
    "LXMF_RECEIPT_DOMAIN",
    "LXMF_STAMP_DOMAIN",
    "MAX_TITLE_BYTES",
    "MAX_CONTENT_BYTES",
    "MAX_STAMP_DIFFICULTY",
    "DEFAULT_PROPAGATION_CAPACITY",
    "leading_zero_bits",
    "stamp_hash",
    "verify_stamp",
    "mine_stamp",
    "compute_digest",
    "seal_lxmf",
    "verify_lxmf",
    "open_lxmf",
    "create_receipt",
    "verify_receipt",
    "PropagationNode",
]

LXMF_AAD = b"protocol.lxmf.envelope"
LXMF_RECEIPT_DOMAIN = b"protocol.lxmf.receipt"
LXMF_STAMP_DOMAIN = b"protocol.lxmf.stamp"
MAX_TITLE_BYTES = 128
MAX_CONTENT_BYTES = 4096
MAX_STAMP_DIFFICULTY = 24
DEFAULT_PROPAGATION_CAPACITY = 256

_HEX32 = re.compile(r"^[0-9a-f]{32}$")
_HEX64 = re.compile(r"^[0-9a-f]{64}$")
_HEX128 = re.compile(r"^[0-9a-f]{128}$")
_HEX_EVEN = re.compile(r"^(?:[0-9a-f]{2})+$")
_ENVELOPE_KEYS = frozenset(
    {
        "ciphertext",
        "destination",
        "digest",
        "sender_box_pub",
        "sender_sign_pub",
        "signature",
        "source",
        "stamp",
        "stamp_difficulty",
        "timestamp",
    }
)
_INNER_KEYS = frozenset({"content", "source", "timestamp", "title"})
_RECEIPT_KEYS = frozenset(
    {"delivered_at", "destination", "digest", "recipient_sign_pub", "signature"}
)


def _is_nonneg_int(val: Any) -> bool:
    return not isinstance(val, bool) and isinstance(val, int) and val >= 0


def leading_zero_bits(data: bytes) -> int:
    bits = 0
    for byte in data:
        if byte == 0:
            bits += 8
        else:
            for shift in range(7, -1, -1):
                if (byte >> shift) & 1:
                    return bits
                bits += 1
    return bits


def stamp_hash(digest_hex: str, stamp: int) -> bytes:
    if not isinstance(digest_hex, str) or _HEX64.fullmatch(digest_hex) is None:
        raise ProtocolError("digest must be 64 lowercase hex")
    if not _is_nonneg_int(stamp):
        raise ProtocolError("stamp must be a non-negative integer")
    raw = LXMF_STAMP_DOMAIN + b":" + digest_hex.encode("ascii") + b":" + str(stamp).encode("ascii")
    return hashlib.sha256(raw).digest()


def verify_stamp(digest_hex: str, stamp: int, difficulty: int) -> bool:
    if not isinstance(digest_hex, str) or _HEX64.fullmatch(digest_hex) is None:
        return False
    if not _is_nonneg_int(stamp) or not _is_nonneg_int(difficulty):
        return False
    if difficulty > MAX_STAMP_DIFFICULTY:
        return False
    if difficulty == 0:
        return True
    return leading_zero_bits(stamp_hash(digest_hex, stamp)) >= difficulty


def mine_stamp(digest_hex: str, difficulty: int, max_iters: int = 1_000_000) -> int:
    if not isinstance(digest_hex, str) or _HEX64.fullmatch(digest_hex) is None:
        raise ProtocolError("digest must be 64 lowercase hex")
    if not _is_nonneg_int(difficulty) or difficulty > MAX_STAMP_DIFFICULTY:
        raise ProtocolError("invalid stamp difficulty")
    if difficulty == 0:
        return 0
    for nonce in range(max_iters):
        if leading_zero_bits(stamp_hash(digest_hex, nonce)) >= difficulty:
            return nonce
    raise ProtocolError("stamp mining exceeded max_iters")


def compute_digest(
    source: str,
    destination: str,
    timestamp: int,
    sender_sign_pub: str,
    sender_box_pub: str,
    ciphertext: str,
) -> str:
    body = {
        "ciphertext": ciphertext,
        "destination": destination,
        "sender_box_pub": sender_box_pub,
        "sender_sign_pub": sender_sign_pub,
        "source": source,
        "timestamp": timestamp,
    }
    return hashlib.sha256(canonical_bytes(body)).hexdigest()


def seal_lxmf(
    source: str,
    destination: str,
    title: str,
    content: str,
    timestamp: int,
    nonce: bytes,
    sender_sign_sec: bytes,
    sender_box_sec: bytes,
    recipient_box_pub: bytes,
    stamp_difficulty: int = 0,
) -> Dict[str, Any]:
    if not isinstance(source, str) or _HEX32.fullmatch(source) is None:
        raise ProtocolError("source must be 32 lowercase hex")
    if not isinstance(destination, str) or _HEX32.fullmatch(destination) is None:
        raise ProtocolError("destination must be 32 lowercase hex")
    if not isinstance(title, str) or len(title.encode("utf-8")) > MAX_TITLE_BYTES:
        raise ProtocolError("title invalid or exceeds MAX_TITLE_BYTES")
    if not isinstance(content, str) or len(content.encode("utf-8")) > MAX_CONTENT_BYTES:
        raise ProtocolError("content invalid or exceeds MAX_CONTENT_BYTES")
    if not _is_nonneg_int(timestamp):
        raise ProtocolError("timestamp must be a non-negative integer")
    if not _is_nonneg_int(stamp_difficulty) or stamp_difficulty > MAX_STAMP_DIFFICULTY:
        raise ProtocolError("invalid stamp_difficulty")

    inner = {
        "content": content,
        "source": source,
        "timestamp": timestamp,
        "title": title,
    }
    sealed = box.seal(
        canonical_bytes(inner),
        nonce,
        recipient_box_pub,
        sender_box_sec,
        LXMF_AAD,
    )
    ciphertext_hex = sealed.hex()
    sender_box_pub_hex = box.public_key(sender_box_sec).hex()
    sender_sign_pub_hex = crypto.public_key(crypto.ED25519, sender_sign_sec).hex()
    digest_hex = compute_digest(
        source,
        destination,
        timestamp,
        sender_sign_pub_hex,
        sender_box_pub_hex,
        ciphertext_hex,
    )
    sig_bytes, _ = crypto.sign(crypto.ED25519, bytes.fromhex(digest_hex), sender_sign_sec)
    stamp = mine_stamp(digest_hex, stamp_difficulty)
    return {
        "ciphertext": ciphertext_hex,
        "destination": destination,
        "digest": digest_hex,
        "sender_box_pub": sender_box_pub_hex,
        "sender_sign_pub": sender_sign_pub_hex,
        "signature": sig_bytes.hex(),
        "source": source,
        "stamp": stamp,
        "stamp_difficulty": stamp_difficulty,
        "timestamp": timestamp,
    }


def verify_lxmf(envelope: Dict[str, Any], min_difficulty: int = 0) -> bool:
    if not isinstance(envelope, dict) or set(envelope.keys()) != _ENVELOPE_KEYS:
        return False
    source = envelope["source"]
    destination = envelope["destination"]
    digest_hex = envelope["digest"]
    sender_sign_pub = envelope["sender_sign_pub"]
    sender_box_pub = envelope["sender_box_pub"]
    signature = envelope["signature"]
    ciphertext = envelope["ciphertext"]
    timestamp = envelope["timestamp"]
    stamp = envelope["stamp"]
    difficulty = envelope["stamp_difficulty"]

    if not isinstance(source, str) or _HEX32.fullmatch(source) is None:
        return False
    if not isinstance(destination, str) or _HEX32.fullmatch(destination) is None:
        return False
    if not isinstance(digest_hex, str) or _HEX64.fullmatch(digest_hex) is None:
        return False
    if not isinstance(sender_sign_pub, str) or _HEX64.fullmatch(sender_sign_pub) is None:
        return False
    if not isinstance(sender_box_pub, str) or _HEX64.fullmatch(sender_box_pub) is None:
        return False
    if not isinstance(signature, str) or _HEX128.fullmatch(signature) is None:
        return False
    if not isinstance(ciphertext, str) or _HEX_EVEN.fullmatch(ciphertext) is None:
        return False
    if not _is_nonneg_int(timestamp) or not _is_nonneg_int(stamp) or not _is_nonneg_int(difficulty):
        return False
    if difficulty > MAX_STAMP_DIFFICULTY or difficulty < min_difficulty:
        return False

    expected_digest = compute_digest(
        source,
        destination,
        timestamp,
        sender_sign_pub,
        sender_box_pub,
        ciphertext,
    )
    if expected_digest != digest_hex:
        return False
    if not crypto.verify(
        crypto.ED25519,
        bytes.fromhex(digest_hex),
        bytes.fromhex(signature),
        bytes.fromhex(sender_sign_pub),
    ):
        return False
    return verify_stamp(digest_hex, stamp, difficulty)


def open_lxmf(
    envelope: Dict[str, Any],
    recipient_box_sec: bytes,
    min_difficulty: int = 0,
) -> Optional[Dict[str, Any]]:
    if not verify_lxmf(envelope, min_difficulty=min_difficulty):
        return None
    sealed = bytes.fromhex(envelope["ciphertext"])
    sender_box_pub = bytes.fromhex(envelope["sender_box_pub"])
    plain = box.open_box(sealed, sender_box_pub, recipient_box_sec, LXMF_AAD)
    if plain is None:
        return None
    try:
        text = plain.decode("utf-8")
        inner = parse_json(text)
    except (UnicodeDecodeError, CanonicalError):
        return None
    if not isinstance(inner, dict) or set(inner.keys()) != _INNER_KEYS:
        return None
    if canonical_json(inner) != text:
        return None
    if inner["source"] != envelope["source"] or inner["timestamp"] != envelope["timestamp"]:
        return None
    if not isinstance(inner["title"], str) or len(inner["title"].encode("utf-8")) > MAX_TITLE_BYTES:
        return None
    if not isinstance(inner["content"], str) or len(inner["content"].encode("utf-8")) > MAX_CONTENT_BYTES:
        return None
    return inner


def _receipt_hash(digest_hex: str, destination: str, delivered_at: int) -> bytes:
    body = {
        "delivered_at": delivered_at,
        "destination": destination,
        "digest": digest_hex,
    }
    return hashlib.sha256(LXMF_RECEIPT_DOMAIN + b":" + canonical_bytes(body)).digest()


def create_receipt(
    digest_hex: str,
    destination: str,
    recipient_sign_sec: bytes,
    delivered_at: int,
) -> Dict[str, Any]:
    if not isinstance(digest_hex, str) or _HEX64.fullmatch(digest_hex) is None:
        raise ProtocolError("digest must be 64 lowercase hex")
    if not isinstance(destination, str) or _HEX32.fullmatch(destination) is None:
        raise ProtocolError("destination must be 32 lowercase hex")
    if not _is_nonneg_int(delivered_at):
        raise ProtocolError("delivered_at must be a non-negative integer")
    msg32 = _receipt_hash(digest_hex, destination, delivered_at)
    sig_bytes, pub_bytes = crypto.sign(crypto.ED25519, msg32, recipient_sign_sec)
    return {
        "delivered_at": delivered_at,
        "destination": destination,
        "digest": digest_hex,
        "recipient_sign_pub": pub_bytes.hex(),
        "signature": sig_bytes.hex(),
    }


def verify_receipt(
    receipt: Dict[str, Any],
    expected_digest: str,
    expected_destination: str,
    expected_sign_pub: str,
) -> bool:
    if not isinstance(receipt, dict) or set(receipt.keys()) != _RECEIPT_KEYS:
        return False
    digest_hex = receipt["digest"]
    destination = receipt["destination"]
    sign_pub = receipt["recipient_sign_pub"]
    signature = receipt["signature"]
    delivered_at = receipt["delivered_at"]
    if digest_hex != expected_digest or destination != expected_destination or sign_pub != expected_sign_pub:
        return False
    if not isinstance(digest_hex, str) or _HEX64.fullmatch(digest_hex) is None:
        return False
    if not isinstance(destination, str) or _HEX32.fullmatch(destination) is None:
        return False
    if not isinstance(sign_pub, str) or _HEX64.fullmatch(sign_pub) is None:
        return False
    if not isinstance(signature, str) or _HEX128.fullmatch(signature) is None:
        return False
    if not _is_nonneg_int(delivered_at):
        return False
    msg32 = _receipt_hash(digest_hex, destination, delivered_at)
    return crypto.verify(
        crypto.ED25519,
        msg32,
        bytes.fromhex(signature),
        bytes.fromhex(sign_pub),
    )


class PropagationNode:
    def __init__(
        self,
        min_difficulty: int = 0,
        capacity: int = DEFAULT_PROPAGATION_CAPACITY,
    ) -> None:
        if not _is_nonneg_int(min_difficulty) or min_difficulty > MAX_STAMP_DIFFICULTY:
            raise ProtocolError("invalid min_difficulty")
        if not _is_nonneg_int(capacity) or capacity < 1:
            raise ProtocolError("capacity must be at least 1")
        self.min_difficulty = min_difficulty
        self.capacity = capacity
        self._order: List[str] = []
        self._by_digest: Dict[str, Dict[str, Any]] = {}
        self._receipts: Dict[str, Dict[str, Any]] = {}

    def store(self, envelope: Dict[str, Any]) -> str:
        if not verify_lxmf(envelope, min_difficulty=self.min_difficulty):
            raise ProtocolError("invalid LXMF envelope or insufficient stamp")
        digest_hex = envelope["digest"]
        if digest_hex in self._by_digest:
            return "duplicate"
        if len(self._order) >= self.capacity:
            evicted = self._order.pop(0)
            self._by_digest.pop(evicted, None)
        self._order.append(digest_hex)
        self._by_digest[digest_hex] = dict(envelope)
        return "stored"

    def pending_count(self, destination: Optional[str] = None) -> int:
        if destination is None:
            return len(self._by_digest)
        return sum(1 for env in self._by_digest.values() if env["destination"] == destination)

    def peek(self, destination: str) -> List[Dict[str, Any]]:
        if not isinstance(destination, str) or _HEX32.fullmatch(destination) is None:
            raise ProtocolError("destination must be 32 lowercase hex")
        items = [dict(env) for env in self._by_digest.values() if env["destination"] == destination]
        items.sort(key=lambda e: (e["timestamp"], e["digest"]))
        return items

    def sync(self, destination: str) -> List[Dict[str, Any]]:
        items = self.peek(destination)
        if items:
            delivered = {e["digest"] for e in items}
            self._order = [d for d in self._order if d not in delivered]
            for d in delivered:
                self._by_digest.pop(d, None)
        return items

    def record_receipt(self, receipt: Dict[str, Any]) -> bool:
        if not isinstance(receipt, dict) or set(receipt.keys()) != _RECEIPT_KEYS:
            return False
        ok = verify_receipt(
            receipt,
            str(receipt.get("digest", "")),
            str(receipt.get("destination", "")),
            str(receipt.get("recipient_sign_pub", "")),
        )
        if not ok:
            return False
        self._receipts[receipt["digest"]] = dict(receipt)
        return True

    def get_receipt(self, digest_hex: str) -> Optional[Dict[str, Any]]:
        rec = self._receipts.get(digest_hex)
        return dict(rec) if rec is not None else None
