"""Forward-secret Reticulum links, reliable ordered Channel, and Buffer streams — SPEC/features/channel-reticulum-link.md."""

from __future__ import annotations

import hashlib
import hmac
import struct
from typing import Any, Dict, List, Optional, Sequence, Tuple

from . import box as crypto_box
from . import crypto
from .envelope import ProtocolError

__all__ = [
    "LINK_ID_DOMAIN",
    "LINK_PROOF_DOMAIN",
    "LINK_IDENTIFY_DOMAIN",
    "LINK_KEY_INFO_I2R",
    "LINK_KEY_INFO_R2I",
    "CIPHER_SUITE_X25519_CHACHA20_POLY1305",
    "DEFAULT_LINK_MTU",
    "MIN_LINK_MTU",
    "MAX_LINK_MTU",
    "NONCE_PREFIX_I2R",
    "NONCE_PREFIX_R2I",
    "REPLAY_WINDOW_SIZE",
    "MIN_KEEPALIVE_MS",
    "MAX_KEEPALIVE_MS",
    "DEFAULT_CHANNEL_WINDOW",
    "DEFAULT_CHANNEL_MAX_RETRIES",
    "MAX_BUFFER_STREAMS",
    "MAX_STREAM_ID",
    "DEFAULT_STREAM_CREDIT",
    "DEFAULT_LINK_CREDIT",
    "MAX_PENDING_HANDSHAKES",
    "HANDSHAKE_TIMEOUT_PER_HOP_MS",
    "FRAME_LINK_REQUEST",
    "FRAME_LINK_PROOF",
    "FRAME_LINK_RTT",
    "FRAME_LINK_IDENTIFY",
    "FRAME_LINK_KEEPALIVE",
    "FRAME_LINK_TEARDOWN",
    "FRAME_LINK_DATA",
    "CHANNEL_SUBTYPE_MSG",
    "CHANNEL_SUBTYPE_ACK",
    "STREAM_MSG_DATA",
    "STREAM_MSG_CREDIT",
    "STREAM_FLAG_EOF",
    "ENCRYPTED_OVERHEAD",
    "hkdf_sha256",
    "compute_link_id",
    "compute_transcript_hash",
    "compute_proof_digest",
    "compute_identify_digest",
    "derive_session_keys",
    "keepalive_interval_ms",
    "ReplayWindow",
    "LinkRelayTable",
    "ReticulumLink",
    "LinkChannel",
    "BufferMux",
]

LINK_ID_DOMAIN = b"channel.reticulum.link.id"
LINK_PROOF_DOMAIN = b"channel.reticulum.link.proof"
LINK_IDENTIFY_DOMAIN = b"channel.reticulum.link.identify"
LINK_KEY_INFO_I2R = b"channel.reticulum.link.key.i2r"
LINK_KEY_INFO_R2I = b"channel.reticulum.link.key.r2i"

CIPHER_SUITE_X25519_CHACHA20_POLY1305 = 0x01
DEFAULT_LINK_MTU = 500
MIN_LINK_MTU = 128
MAX_LINK_MTU = 512

NONCE_PREFIX_I2R = b"I2R\x00"
NONCE_PREFIX_R2I = b"R2I\x00"
REPLAY_WINDOW_SIZE = 64

MIN_KEEPALIVE_MS = 5_000
MAX_KEEPALIVE_MS = 360_000

DEFAULT_CHANNEL_WINDOW = 16
DEFAULT_CHANNEL_MAX_RETRIES = 5

MAX_BUFFER_STREAMS = 16
MAX_STREAM_ID = 16383
DEFAULT_STREAM_CREDIT = 4096
DEFAULT_LINK_CREDIT = 16384

MAX_PENDING_HANDSHAKES = 32
HANDSHAKE_TIMEOUT_PER_HOP_MS = 6_000

FRAME_LINK_REQUEST = 0x01
FRAME_LINK_PROOF = 0x02
FRAME_LINK_RTT = 0x03
FRAME_LINK_IDENTIFY = 0x04
FRAME_LINK_KEEPALIVE = 0x05
FRAME_LINK_TEARDOWN = 0x06
FRAME_LINK_DATA = 0x07

CHANNEL_SUBTYPE_MSG = 0x10
CHANNEL_SUBTYPE_ACK = 0x11

STREAM_MSG_DATA = 0xFF00
STREAM_MSG_CREDIT = 0xFF01
STREAM_FLAG_EOF = 0x01

