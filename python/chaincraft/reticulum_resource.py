"""Resumable, compressed, windowed resource transfers over channel.reticulum.link — SPEC/features/channel-reticulum-resource.md."""

from __future__ import annotations

import hashlib
import json
import math
import struct
import zlib
from typing import Any, Dict, List, Optional, Set, Tuple

from .envelope import ProtocolError
from .reticulum_link import ENCRYPTED_OVERHEAD

__all__ = [
    "RESOURCE_ID_DOMAIN",
    "RESOURCE_PROOF_DOMAIN",
    "RESOURCE_CHECKPOINT_AAD",
    "DEFAULT_MAX_RESOURCE_BYTES",
    "DEFAULT_SEGMENT_BYTES",
    "DEFAULT_MAX_CONCURRENT_RESOURCES",
    "COMP_NONE",
    "COMP_DEFLATE_RAW",
    "WINDOW_MIN",
    "WINDOW_INIT",
    "WINDOW_MAX_VERY_SLOW",
    "WINDOW_MAX_SLOW",
    "WINDOW_MAX_FAST",
    "DEFAULT_RESOURCE_MAX_RETRIES",
    "RES_SUBTYPE_ADV",
    "RES_SUBTYPE_ACCEPT",
    "RES_SUBTYPE_REJECT",
    "RES_SUBTYPE_PART",
    "RES_SUBTYPE_SACK",
    "RES_SUBTYPE_PROOF",
    "RES_SUBTYPE_CANCEL",
    "PART_HEADER_LEN",
    "compute_resource_id",
    "compute_resource_proof",
    "compress_raw_deflate",
    "decompress_raw_deflate",
    "encode_sack_bitmap",
    "decode_sack_bitmap",
    "ResourceAdvertisement",
    "ResourceSender",
    "ResourceReceiver",
]

RESOURCE_ID_DOMAIN = b"channel.reticulum.resource.id"
RESOURCE_PROOF_DOMAIN = b"channel.reticulum.resource.proof"
RESOURCE_CHECKPOINT_AAD = b"channel.reticulum.resource.checkpoint"

DEFAULT_MAX_RESOURCE_BYTES = 16 * 1024 * 1024
DEFAULT_SEGMENT_BYTES = 1024 * 1024
DEFAULT_MAX_CONCURRENT_RESOURCES = 4

COMP_NONE = 0x00
COMP_DEFLATE_RAW = 0x01

WINDOW_MIN = 2
WINDOW_INIT = 2
WINDOW_MAX_VERY_SLOW = 4
WINDOW_MAX_SLOW = 10
WINDOW_MAX_FAST = 64
DEFAULT_RESOURCE_MAX_RETRIES = 5

RES_SUBTYPE_ADV = 0x20
RES_SUBTYPE_ACCEPT = 0x21
RES_SUBTYPE_REJECT = 0x22
RES_SUBTYPE_PART = 0x23
RES_SUBTYPE_SACK = 0x24
RES_SUBTYPE_PROOF = 0x25
RES_SUBTYPE_CANCEL = 0x26

PART_HEADER_LEN = 1 + 16 + 4  # subtype(1) + resource_id(16) + part_index(4)

_SPEED_CAPS = {
    "very_slow": WINDOW_MAX_VERY_SLOW,
    "slow": WINDOW_MAX_SLOW,
    "fast": WINDOW_MAX_FAST,
}


def _chacha_cls():
    from cryptography.hazmat.primitives.ciphers.aead import ChaCha20Poly1305

    return ChaCha20Poly1305


def compute_resource_id(orig_hash: bytes, seg_index: int, seg_count: int) -> bytes:
    if len(orig_hash) != 32:
        raise ProtocolError("orig_hash must be 32 bytes")
    return hashlib.sha256(
        RESOURCE_ID_DOMAIN
        + b":"
        + orig_hash
        + struct.pack(">HH", seg_index, seg_count)
    ).digest()[:16]


def compute_resource_proof(
    resource_id: bytes, orig_hash: bytes, xfer_hash: bytes
) -> bytes:
    return hashlib.sha256(
        RESOURCE_PROOF_DOMAIN + b":" + resource_id + orig_hash + xfer_hash
    ).digest()


