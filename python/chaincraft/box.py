"""X25519 sealed box — SPEC/features/crypto-box.md."""

from __future__ import annotations

from typing import Optional

__all__ = ["public_key", "seal", "open_box"]

_KEY_LEN = 32
_NONCE_LEN = 12
_TAG_LEN = 16


def _backend():
    try:
        from cryptography.hazmat.primitives.asymmetric import x25519
        from cryptography.hazmat.primitives.ciphers.aead import ChaCha20Poly1305
        from cryptography.hazmat.primitives import serialization
    except ImportError as exc:  # pragma: no cover - depends on environment
        raise ImportError(
            "crypto.box requires the 'cryptography' package: pip install chaincraft[ed25519]"
        ) from exc
    return x25519, ChaCha20Poly1305, serialization


def _require_len(name: str, data: bytes, size: int) -> None:
    if len(data) != size:
        raise ValueError(f"{name} must be {size} bytes")


def _shared(sender_secret: bytes, recipient_public: bytes) -> Optional[bytes]:
    x25519, _, serialization = _backend()
    private = x25519.X25519PrivateKey.from_private_bytes(sender_secret)
    public = x25519.X25519PublicKey.from_public_bytes(recipient_public)
    secret = private.exchange(public)
    if secret == b"\x00" * _KEY_LEN:
        return None
    return secret


def public_key(secret: bytes) -> bytes:
    _require_len("secret", secret, _KEY_LEN)
    x25519, _, serialization = _backend()
    private = x25519.X25519PrivateKey.from_private_bytes(secret)
    return private.public_key().public_bytes(
        encoding=serialization.Encoding.Raw,
        format=serialization.PublicFormat.Raw,
    )


def seal(
    plaintext: bytes,
    nonce: bytes,
    recipient_public: bytes,
    sender_secret: bytes,
    aad: bytes = b"",
) -> bytes:
    _require_len("sender secret", sender_secret, _KEY_LEN)
    _require_len("recipient public", recipient_public, _KEY_LEN)
    _require_len("nonce", nonce, _NONCE_LEN)
    shared = _shared(sender_secret, recipient_public)
    if shared is None:
        raise ValueError("zero shared secret")
    _, ChaCha20Poly1305, _ = _backend()
    aead = ChaCha20Poly1305(shared)
    ciphertext = aead.encrypt(nonce, plaintext, aad)
    return nonce + ciphertext


def open_box(
    box: bytes,
    sender_public: bytes,
    recipient_secret: bytes,
    aad: bytes = b"",
) -> Optional[bytes]:
    _require_len("recipient secret", recipient_secret, _KEY_LEN)
    _require_len("sender public", sender_public, _KEY_LEN)
    if len(box) < _NONCE_LEN + _TAG_LEN:
        return None
    nonce = box[:_NONCE_LEN]
    payload = box[_NONCE_LEN:]
    shared = _shared(recipient_secret, sender_public)
    if shared is None:
        return None
    _, ChaCha20Poly1305, _ = _backend()
    aead = ChaCha20Poly1305(shared)
    try:
        return aead.decrypt(nonce, payload, aad)
    except Exception:
        return None