ENCRYPTED_HEADER_LEN = 1 + 16 + 8
AEAD_TAG_LEN = 16
ENCRYPTED_OVERHEAD = ENCRYPTED_HEADER_LEN + AEAD_TAG_LEN


def _chacha_backend():
    from cryptography.hazmat.primitives.asymmetric import x25519
    from cryptography.hazmat.primitives.ciphers.aead import ChaCha20Poly1305

    return x25519, ChaCha20Poly1305


def _x25519_shared(secret: bytes, peer_public: bytes) -> bytes:
    if len(secret) != 32 or len(peer_public) != 32:
        raise ProtocolError("X25519 keys must be 32 bytes")
    x25519, _ = _chacha_backend()
    priv = x25519.X25519PrivateKey.from_private_bytes(secret)
    pub = x25519.X25519PublicKey.from_public_bytes(peer_public)
    try:
        shared = priv.exchange(pub)
    except ValueError as exc:
        raise ProtocolError("zero X25519 shared secret") from exc
    if shared == b"\x00" * 32:
        raise ProtocolError("zero X25519 shared secret")
    return shared


def hkdf_sha256(salt: bytes, ikm: bytes, info: bytes, length: int = 32) -> bytes:
    if length < 1 or length > 255 * 32:
        raise ProtocolError("invalid HKDF output length")
    if not salt:
        salt = b"\x00" * 32
    prk = hmac.new(salt, ikm, hashlib.sha256).digest()
    okm = bytearray()
    t = b""
    counter = 1
    while len(okm) < length:
        t = hmac.new(prk, t + info + bytes([counter]), hashlib.sha256).digest()
        okm.extend(t)
        counter += 1
    return bytes(okm[:length])


def compute_link_id(destination: bytes, request_frame: bytes) -> bytes:
    if len(destination) != 16:
        raise ProtocolError("destination must be 16 bytes")
    return hashlib.sha256(LINK_ID_DOMAIN + b":" + destination + request_frame).digest()[:16]


def compute_transcript_hash(request_frame: bytes, proof_body: bytes) -> bytes:
    return hashlib.sha256(request_frame + proof_body).digest()


def compute_proof_digest(destination: bytes, link_id: bytes, transcript_hash: bytes) -> bytes:
    return hashlib.sha256(
        LINK_PROOF_DOMAIN + b":" + destination + link_id + transcript_hash
    ).digest()


def compute_identify_digest(link_id: bytes, transcript_hash: bytes) -> bytes:
    return hashlib.sha256(
        LINK_IDENTIFY_DOMAIN + b":" + link_id + transcript_hash
    ).digest()


def derive_session_keys(
    local_ephem_sec: bytes, remote_ephem_pub: bytes, transcript_hash: bytes
) -> Tuple[bytes, bytes]:
    shared = _x25519_shared(local_ephem_sec, remote_ephem_pub)
    key_i2r = hkdf_sha256(transcript_hash, shared, LINK_KEY_INFO_I2R, 32)
    key_r2i = hkdf_sha256(transcript_hash, shared, LINK_KEY_INFO_R2I, 32)
    return key_i2r, key_r2i


def keepalive_interval_ms(rtt_ms: int) -> int:
    val = max(int(rtt_ms), 1) * 10
    if val < MIN_KEEPALIVE_MS:
        return MIN_KEEPALIVE_MS
    if val > MAX_KEEPALIVE_MS:
        return MAX_KEEPALIVE_MS
    return val


def _zero_bytearray(buf: Optional[bytearray]) -> None:
    if buf is not None:
        for i in range(len(buf)):
            buf[i] = 0


class ReplayWindow:
    """64-packet sliding replay window that advances only after authentication."""

    def __init__(self, size: int = REPLAY_WINDOW_SIZE) -> None:
        if size < 1 or size > 64:
            raise ProtocolError("replay window size must be 1..=64")
        self.size = size
        self.highest: Optional[int] = None
        self.mask: int = 0

    def check(self, counter: int) -> bool:
        if counter < 0 or counter >= (1 << 64):
            return False
        if self.highest is None:
            return True
        if counter > self.highest:
            return True
        diff = self.highest - counter
        if diff >= self.size:
            return False
        return (self.mask & (1 << diff)) == 0

    def accept(self, counter: int) -> None:
        if not self.check(counter):
            raise ProtocolError("replayed or stale packet counter")
        if self.highest is None:
            self.highest = counter
            self.mask = 1
            return
        if counter > self.highest:
            shift = counter - self.highest
            if shift >= self.size:
                self.mask = 1
            else:
                self.mask = ((self.mask << shift) | 1) & ((1 << self.size) - 1)
            self.highest = counter
        else:
            diff = self.highest - counter
            self.mask |= 1 << diff


