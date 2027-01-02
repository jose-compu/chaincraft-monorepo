# channel.reticulum.link

**Release:** 1.23.0

Forward-secret ephemeral X25519 links, reliable ordered `Channel` framing,
and multiplexed credit-controlled `Buffer` byte streams over
`channel.reticulum` and `channel.reticulum.transport`.

Wire envelope `v` remains 1. All existing `channel.reticulum`,
`protocol.lxmf`, `channel.reticulum.transport`, and
`channel.reticulum.live` formats remain unchanged and backwards-compatible.

Each state machine is deterministic and tick-driven: callers supply timestamps
in integer milliseconds, explicit randomness or ephemeral keys, and inbound
bytes, and receive outbound frames and events.

## Constants

| Name | Value |
|---|---|
| `LINK_ID_DOMAIN` | UTF-8 `channel.reticulum.link.id` |
| `LINK_PROOF_DOMAIN` | UTF-8 `channel.reticulum.link.proof` |
| `LINK_IDENTIFY_DOMAIN` | UTF-8 `channel.reticulum.link.identify` |
| `LINK_KEY_INFO_I2R` | UTF-8 `channel.reticulum.link.key.i2r` |
| `LINK_KEY_INFO_R2I` | UTF-8 `channel.reticulum.link.key.r2i` |
| `CIPHER_SUITE_X25519_CHACHA20_POLY1305` | `0x01` |
| `DEFAULT_LINK_MTU` | `500` |
| `MIN_LINK_MTU` | `128` |
| `MAX_LINK_MTU` | `512` |
| `NONCE_PREFIX_I2R` | `b"I2R\x00"` (4 bytes) |
| `NONCE_PREFIX_R2I` | `b"R2I\x00"` (4 bytes) |
| `REPLAY_WINDOW_SIZE` | `64` |
| `MIN_KEEPALIVE_MS` | `5000` |
| `MAX_KEEPALIVE_MS` | `360000` |
| `DEFAULT_CHANNEL_WINDOW` | `16` |
| `DEFAULT_CHANNEL_MAX_RETRIES` | `5` |
| `MAX_BUFFER_STREAMS` | `16` |
| `MAX_STREAM_ID` | `16383` |
| `DEFAULT_STREAM_CREDIT` | `4096` |
| `DEFAULT_LINK_CREDIT` | `16384` |
| `MAX_PENDING_HANDSHAKES` | `32` |
| `HANDSHAKE_TIMEOUT_PER_HOP_MS` | `6000` |

## Frame Format (Native Profile)

All multi-byte integers are unsigned big-endian. Frames fit inside the 512-byte
`channel.reticulum` datagram and the 500-byte `RNODE_LORA_MTU`.

| Kind | Name | Layout |
|---|---|---|
| `0x01` | `LINK_REQUEST` | `[0x01][dest:16][ephem_pub:32][nonce:16][mtu:2][suite_count:1][suites:N]` |
| `0x02` | `LINK_PROOF` | `[0x02][link_id:16][ephem_pub:32][suite:1][sig:64]` |
| `0x03` | `LINK_RTT` | Encrypted frame, plaintext `[rtt_ms:4]` |
| `0x04` | `LINK_IDENTIFY` | Encrypted frame, plaintext `[sign_pub:32][sig:64]` |
| `0x05` | `LINK_KEEPALIVE` | Encrypted frame, plaintext `[0x00]` (probe) or `[0x01]` (response) |
| `0x06` | `LINK_TEARDOWN` | Encrypted frame, plaintext `[reason:1]` |
| `0x07` | `LINK_DATA` | Encrypted frame, plaintext is application, channel, or resource payload |

Encrypted frame layout (41 bytes overhead: 25-byte header + 16-byte tag):
`[kind:1][link_id:16][counter:8][ciphertext_and_tag]`.

## Three-Packet Handshake and Session Keys

1. **Link request (`0x01`).** Initiator generates a fresh 32-byte ephemeral
   X25519 key pair and 16-byte random nonce, specifies `mtu` in
   `MIN_LINK_MTU..=MAX_LINK_MTU`, and lists offered cipher suites (must include
   `0x01`).
   `link_id = SHA-256(LINK_ID_DOMAIN || ":" || dest || request_frame)[0..16]`.
   Transport relays may record the reverse path for `link_id` in
   `LinkRelayTable` with bounded capacity (`MAX_PENDING_HANDSHAKES`) and
   per-hop expiry (`max(hops, 1) * HANDSHAKE_TIMEOUT_PER_HOP_MS`).
