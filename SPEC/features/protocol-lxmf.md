# protocol.lxmf

**Release:** 1.23.0

LXMF-style store-and-forward messaging protocol layered on `channel.reticulum`.
Messages are end-to-end sealed with `crypto.box` (X25519 and ChaCha20-Poly1305)
and signed with Ed25519 (`crypto.ed25519`). Propagation nodes hold sealed
envelopes for offline destinations, deduplicate by digest, and sync on
reconnect without ever seeing plaintext. Delivery receipts let senders verify
delivery without exposing message content. Optional proof-of-work stamps bound
relay spam with deterministic difficulty checks.

Wire envelope `v` remains 1.

## Constants

| Name | Value |
|---|---|
| `LXMF_AAD` | UTF-8 `protocol.lxmf.envelope` |
| `LXMF_RECEIPT_DOMAIN` | UTF-8 `protocol.lxmf.receipt` |
| `LXMF_STAMP_DOMAIN` | UTF-8 `protocol.lxmf.stamp` |
| `MAX_TITLE_BYTES` | 128 |
| `MAX_CONTENT_BYTES` | 4096 |
| `MAX_STAMP_DIFFICULTY` | 24 |
| `DEFAULT_PROPAGATION_CAPACITY` | 256 |

## Envelope

Destination and source identifiers are 32 lowercase hex characters (16-byte
Reticulum destination hashes).

Inner plaintext is canonical JSON UTF-8 with keys `content`, `source`,
`timestamp`, `title`:

- `title` UTF-8 byte length <= `MAX_TITLE_BYTES`
- `content` UTF-8 byte length <= `MAX_CONTENT_BYTES`
- `timestamp` non-negative safe integer

The inner UTF-8 bytes are sealed with `crypto.box` using caller-supplied
12-byte `nonce`, recipient X25519 public key, sender X25519 secret key, and
AAD `LXMF_AAD`. The sealed bytes are hex-encoded lowercase as `ciphertext`.

The message `digest` is the lowercase hex SHA-256 of canonical JSON UTF-8 of:
`{"ciphertext", "destination", "sender_box_pub", "sender_sign_pub", "source", "timestamp"}`.

The Ed25519 `signature` signs the 32-byte raw `digest` using the sender's
Ed25519 secret key and is encoded as 128 lowercase hex characters.

## Proof-of-Work Stamp

`stamp_difficulty` is an integer in `0..=MAX_STAMP_DIFFICULTY`. `stamp` is a
non-negative integer.

`stamp_hash(digest, stamp)` is:
`SHA-256(LXMF_STAMP_DOMAIN || ":" || digest_ascii || ":" || decimal(stamp))`.

A stamp satisfies `difficulty` when `difficulty == 0` (and `stamp >= 0`) or
when the number of leading zero bits in `stamp_hash` is `>= difficulty`.
`mine_stamp(digest, difficulty)` returns the smallest non-negative integer
that satisfies `difficulty`.

## Verification and Opening

- `verify_lxmf(envelope, min_difficulty=0)` validates every field format,
  recomputes `digest`, verifies the Ed25519 `signature` over `digest`, checks
  `stamp_difficulty >= min_difficulty`, and verifies the stamp.
- `open_lxmf(envelope, recipient_box_sec, min_difficulty=0)` verifies the
  envelope, opens `ciphertext` with `crypto.box` using `sender_box_pub` and
  `LXMF_AAD`, parses canonical JSON, and confirms `inner.source == source`
  and `inner.timestamp == timestamp`.

## Delivery Receipts

`create_receipt(digest, destination, recipient_sign_sec, delivered_at)` signs
`SHA-256(LXMF_RECEIPT_DOMAIN || ":" || canonical_bytes({"delivered_at", "destination", "digest"}))`
with Ed25519 and returns `{"delivered_at", "destination", "digest", "recipient_sign_pub", "signature"}`.

`verify_receipt(receipt, expected_digest, expected_destination, expected_sign_pub)`
checks all fields and the Ed25519 signature without requiring plaintext.

## Propagation Node

`PropagationNode(min_difficulty=0, capacity=256)`:

- `store(envelope)`: rejects invalid envelopes or stamps below
  `min_difficulty`. Returns `"duplicate"` if `digest` is already stored.
  Otherwise stores the envelope (evicting the oldest stored message if at
  `capacity`) and returns `"stored"`.
- `peek(destination)`: returns stored envelopes for `destination` ordered by
  `(timestamp, digest)` ascending without removing them.
- `sync(destination)`: returns stored envelopes for `destination` ordered by
  `(timestamp, digest)` ascending and removes them from storage.
- `record_receipt(receipt)`: verifies the receipt signature and stores it
  indexed by `digest`.