class LinkRelayTable:
    """Bounded reverse-path table for pending link handshakes at transport relays."""

    def __init__(
        self,
        max_pending: int = MAX_PENDING_HANDSHAKES,
        timeout_per_hop_ms: int = HANDSHAKE_TIMEOUT_PER_HOP_MS,
    ) -> None:
        self.max_pending = max_pending
        self.timeout_per_hop_ms = timeout_per_hop_ms
        self._entries: Dict[bytes, Tuple[str, int]] = {}

    def prune(self, now_ms: int) -> int:
        expired = [lid for lid, (_, exp) in self._entries.items() if now_ms > exp]
        for lid in expired:
            del self._entries[lid]
        return len(expired)

    def record(self, link_id: bytes, prev_hop: str, hops: int, now_ms: int) -> bool:
        if len(link_id) != 16:
            raise ProtocolError("link_id must be 16 bytes")
        self.prune(now_ms)
        if link_id not in self._entries and len(self._entries) >= self.max_pending:
            return False
        exp = now_ms + max(1, int(hops)) * self.timeout_per_hop_ms
        self._entries[link_id] = (prev_hop, exp)
        return True

    def lookup(self, link_id: bytes, now_ms: int) -> Optional[str]:
        self.prune(now_ms)
        entry = self._entries.get(link_id)
        return entry[0] if entry is not None else None