2. **Link proof (`0x02`).** Responder generates a fresh ephemeral X25519 key
   pair, selects `0x01`, builds `proof_body = [0x02][link_id:16][ephem_pub:32][suite:1]`,
   computes `transcript_hash = SHA-256(request_frame || proof_body)`, and signs
   `SHA-256(LINK_PROOF_DOMAIN || ":" || dest || link_id || transcript_hash)`
   with its long-term Ed25519 identity key. Initiator verifies the signature
   against the responder's announced Ed25519 public key.
3. **Session key derivation.** Both sides compute X25519 shared secret and
   reject an all-zero 32-byte secret. Using HKDF-SHA256 (RFC 5869) with
   `salt = transcript_hash` and `ikm = shared_secret`:
   - `key_i2r = HKDF-Expand(prk, LINK_KEY_INFO_I2R, 32)`
   - `key_r2i = HKDF-Expand(prk, LINK_KEY_INFO_R2I, 32)`
   Ephemeral secrets are zeroed/erased immediately after derivation.
   AEAD is ChaCha20-Poly1305 with 12-byte nonce `dir_prefix || counter_be64`
   and 25-byte AAD `[kind:1][link_id:16][counter:8]`.
4. **RTT measurement (`0x03`).** Initiator computes elapsed milliseconds since
   sending `LINK_REQUEST` and sends encrypted `LINK_RTT`. Responder verifies
   and records `rtt_ms = max(local_rtt_ms, reported_rtt_ms)`, activating the
   link. Neither side accepts or sends `LINK_DATA` before `ACTIVE`.

## Replay Window, Identification, Keepalive, and Teardown

- **Replay window:** 64-packet sliding window per inbound direction. Duplicate
  counters and counters older than `highest - 63` are rejected. The window
  advances only after AEAD authentication succeeds.
- **Optional initiator identification (`0x04`):** Initiator is anonymous by
  default. It may send `LINK_IDENTIFY` containing its 32-byte Ed25519 public
  key and 64-byte signature over
  `SHA-256(LINK_IDENTIFY_DOMAIN || ":" || link_id || transcript_hash)`.
- **Keepalive (`0x05`) and teardown (`0x06`):** Keepalive interval is
  `clamp(max(rtt_ms, 1) * 10, MIN_KEEPALIVE_MS, MAX_KEEPALIVE_MS)`. After
  `2 * keepalive_ms` without authenticated inbound traffic, state becomes
  `STALE` and a probe (`0x00`) is sent; after another `keepalive_ms` without
  authenticated traffic, state becomes `CLOSED`. Receiving a probe emits a
  response (`0x01`). Authenticated teardown transitions to `CLOSED` and erases
  session keys. `CLOSED` is terminal.

## Reliable Ordered Channel

Carried inside `LINK_DATA` (`0x07`):
- `0x10` `CHANNEL_MSG`: `[0x10][msg_type:2][seq:4][payload]`
- `0x11` `CHANNEL_ACK`: `[0x11][seq:4]`

Each direction assigns monotonically increasing 32-bit sequence numbers from 0.
Out-of-order messages within `window` (default 16) are buffered and delivered
in order. Identical duplicates are re-acknowledged without duplicate delivery;
a conflicting payload or `msg_type` for an already received sequence closes
the link as a protocol violation. Retransmission uses exponential backoff
`max(rtt_ms * 2, 100) * 2^attempt`; exhausting `max_retries` closes the link.

## Buffer Streams

Multiplexed over `Channel` using reserved message types:
- `0xFF00` `STREAM_DATA`: `[stream_id:2][flags:1][data]` (`flags & 0x01` = EOF)
- `0xFF01` `STREAM_CREDIT`: `[stream_id:2][credit_delta:4]`

Up to `MAX_BUFFER_STREAMS = 16` active streams with ids in `0..=16383`.
Credit-based flow control enforces both per-stream credit
(`DEFAULT_STREAM_CREDIT = 4096`) and link-wide credit
(`DEFAULT_LINK_CREDIT = 16384`). Exceeding credit, stream id range, or active
stream count is rejected without mutating state.