def compress_raw_deflate(data: bytes) -> bytes:
    comp = zlib.compressobj(level=6, method=zlib.DEFLATED, wbits=-15)
    return comp.compress(data) + comp.flush()


def decompress_raw_deflate(data: bytes, expected_len: int) -> bytes:
    if expected_len < 0:
        raise ProtocolError("expected_len must be >= 0")
    dec = zlib.decompressobj(wbits=-15)
    try:
        out = dec.decompress(data, expected_len)
        tail = dec.flush()
    except zlib.error as exc:
        raise ProtocolError("invalid raw DEFLATE stream") from exc
    if dec.unconsumed_tail:
        raise ProtocolError("decompressed data exceeds advertised original length")
    if not dec.eof:
        raise ProtocolError("truncated raw DEFLATE stream")
    if dec.unused_data:
        raise ProtocolError("trailing data after raw DEFLATE stream")
    result = out + tail
    if len(result) != expected_len:
        raise ProtocolError("decompressed length mismatch")
    return result


def encode_sack_bitmap(
    received: Set[int], base_index: int, total_parts: int
) -> bytes:
    remaining = max(0, total_parts - base_index)
    if remaining == 0:
        return b""
    buf = bytearray((remaining + 7) // 8)
    for idx in received:
        if base_index <= idx < total_parts:
            offset = idx - base_index
            buf[offset >> 3] |= 1 << (offset & 7)
    return bytes(buf)


def decode_sack_bitmap(
    bitmap: bytes, base_index: int, total_parts: int
) -> Set[int]:
    remaining = max(0, total_parts - base_index)
    expected_bytes = (remaining + 7) // 8
    if len(bitmap) > expected_bytes:
        raise ProtocolError("SACK bitmap too long")
    out: Set[int] = set()
    for byte_i, byte_val in enumerate(bitmap):
        for bit_i in range(8):
            offset = byte_i * 8 + bit_i
            bit = (byte_val >> bit_i) & 1
            if offset >= remaining:
                if bit != 0:
                    raise ProtocolError("nonzero unused padding bits in SACK bitmap")
            elif bit != 0:
                out.add(base_index + offset)
    return out


class ResourceAdvertisement:
    def __init__(
        self,
        resource_id: bytes,
        kind: str,
        orig_len: int,
        xfer_len: int,
        part_size: int,
        part_count: int,
        comp: int,
        seg_index: int,
        seg_count: int,
        orig_hash: bytes,
        xfer_hash: bytes,
        expires_at: int,
    ) -> None:
        self.resource_id = resource_id
        self.kind = kind
        self.orig_len = orig_len
        self.xfer_len = xfer_len
        self.part_size = part_size
        self.part_count = part_count
        self.comp = comp
        self.seg_index = seg_index
        self.seg_count = seg_count
        self.orig_hash = orig_hash
        self.xfer_hash = xfer_hash
        self.expires_at = expires_at

    def encode(self) -> bytes:
        kind_bytes = self.kind.encode("utf-8")
        if len(kind_bytes) > 255:
            raise ProtocolError("resource kind too long")
        return (
            bytes([RES_SUBTYPE_ADV])
            + self.resource_id
            + bytes([len(kind_bytes)])
            + kind_bytes
            + struct.pack(
                ">IIHIBHH",
                self.orig_len,
                self.xfer_len,
                self.part_size,
                self.part_count,
                self.comp,
                self.seg_index,
                self.seg_count,
            )
            + self.orig_hash
            + self.xfer_hash
            + struct.pack(">Q", self.expires_at)
        )

    @classmethod
    def decode(cls, frame: bytes) -> "ResourceAdvertisement":
        if len(frame) < 18 or frame[0] != RES_SUBTYPE_ADV:
            raise ProtocolError("invalid RESOURCE_ADV frame")
        resource_id = frame[1:17]
        kind_len = frame[17]
        min_len = 18 + kind_len + 19 + 32 + 32 + 8
        if len(frame) != min_len:
            raise ProtocolError("malformed RESOURCE_ADV length")
        kind = frame[18 : 18 + kind_len].decode("utf-8")
        pos = 18 + kind_len
        orig_len, xfer_len, part_size, part_count, comp, seg_index, seg_count = (
            struct.unpack(">IIHIBHH", frame[pos : pos + 19])
        )
        pos += 19
        orig_hash = frame[pos : pos + 32]
        pos += 32
        xfer_hash = frame[pos : pos + 32]
        pos += 32
        (expires_at,) = struct.unpack(">Q", frame[pos : pos + 8])
        return cls(
            resource_id,
            kind,
            orig_len,
            xfer_len,
            part_size,
            part_count,
            comp,
            seg_index,
            seg_count,
            orig_hash,
            xfer_hash,
            expires_at,
        )


def _encode_sack_like(
    subtype: int, resource_id: bytes, base_index: int, contiguous: int, bitmap: bytes
) -> bytes:
    return (
        bytes([subtype])
        + resource_id
        + struct.pack(">IIH", base_index, contiguous, len(bitmap))
        + bitmap
    )


def _decode_sack_like(frame: bytes, expected_subtype: int) -> Tuple[bytes, int, int, bytes]:
    if len(frame) < 27 or frame[0] != expected_subtype:
        raise ProtocolError("invalid SACK/ACCEPT frame")
    resource_id = frame[1:17]
    base_index, contiguous, b_len = struct.unpack(">IIH", frame[17:27])
    if len(frame) != 27 + b_len:
        raise ProtocolError("malformed SACK/ACCEPT bitmap length")
    return resource_id, base_index, contiguous, frame[27:]


class ResourceSender:
    """Adaptive windowed sender for channel.reticulum.resource."""

    def __init__(
        self,
        adv: ResourceAdvertisement,
        xfer_bytes: bytes,
        link_speed: str = "slow",
        max_retries: int = DEFAULT_RESOURCE_MAX_RETRIES,
    ) -> None:
        if link_speed not in _SPEED_CAPS:
            raise ProtocolError("unknown link_speed")
        self.adv = adv
        self.xfer_bytes = xfer_bytes
        self.window = WINDOW_INIT
        self.window_max = _SPEED_CAPS[link_speed]
        self.max_retries = max_retries
        self.state = "ADVERTISED"  # ADVERTISED, TRANSFERRING, COMPLETE, FAILED, CANCELLED
        self.acked: Set[int] = set()
        self.in_flight: Dict[int, int] = {}  # part_index -> sent_at_ms
        self.retries = 0
        self._window_clean = True

    @classmethod
    def create(
        cls,
        payload: bytes,
        kind: str,
        link_mtu: int,
        expires_at: int,
        seg_index: int = 0,
        seg_count: int = 1,
        link_speed: str = "slow",
        max_retries: int = DEFAULT_RESOURCE_MAX_RETRIES,
        compress: bool = True,
    ) -> "ResourceSender":
        max_part = link_mtu - ENCRYPTED_OVERHEAD - PART_HEADER_LEN
        if max_part < 1:
            raise ProtocolError("link_mtu too small for resource parts")
        orig_len = len(payload)
        orig_hash = hashlib.sha256(payload).digest()
        comp = COMP_NONE
        xfer = payload
        if compress and orig_len > 0:
            compressed = compress_raw_deflate(payload)
            if len(compressed) < orig_len:
                comp = COMP_DEFLATE_RAW
                xfer = compressed
        xfer_len = len(xfer)
        xfer_hash = hashlib.sha256(xfer).digest()
        part_count = 0 if xfer_len == 0 else math.ceil(xfer_len / max_part)
        resource_id = compute_resource_id(orig_hash, seg_index, seg_count)
        adv = ResourceAdvertisement(
            resource_id=resource_id,
            kind=kind,
            orig_len=orig_len,
            xfer_len=xfer_len,
            part_size=max_part,
            part_count=part_count,
            comp=comp,
            seg_index=seg_index,
            seg_count=seg_count,
            orig_hash=orig_hash,
            xfer_hash=xfer_hash,
            expires_at=expires_at,
        )
        return cls(adv, xfer, link_speed=link_speed, max_retries=max_retries)

    def advertisement_frame(self) -> bytes:
        return self.adv.encode()

    def _part_frame(self, idx: int) -> bytes:
        start = idx * self.adv.part_size
        chunk = self.xfer_bytes[start : start + self.adv.part_size]
        return (
            bytes([RES_SUBTYPE_PART])
            + self.adv.resource_id
            + struct.pack(">I", idx)
            + chunk
        )

    def _send_next_window(self, now_ms: int) -> List[bytes]:
        frames: List[bytes] = []
        for idx in range(self.adv.part_count):
            if len(self.in_flight) >= self.window:
                break
            if idx not in self.acked and idx not in self.in_flight:
                frames.append(self._part_frame(idx))
                self.in_flight[idx] = now_ms
        return frames

    def handle_frame(self, frame: bytes, now_ms: int) -> List[bytes]:
        if not frame:
            raise ProtocolError("empty resource frame")
        subtype = frame[0]
        if subtype == RES_SUBTYPE_REJECT:
            if len(frame) != 18 or frame[1:17] != self.adv.resource_id:
                raise ProtocolError("invalid RESOURCE_REJECT")
            self.state = "FAILED"
            return []

        if subtype == RES_SUBTYPE_CANCEL:
            if len(frame) != 18 or frame[1:17] != self.adv.resource_id:
                raise ProtocolError("invalid RESOURCE_CANCEL")
            self.state = "CANCELLED"
            self.in_flight.clear()
            return []

        if subtype == RES_SUBTYPE_PROOF:
            if len(frame) != 49 or frame[1:17] != self.adv.resource_id:
                raise ProtocolError("invalid RESOURCE_PROOF")
            expected = compute_resource_proof(
                self.adv.resource_id, self.adv.orig_hash, self.adv.xfer_hash
            )
            if frame[17:49] != expected:
                raise ProtocolError("RESOURCE_PROOF digest mismatch")
            self.state = "COMPLETE"
            self.in_flight.clear()
            return []

        if subtype in (RES_SUBTYPE_ACCEPT, RES_SUBTYPE_SACK):
            rid, base_index, contiguous, bitmap = _decode_sack_like(frame, subtype)
            if rid != self.adv.resource_id:
                raise ProtocolError("resource_id mismatch")
            newly_acked = set(range(min(contiguous, self.adv.part_count)))
            newly_acked |= decode_sack_bitmap(bitmap, base_index, self.adv.part_count)
            self.acked |= newly_acked
            for idx in newly_acked:
                self.in_flight.pop(idx, None)
            if subtype == RES_SUBTYPE_ACCEPT:
                self.state = "TRANSFERRING"
            elif subtype == RES_SUBTYPE_SACK and not self.in_flight:
                if self._window_clean and self.window < self.window_max:
                    self.window += 1
                self._window_clean = True
            return self._send_next_window(now_ms)

        raise ProtocolError(f"unexpected sender resource subtype: {subtype}")

    def tick(self, now_ms: int, rto_ms: int = 1000) -> List[bytes]:
        if self.state != "TRANSFERRING" or not self.in_flight:
            return []
        timed_out = [
            idx for idx, sent_at in self.in_flight.items() if now_ms - sent_at >= rto_ms
        ]
        if not timed_out:
            return []
        self.retries += 1
        if self.retries > self.max_retries:
            self.state = "FAILED"
            self.in_flight.clear()
            return []
        self.window = max(WINDOW_MIN, self.window // 2)
        self._window_clean = False
        frames: List[bytes] = []
        for idx in sorted(timed_out):
            if idx not in self.acked:
                frames.append(self._part_frame(idx))
                self.in_flight[idx] = now_ms
        return frames

    def cancel(self, reason: int = 0) -> bytes:
        self.state = "CANCELLED"
        self.in_flight.clear()
        return bytes([RES_SUBTYPE_CANCEL]) + self.adv.resource_id + bytes([reason & 0xFF])


class _IncomingTransfer:
    def __init__(self, adv: ResourceAdvertisement, peer_sign_pub: bytes) -> None:
        self.adv = adv
        self.peer_sign_pub = peer_sign_pub
        self.parts: Dict[int, bytes] = {}

    def contiguous_count(self) -> int:
        c = 0
        while c in self.parts:
            c += 1
        return c


class ResourceReceiver:
    """Validating, resumable receiver for channel.reticulum.resource."""

    def __init__(
        self,
        max_resource_bytes: int = DEFAULT_MAX_RESOURCE_BYTES,
        max_concurrent: int = DEFAULT_MAX_CONCURRENT_RESOURCES,
    ) -> None:
        self.max_resource_bytes = max_resource_bytes
        self.max_concurrent = max_concurrent
        self._transfers: Dict[bytes, _IncomingTransfer] = {}

    def active_count(self) -> int:
        return len(self._transfers)

    def _reject(self, resource_id: bytes, reason: int) -> bytes:
        return bytes([RES_SUBTYPE_REJECT]) + resource_id + bytes([reason & 0xFF])

    def _make_sack(self, subtype: int, transfer: _IncomingTransfer) -> bytes:
        contig = transfer.contiguous_count()
        bitmap = encode_sack_bitmap(
            set(transfer.parts.keys()), contig, transfer.adv.part_count
        )
        return _encode_sack_like(
            subtype, transfer.adv.resource_id, contig, contig, bitmap
        )

    def handle_frame(
        self, frame: bytes, now_ms: int, peer_sign_pub: bytes = b""
    ) -> Tuple[List[bytes], Optional[Dict[str, Any]]]:
        if not frame:
            raise ProtocolError("empty resource frame")
        subtype = frame[0]

        if subtype == RES_SUBTYPE_ADV:
            adv = ResourceAdvertisement.decode(frame)
            expected_id = compute_resource_id(
                adv.orig_hash, adv.seg_index, adv.seg_count
            )
            if adv.resource_id != expected_id:
                return [self._reject(adv.resource_id, 1)], None
            if adv.orig_len > self.max_resource_bytes:
                return [self._reject(adv.resource_id, 2)], None
            if adv.comp not in (COMP_NONE, COMP_DEFLATE_RAW):
                return [self._reject(adv.resource_id, 3)], None
            if adv.part_size < 1 or adv.seg_count < 1 or adv.seg_index >= adv.seg_count:
                return [self._reject(adv.resource_id, 4)], None
            expected_parts = (
                0 if adv.xfer_len == 0 else math.ceil(adv.xfer_len / adv.part_size)
            )
            if adv.part_count != expected_parts:
                return [self._reject(adv.resource_id, 5)], None
            if now_ms > adv.expires_at:
                return [self._reject(adv.resource_id, 6)], None

            existing = self._transfers.get(adv.resource_id)
            if existing is not None:
                same_peer = existing.peer_sign_pub == peer_sign_pub
                same_hashes = (
                    existing.adv.orig_hash == adv.orig_hash
                    and existing.adv.xfer_hash == adv.xfer_hash
                    and existing.adv.part_size == adv.part_size
                    and existing.adv.part_count == adv.part_count
                    and now_ms <= existing.adv.expires_at
                )
                if same_peer and same_hashes:
                    return [self._make_sack(RES_SUBTYPE_ACCEPT, existing)], None
                # Changed digest or expired checkpoint -> start new transfer
                del self._transfers[adv.resource_id]

            if len(self._transfers) >= self.max_concurrent:
                return [self._reject(adv.resource_id, 7)], None

            transfer = _IncomingTransfer(adv, peer_sign_pub)
            self._transfers[adv.resource_id] = transfer
            if adv.part_count == 0:
                return self._complete(transfer)
            return [self._make_sack(RES_SUBTYPE_ACCEPT, transfer)], None

        if subtype == RES_SUBTYPE_PART:
            if len(frame) < PART_HEADER_LEN:
                raise ProtocolError("invalid RESOURCE_PART")
            rid = frame[1:17]
            (part_index,) = struct.unpack(">I", frame[17:21])
            data = frame[21:]
            transfer = self._transfers.get(rid)
            if transfer is None:
                return [self._reject(rid, 8)], None
            if part_index >= transfer.adv.part_count:
                del self._transfers[rid]
                return [self._reject(rid, 9)], {"event": "error", "reason": "part_index out of range"}
            if part_index in transfer.parts:
                if transfer.parts[part_index] == data:
                    return [self._make_sack(RES_SUBTYPE_SACK, transfer)], None
                # Conflicting duplicate aborts transfer
                del self._transfers[rid]
                return [self._reject(rid, 10)], {"event": "error", "reason": "conflicting duplicate part"}
            transfer.parts[part_index] = data
            if len(transfer.parts) == transfer.adv.part_count:
                return self._complete(transfer)
            return [self._make_sack(RES_SUBTYPE_SACK, transfer)], None

        if subtype == RES_SUBTYPE_CANCEL:
            if len(frame) != 18:
                raise ProtocolError("invalid RESOURCE_CANCEL")
            rid = frame[1:17]
            self._transfers.pop(rid, None)
            return [], {"event": "cancelled", "resource_id": rid}

        raise ProtocolError(f"unexpected receiver resource subtype: {subtype}")

    def _complete(
        self, transfer: _IncomingTransfer
    ) -> Tuple[List[bytes], Optional[Dict[str, Any]]]:
        adv = transfer.adv
        del self._transfers[adv.resource_id]
        reassembled = b"".join(transfer.parts[i] for i in range(adv.part_count))
        if len(reassembled) != adv.xfer_len:
            return [self._reject(adv.resource_id, 11)], {
                "event": "error",
                "reason": "transferred length mismatch",
            }
        if hashlib.sha256(reassembled).digest() != adv.xfer_hash:
            return [self._reject(adv.resource_id, 12)], {
                "event": "error",
                "reason": "transferred digest mismatch",
            }
        try:
            if adv.comp == COMP_DEFLATE_RAW:
                orig = decompress_raw_deflate(reassembled, adv.orig_len)
            else:
                orig = reassembled
        except ProtocolError as exc:
            return [self._reject(adv.resource_id, 13)], {
                "event": "error",
                "reason": str(exc),
            }
        if len(orig) != adv.orig_len or hashlib.sha256(orig).digest() != adv.orig_hash:
            return [self._reject(adv.resource_id, 14)], {
                "event": "error",
                "reason": "original digest mismatch",
            }
        proof = compute_resource_proof(adv.resource_id, adv.orig_hash, adv.xfer_hash)
        proof_frame = bytes([RES_SUBTYPE_PROOF]) + adv.resource_id + proof
        return [proof_frame], {
            "event": "complete",
            "resource_id": adv.resource_id,
            "kind": adv.kind,
            "seg_index": adv.seg_index,
            "seg_count": adv.seg_count,
            "data": orig,
        }

    def export_checkpoint(
        self, resource_id: bytes, storage_key: bytes, nonce: bytes
    ) -> bytes:
        if len(storage_key) != 32 or len(nonce) != 12:
            raise ProtocolError("checkpoint key must be 32 bytes and nonce 12 bytes")
        transfer = self._transfers.get(resource_id)
        if transfer is None:
            raise ProtocolError("unknown transfer for checkpoint")
        obj = {
            "adv": transfer.adv.encode().hex(),
            "peer_sign_pub": transfer.peer_sign_pub.hex(),
            "parts": {str(k): v.hex() for k, v in sorted(transfer.parts.items())},
        }
        raw = json.dumps(obj, separators=(",", ":"), sort_keys=True).encode("utf-8")
        ct = _chacha_cls()(storage_key).encrypt(nonce, raw, RESOURCE_CHECKPOINT_AAD)
        return nonce + ct

    def import_checkpoint(self, ciphertext: bytes, storage_key: bytes) -> bytes:
        if len(storage_key) != 32 or len(ciphertext) < 28:
            raise ProtocolError("invalid checkpoint ciphertext or key")
        nonce = ciphertext[:12]
        try:
            raw = _chacha_cls()(storage_key).decrypt(
                nonce, ciphertext[12:], RESOURCE_CHECKPOINT_AAD
            )
        except Exception as exc:
            raise ProtocolError("checkpoint authentication failed") from exc
        obj = json.loads(raw.decode("utf-8"))
        adv = ResourceAdvertisement.decode(bytes.fromhex(obj["adv"]))
        peer_sign_pub = bytes.fromhex(obj["peer_sign_pub"])
        transfer = _IncomingTransfer(adv, peer_sign_pub)
        for k, v in obj["parts"].items():
            transfer.parts[int(k)] = bytes.fromhex(v)
        self._transfers[adv.resource_id] = transfer
        return adv.resource_id