class ReticulumLink:
    """Forward-secret X25519 + ChaCha20-Poly1305 Reticulum link state machine."""

    def __init__(
        self,
        role: str,
        destination: bytes,
        link_id: bytes,
        mtu: int,
        now_ms: int,
    ) -> None:
        self.role = role
        self.destination = destination
        self.link_id = link_id
        self.mtu = mtu
        self.state = "PENDING"
        self.created_at_ms = now_ms
        self.last_inbound_ms = now_ms
        self.stale_since_ms: Optional[int] = None
        self.rtt_ms: int = 0
        self.transcript_hash: Optional[bytes] = None
        self.peer_sign_pub: Optional[bytes] = None
        self.initiator_sign_pub: Optional[bytes] = None

        self._request_frame: Optional[bytes] = None
        self._ephem_sec: Optional[bytearray] = None
        self._send_key: Optional[bytearray] = None
        self._recv_key: Optional[bytearray] = None
        self._send_counter: int = 0
        self._replay = ReplayWindow(REPLAY_WINDOW_SIZE)
        self._proof_sent_at_ms: Optional[int] = None

    def max_plaintext_len(self) -> int:
        return self.mtu - ENCRYPTED_OVERHEAD

    def keepalive_ms(self) -> int:
        return keepalive_interval_ms(self.rtt_ms)

    def _erase_keys(self) -> None:
        _zero_bytearray(self._ephem_sec)
        _zero_bytearray(self._send_key)
        _zero_bytearray(self._recv_key)
        self._ephem_sec = None
        self._send_key = None
        self._recv_key = None

    @classmethod
    def initiate(
        cls,
        destination: bytes,
        responder_sign_pub: bytes,
        ephem_sec: bytes,
        nonce: bytes,
        now_ms: int,
        mtu: int = DEFAULT_LINK_MTU,
        suites: Sequence[int] = (CIPHER_SUITE_X25519_CHACHA20_POLY1305,),
    ) -> Tuple["ReticulumLink", bytes]:
        if len(destination) != 16:
            raise ProtocolError("destination must be 16 bytes")
        if len(responder_sign_pub) != 32:
            raise ProtocolError("responder_sign_pub must be 32 bytes")
        if len(ephem_sec) != 32:
            raise ProtocolError("ephem_sec must be 32 bytes")
        if len(nonce) != 16:
            raise ProtocolError("nonce must be 16 bytes")
        if mtu < MIN_LINK_MTU or mtu > MAX_LINK_MTU:
            raise ProtocolError("mtu out of range")
        if not suites or CIPHER_SUITE_X25519_CHACHA20_POLY1305 not in suites:
            raise ProtocolError("unsupported cipher suite list")
        ephem_pub = crypto_box.public_key(ephem_sec)
        req = (
            bytes([FRAME_LINK_REQUEST])
            + destination
            + ephem_pub
            + nonce
            + struct.pack(">HB", mtu, len(suites))
            + bytes(suites)
        )
        link_id = compute_link_id(destination, req)
        link = cls("initiator", destination, link_id, mtu, now_ms)
        link.state = "HANDSHAKE"
        link.peer_sign_pub = responder_sign_pub
        link._request_frame = req
        link._ephem_sec = bytearray(ephem_sec)
        return link, req

    @classmethod
    def respond(
        cls,
        destination: bytes,
        responder_sign_sec: bytes,
        ephem_sec: bytes,
        request_frame: bytes,
        now_ms: int,
    ) -> Tuple["ReticulumLink", bytes]:
        if len(destination) != 16:
            raise ProtocolError("destination must be 16 bytes")
        if len(ephem_sec) != 32:
            raise ProtocolError("ephem_sec must be 32 bytes")
        if len(request_frame) < 68 or request_frame[0] != FRAME_LINK_REQUEST:
            raise ProtocolError("invalid LINK_REQUEST frame")
        req_dest = request_frame[1:17]
        if req_dest != destination:
            raise ProtocolError("LINK_REQUEST destination mismatch")
        init_ephem_pub = request_frame[17:49]
        mtu, suite_count = struct.unpack(">HB", request_frame[65:68])
        if len(request_frame) != 68 + suite_count or suite_count == 0:
            raise ProtocolError("malformed LINK_REQUEST suites")
        if mtu < MIN_LINK_MTU or mtu > MAX_LINK_MTU:
            raise ProtocolError("LINK_REQUEST mtu out of range")
        suites = list(request_frame[68:])
        if CIPHER_SUITE_X25519_CHACHA20_POLY1305 not in suites:
            raise ProtocolError("no supported cipher suite offered")

        link_id = compute_link_id(destination, request_frame)
        resp_ephem_pub = crypto_box.public_key(ephem_sec)
        proof_body = (
            bytes([FRAME_LINK_PROOF])
            + link_id
            + resp_ephem_pub
            + bytes([CIPHER_SUITE_X25519_CHACHA20_POLY1305])
        )
        transcript_hash = compute_transcript_hash(request_frame, proof_body)
        digest = compute_proof_digest(destination, link_id, transcript_hash)
        sig, _ = crypto.sign(crypto.ED25519, digest, responder_sign_sec)
        proof_frame = proof_body + sig

        ephem_buf = bytearray(ephem_sec)
        try:
            key_i2r, key_r2i = derive_session_keys(
                bytes(ephem_buf), init_ephem_pub, transcript_hash
            )
        finally:
            _zero_bytearray(ephem_buf)

        link = cls("responder", destination, link_id, mtu, now_ms)
        link.state = "HANDSHAKE"
        link.transcript_hash = transcript_hash
        link._send_key = bytearray(key_r2i)
        link._recv_key = bytearray(key_i2r)
        link._proof_sent_at_ms = now_ms
        return link, proof_frame

    def handle_proof(self, proof_frame: bytes, now_ms: int) -> bytes:
        if self.role != "initiator" or self.state != "HANDSHAKE":
            raise ProtocolError("unexpected LINK_PROOF")
        if len(proof_frame) != 114 or proof_frame[0] != FRAME_LINK_PROOF:
            raise ProtocolError("invalid LINK_PROOF frame")
        lid = proof_frame[1:17]
        if lid != self.link_id:
            raise ProtocolError("LINK_PROOF link_id mismatch")
        resp_ephem_pub = proof_frame[17:49]
        suite = proof_frame[49]
        if suite != CIPHER_SUITE_X25519_CHACHA20_POLY1305:
            raise ProtocolError("unsupported cipher suite in LINK_PROOF")
        sig = proof_frame[50:114]
        proof_body = proof_frame[:50]
        assert self._request_frame is not None and self.peer_sign_pub is not None
        transcript_hash = compute_transcript_hash(self._request_frame, proof_body)
        digest = compute_proof_digest(self.destination, self.link_id, transcript_hash)
        if not crypto.verify(crypto.ED25519, digest, sig, self.peer_sign_pub):
            raise ProtocolError("invalid LINK_PROOF signature")

        assert self._ephem_sec is not None
        try:
            key_i2r, key_r2i = derive_session_keys(
                bytes(self._ephem_sec), resp_ephem_pub, transcript_hash
            )
        finally:
            _zero_bytearray(self._ephem_sec)
            self._ephem_sec = None

        self.transcript_hash = transcript_hash
        self._send_key = bytearray(key_i2r)
        self._recv_key = bytearray(key_r2i)
        self.rtt_ms = max(0, int(now_ms) - self.created_at_ms)
        self.last_inbound_ms = now_ms
        self.state = "ACTIVE"
        return self._encrypt_frame(FRAME_LINK_RTT, struct.pack(">I", self.rtt_ms))

    def _encrypt_frame(self, kind: int, plaintext: bytes) -> bytes:
        if self._send_key is None or self.state == "CLOSED":
            raise ProtocolError("link has no active session key")
        if self._send_counter >= (1 << 64):
            raise ProtocolError("send counter exhausted; open a new link")
        if len(plaintext) > self.max_plaintext_len():
            raise ProtocolError("payload exceeds link MTU")
        counter = self._send_counter
        self._send_counter += 1
        prefix = NONCE_PREFIX_I2R if self.role == "initiator" else NONCE_PREFIX_R2I
        nonce = prefix + struct.pack(">Q", counter)
        aad = bytes([kind]) + self.link_id + struct.pack(">Q", counter)
        _, ChaCha20Poly1305 = _chacha_backend()
        ct = ChaCha20Poly1305(bytes(self._send_key)).encrypt(nonce, plaintext, aad)
        return aad + ct

    def _decrypt_frame(self, frame: bytes) -> Tuple[int, int, bytes]:
        if self._recv_key is None or self.state == "CLOSED":
            raise ProtocolError("link is closed")
        if len(frame) < ENCRYPTED_OVERHEAD:
            raise ProtocolError("encrypted frame too short")
        kind = frame[0]
        lid = frame[1:17]
        if lid != self.link_id:
            raise ProtocolError("frame link_id mismatch")
        (counter,) = struct.unpack(">Q", frame[17:25])
        if not self._replay.check(counter):
            raise ProtocolError("replayed or stale frame counter")
        prefix = NONCE_PREFIX_R2I if self.role == "initiator" else NONCE_PREFIX_I2R
        nonce = prefix + struct.pack(">Q", counter)
        aad = frame[:25]
        _, ChaCha20Poly1305 = _chacha_backend()
        try:
            pt = ChaCha20Poly1305(bytes(self._recv_key)).decrypt(nonce, frame[25:], aad)
        except Exception as exc:
            raise ProtocolError("frame authentication failed") from exc
        self._replay.accept(counter)
        return kind, counter, pt

    def send_identify(self, sign_sec: bytes, now_ms: int) -> bytes:
        if self.role != "initiator" or self.state != "ACTIVE":
            raise ProtocolError("LINK_IDENTIFY requires active initiator link")
        assert self.transcript_hash is not None
        pub = crypto.public_key(crypto.ED25519, sign_sec)
        digest = compute_identify_digest(self.link_id, self.transcript_hash)
        sig, _ = crypto.sign(crypto.ED25519, digest, sign_sec)
        return self._encrypt_frame(FRAME_LINK_IDENTIFY, pub + sig)

    def send_data(self, payload: bytes, now_ms: int) -> bytes:
        if self.state != "ACTIVE":
            raise ProtocolError("cannot send LINK_DATA before link is ACTIVE")
        return self._encrypt_frame(FRAME_LINK_DATA, payload)

    def send_keepalive(self, now_ms: int, is_response: bool = False) -> bytes:
        if self.state not in ("ACTIVE", "STALE"):
            raise ProtocolError("cannot send keepalive on non-active link")
        return self._encrypt_frame(FRAME_LINK_KEEPALIVE, b"\x01" if is_response else b"\x00")

    def close(self, now_ms: int, reason: int = 0) -> bytes:
        if self.state == "CLOSED":
            raise ProtocolError("link already closed")
        frame = b""
        if self._send_key is not None:
            frame = self._encrypt_frame(FRAME_LINK_TEARDOWN, bytes([reason & 0xFF]))
        self._erase_keys()
        self.state = "CLOSED"
        return frame

    def force_close(self) -> None:
        self._erase_keys()
        self.state = "CLOSED"

    def handle_frame(self, frame: bytes, now_ms: int) -> Dict[str, Any]:
        if self.state == "CLOSED":
            raise ProtocolError("link is closed")
        kind, counter, pt = self._decrypt_frame(frame)
        self.last_inbound_ms = now_ms
        if self.state == "STALE":
            self.state = "ACTIVE"
            self.stale_since_ms = None

        if kind == FRAME_LINK_RTT:
            if self.role != "responder" or self.state != "HANDSHAKE":
                raise ProtocolError("unexpected LINK_RTT")
            if len(pt) != 4:
                raise ProtocolError("invalid LINK_RTT payload")
            (reported_rtt,) = struct.unpack(">I", pt)
            local_rtt = max(0, int(now_ms) - (self._proof_sent_at_ms or now_ms))
            self.rtt_ms = max(local_rtt, reported_rtt)
            self.state = "ACTIVE"
            return {"kind": "rtt", "counter": counter, "rtt_ms": self.rtt_ms}

        if self.state != "ACTIVE":
            raise ProtocolError("application frame received before link activation")

        if kind == FRAME_LINK_IDENTIFY:
            if self.role != "responder" or len(pt) != 96:
                raise ProtocolError("invalid LINK_IDENTIFY frame")
            pub = pt[:32]
            sig = pt[32:96]
            assert self.transcript_hash is not None
            digest = compute_identify_digest(self.link_id, self.transcript_hash)
            if not crypto.verify(crypto.ED25519, digest, sig, pub):
                raise ProtocolError("invalid LINK_IDENTIFY signature")
            self.initiator_sign_pub = pub
            return {"kind": "identify", "counter": counter, "sign_pub": pub}

        if kind == FRAME_LINK_KEEPALIVE:
            if len(pt) != 1 or pt[0] not in (0, 1):
                raise ProtocolError("invalid LINK_KEEPALIVE payload")
            reply = None
            if pt[0] == 0:
                reply = self.send_keepalive(now_ms, is_response=True)
            return {
                "kind": "keepalive",
                "counter": counter,
                "is_response": pt[0] == 1,
                "reply": reply,
            }

        if kind == FRAME_LINK_TEARDOWN:
            if len(pt) != 1:
                raise ProtocolError("invalid LINK_TEARDOWN payload")
            self._erase_keys()
            self.state = "CLOSED"
            return {"kind": "teardown", "counter": counter, "reason": pt[0]}

        if kind == FRAME_LINK_DATA:
            return {"kind": "data", "counter": counter, "payload": pt}

        raise ProtocolError(f"unknown encrypted frame kind: {kind}")

    def tick(self, now_ms: int) -> List[bytes]:
        if self.state in ("PENDING", "HANDSHAKE", "CLOSED"):
            return []
        interval = self.keepalive_ms()
        if self.state == "ACTIVE":
            if now_ms - self.last_inbound_ms >= 2 * interval:
                self.state = "STALE"
                self.stale_since_ms = now_ms
                return [self.send_keepalive(now_ms, is_response=False)]
            return []
        if self.state == "STALE":
            if self.stale_since_ms is not None and now_ms - self.stale_since_ms >= interval:
                self._erase_keys()
                self.state = "CLOSED"
            return []
        return []


class LinkChannel:
    """Reliable, ordered, typed message channel over an active ReticulumLink."""

    def __init__(
        self,
        link: ReticulumLink,
        window: int = DEFAULT_CHANNEL_WINDOW,
        max_retries: int = DEFAULT_CHANNEL_MAX_RETRIES,
    ) -> None:
        if window < 1:
            raise ProtocolError("channel window must be >= 1")
        self.link = link
        self.window = window
        self.max_retries = max_retries
        self._next_send_seq = 0
        self._next_recv_seq = 0
        self._unacked: Dict[int, Tuple[int, bytes, int, int]] = {}
        self._received: Dict[int, Tuple[int, bytes]] = {}
        self._reorder: Dict[int, Tuple[int, bytes]] = {}

    def _base_rto_ms(self) -> int:
        return max(self.link.rtt_ms * 2, 100)

    def send(self, msg_type: int, payload: bytes, now_ms: int) -> Tuple[int, bytes]:
        if msg_type < 0 or msg_type > 0xFFFF:
            raise ProtocolError("msg_type must be 0..=65535")
        if len(self._unacked) >= self.window:
            raise ProtocolError("channel send window full")
        seq = self._next_send_seq
        self._next_send_seq += 1
        wire = bytes([CHANNEL_SUBTYPE_MSG]) + struct.pack(">HI", msg_type, seq) + payload
        frame = self.link.send_data(wire, now_ms)
        self._unacked[seq] = (msg_type, payload, now_ms, 0)
        return seq, frame

    def receive_payload(
        self, data: bytes, now_ms: int
    ) -> Tuple[List[Tuple[int, int, bytes]], List[bytes]]:
        if not data:
            raise ProtocolError("empty channel payload")
        subtype = data[0]
        if subtype == CHANNEL_SUBTYPE_ACK:
            if len(data) != 5:
                raise ProtocolError("invalid CHANNEL_ACK")
            (seq,) = struct.unpack(">I", data[1:5])
            self._unacked.pop(seq, None)
            return [], []

        if subtype != CHANNEL_SUBTYPE_MSG or len(data) < 7:
            raise ProtocolError("invalid CHANNEL_MSG")
        msg_type, seq = struct.unpack(">HI", data[1:7])
        payload = data[7:]

        prev = self._received.get(seq)
        if prev is not None:
            if prev == (msg_type, payload):
                ack = self.link.send_data(
                    bytes([CHANNEL_SUBTYPE_ACK]) + struct.pack(">I", seq), now_ms
                )
                return [], [ack]
            self.link.force_close()
            raise ProtocolError("conflicting duplicate channel sequence")

        if seq < self._next_recv_seq:
            self.link.force_close()
            raise ProtocolError("stale unknown sequence")
        if seq >= self._next_recv_seq + self.window:
            raise ProtocolError("channel sequence outside receive window")

        self._received[seq] = (msg_type, payload)
        self._reorder[seq] = (msg_type, payload)
        ack = self.link.send_data(
            bytes([CHANNEL_SUBTYPE_ACK]) + struct.pack(">I", seq), now_ms
        )

        delivered: List[Tuple[int, int, bytes]] = []
        while self._next_recv_seq in self._reorder:
            mt, pl = self._reorder.pop(self._next_recv_seq)
            delivered.append((self._next_recv_seq, mt, pl))
            self._next_recv_seq += 1
        return delivered, [ack]

    def tick(self, now_ms: int) -> List[bytes]:
        if self.link.state == "CLOSED":
            return []
        outbound: List[bytes] = []
        base_rto = self._base_rto_ms()
        for seq in sorted(list(self._unacked.keys())):
            msg_type, payload, sent_at, retries = self._unacked[seq]
            rto = base_rto * (1 << retries)
            if now_ms - sent_at >= rto:
                if retries >= self.max_retries:
                    self.link.force_close()
                    return []
                wire = (
                    bytes([CHANNEL_SUBTYPE_MSG])
                    + struct.pack(">HI", msg_type, seq)
                    + payload
                )
                outbound.append(self.link.send_data(wire, now_ms))
                self._unacked[seq] = (msg_type, payload, now_ms, retries + 1)
        return outbound


class BufferMux:
    """Multiplexed credit-controlled byte streams over a LinkChannel."""

    def __init__(
        self,
        channel: LinkChannel,
        stream_credit: int = DEFAULT_STREAM_CREDIT,
        link_credit: int = DEFAULT_LINK_CREDIT,
        max_streams: int = MAX_BUFFER_STREAMS,
    ) -> None:
        self.channel = channel
        self.stream_credit = stream_credit
        self.link_credit = link_credit
        self.max_streams = max_streams
        self._send_credit: Dict[int, int] = {}
        self._recv_buf: Dict[int, bytearray] = {}
        self._recv_eof: Dict[int, bool] = {}
        self._send_eof: Dict[int, bool] = {}
        self._link_send_credit = link_credit
        self._link_recv_used = 0

    def _active_stream_ids(self) -> set[int]:
        return set(self._send_credit.keys()) | set(self._recv_buf.keys())

    def open_stream(self, stream_id: int) -> None:
        if stream_id < 0 or stream_id > MAX_STREAM_ID:
            raise ProtocolError("stream_id out of range 0..=16383")
        if stream_id not in self._active_stream_ids():
            if len(self._active_stream_ids()) >= self.max_streams:
                raise ProtocolError("max active buffer streams reached")
        self._send_credit.setdefault(stream_id, self.stream_credit)
        self._recv_buf.setdefault(stream_id, bytearray())
        self._recv_eof.setdefault(stream_id, False)
        self._send_eof.setdefault(stream_id, False)

    def write(
        self, stream_id: int, data: bytes, now_ms: int, eof: bool = False
    ) -> List[bytes]:
        if stream_id < 0 or stream_id > MAX_STREAM_ID:
            raise ProtocolError("stream_id out of range")
        if stream_id not in self._send_credit:
            self.open_stream(stream_id)
        if self._send_eof.get(stream_id, False):
            raise ProtocolError("cannot write after EOF")
        if len(data) > self._send_credit[stream_id] or len(data) > self._link_send_credit:
            raise ProtocolError("stream or link credit exceeded")

        max_chunk = self.channel.link.max_plaintext_len() - 10
        if max_chunk < 1:
            raise ProtocolError("MTU too small for BufferMux")

        chunks: List[bytes] = []
        if not data:
            chunks = [b""]
        else:
            for i in range(0, len(data), max_chunk):
                chunks.append(data[i : i + max_chunk])
        if len(self.channel._unacked) + len(chunks) > self.channel.window:
            raise ProtocolError("channel window insufficient for stream write")

        frames: List[bytes] = []
        for idx, chunk in enumerate(chunks):
            flags = STREAM_FLAG_EOF if (eof and idx == len(chunks) - 1) else 0
            wire = struct.pack(">HB", stream_id, flags) + chunk
            _, frame = self.channel.send(STREAM_MSG_DATA, wire, now_ms)
            frames.append(frame)

        self._send_credit[stream_id] -= len(data)
        self._link_send_credit -= len(data)
        if eof:
            self._send_eof[stream_id] = True
        return frames

    def on_channel_message(self, msg_type: int, payload: bytes) -> None:
        if msg_type == STREAM_MSG_DATA:
            if len(payload) < 3:
                raise ProtocolError("invalid STREAM_DATA")
            stream_id, flags = struct.unpack(">HB", payload[:3])
            chunk = payload[3:]
            if stream_id > MAX_STREAM_ID:
                raise ProtocolError("stream_id out of range")
            if stream_id not in self._recv_buf:
                if len(self._active_stream_ids()) >= self.max_streams:
                    raise ProtocolError("max active buffer streams reached")
            if self._recv_eof.get(stream_id, False):
                raise ProtocolError("data received after stream EOF")
            cur_len = len(self._recv_buf.get(stream_id, b""))
            if cur_len + len(chunk) > self.stream_credit:
                raise ProtocolError("inbound stream credit exceeded")
            if self._link_recv_used + len(chunk) > self.link_credit:
                raise ProtocolError("inbound link credit exceeded")

            if stream_id not in self._recv_buf:
                self._send_credit.setdefault(stream_id, self.stream_credit)
                self._recv_buf[stream_id] = bytearray()
                self._recv_eof[stream_id] = False
                self._send_eof.setdefault(stream_id, False)
            self._recv_buf[stream_id].extend(chunk)
            self._link_recv_used += len(chunk)
            if flags & STREAM_FLAG_EOF:
                self._recv_eof[stream_id] = True
            return

        if msg_type == STREAM_MSG_CREDIT:
            if len(payload) != 6:
                raise ProtocolError("invalid STREAM_CREDIT")
            stream_id, delta = struct.unpack(">HI", payload)
            if stream_id not in self._send_credit:
                raise ProtocolError("credit for unknown stream")
            self._send_credit[stream_id] = min(
                self.stream_credit, self._send_credit[stream_id] + delta
            )
            self._link_send_credit = min(
                self.link_credit, self._link_send_credit + delta
            )
            return

        raise ProtocolError(f"unexpected BufferMux msg_type: {msg_type}")

    def read(
        self, stream_id: int, max_bytes: int, now_ms: int
    ) -> Tuple[bytes, bool, List[bytes]]:
        if stream_id not in self._recv_buf:
            raise ProtocolError("unknown stream_id")
        if max_bytes < 0:
            raise ProtocolError("max_bytes must be >= 0")
        buf = self._recv_buf[stream_id]
        n = min(len(buf), max_bytes)
        out = bytes(buf[:n])
        del buf[:n]
        self._link_recv_used -= n
        eof = self._recv_eof.get(stream_id, False) and len(buf) == 0
        frames: List[bytes] = []
        if n > 0:
            wire = struct.pack(">HI", stream_id, n)
            _, frame = self.channel.send(STREAM_MSG_CREDIT, wire, now_ms)
            frames.append(frame)
        return out, eof, frames
