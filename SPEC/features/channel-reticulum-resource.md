# channel.reticulum.resource

**Release:** 1.23.0

Resumable, compressed, windowed multi-part transfers for larger payloads
(chain snapshots, state sync, and blobs) over an active
`channel.reticulum.link`.

Wire envelope `v` remains 1. All resource frames travel inside `LINK_DATA`
(`0x07`) frames on an active link and fit within the negotiated link MTU.

## Constants

| Name | Value |
|---|---|
| `RESOURCE_ID_DOMAIN` | UTF-8 `channel.reticulum.resource.id` |
| `RESOURCE_PROOF_DOMAIN` | UTF-8 `channel.reticulum.resource.proof` |
| `RESOURCE_CHECKPOINT_AAD` | UTF-8 `channel.reticulum.resource.checkpoint` |
| `DEFAULT_MAX_RESOURCE_BYTES` | `16777216` (16 MiB) |
| `DEFAULT_SEGMENT_BYTES` | `1048576` (1 MiB) |
| `DEFAULT_MAX_CONCURRENT_RESOURCES` | `4` |
| `COMP_NONE` | `0x00` |
| `COMP_DEFLATE_RAW` | `0x01` (RFC 1951 raw DEFLATE) |
| `WINDOW_MIN` | `2` |
| `WINDOW_INIT` | `2` |
| `WINDOW_MAX_VERY_SLOW` | `4` |
| `WINDOW_MAX_SLOW` | `10` |
| `WINDOW_MAX_FAST` | `64` |
| `DEFAULT_RESOURCE_MAX_RETRIES` | `5` |

## Frame Format

Carried inside `LINK_DATA` (`0x07`), big-endian unsigned integers:

| Subtype | Name | Layout |
|---|---|---|
| `0x20` | `RESOURCE_ADV` | `[0x20][resource_id:16][kind_len:1][kind][orig_len:4][xfer_len:4][part_size:2][part_count:4][comp:1][seg_index:2][seg_count:2][orig_hash:32][xfer_hash:32][expires_at:8]` |
| `0x21` | `RESOURCE_ACCEPT` | `[0x21][resource_id:16][base_index:4][contiguous:4][bitmap_len:2][bitmap]` |
| `0x22` | `RESOURCE_REJECT` | `[0x22][resource_id:16][reason:1]` |
| `0x23` | `RESOURCE_PART` | `[0x23][resource_id:16][part_index:4][data]` |
| `0x24` | `RESOURCE_SACK` | `[0x24][resource_id:16][base_index:4][contiguous:4][bitmap_len:2][bitmap]` |
| `0x25` | `RESOURCE_PROOF` | `[0x25][resource_id:16][proof:32]` |
| `0x26` | `RESOURCE_CANCEL` | `[0x26][resource_id:16][reason:1]` |

`resource_id = SHA-256(RESOURCE_ID_DOMAIN || ":" || orig_hash || seg_index_be16 || seg_count_be16)[0..16]`.
`proof = SHA-256(RESOURCE_PROOF_DOMAIN || ":" || resource_id || orig_hash || xfer_hash)`.

## Advertisement and Compression

Before allocating storage, the receiver checks:
- `orig_len <= max_resource_bytes`
- `comp` is `COMP_NONE` (`0x00`) or `COMP_DEFLATE_RAW` (`0x01`)
- `part_size >= 1` and `part_count == (0 if xfer_len == 0 else ceil(xfer_len / part_size))`
- `seg_count >= 1` and `seg_index < seg_count`
- `now <= expires_at`
- `resource_id` matches the canonical derivation
- concurrent active incoming resources `< max_concurrent_resources`

Native profile compresses with raw DEFLATE (RFC 1951) and selects `COMP_NONE`
when compressed bytes are not strictly smaller than original bytes. Receivers
decompress up to `orig_len` and reject truncated streams, trailing bytes, or
expansion past `orig_len`. Receivers accept any valid RFC 1951 encoding.

## Parts, Selective-ACK Bitmaps, and Adaptive Window

- Each part carries `resource_id` and `part_index`, sized to fit the
  negotiated link MTU (`part_size <= link_mtu - 62`).
- Selective-ACK bitmaps encode part `base_index + i` at bit `i % 8` (LSB
  first) of byte `i // 8`, alongside `contiguous` (the cumulative contiguous
  received count from index 0). Unused padding bits in the final bitmap byte
  MUST be zero; nonzero padding bits are rejected.
- Identical duplicate parts are ignored; conflicting bytes for an already
  received `part_index` abort the transfer.
- Adaptive window starts at `WINDOW_INIT = 2`, increments by 1 on a clean
  window up to the link speed cap (`4` very slow, `10` slow, `64` fast),
  and halves down to `WINDOW_MIN = 2` on loss or timeout. Only missing parts
  are retransmitted; exceeding `max_retries` fails the transfer.

## Resume, Checkpoints, Completion, and Cancellation

- A receiver checkpoint persists the advertisement, received parts, bitmap,
  and peer Ed25519 identity (never link session keys), encrypted at rest with
  ChaCha20-Poly1305 using `RESOURCE_CHECKPOINT_AAD`.
- After a disconnect, reconnecting to the same authenticated identity and
  offering the same `resource_id`, `orig_hash`, and `xfer_hash` before
  `expires_at` resumes from the receiver's existing bitmap. A changed digest
  or expired checkpoint starts a new transfer.
- On receiving all parts, the receiver reassembles in index order, verifies
  `xfer_hash`, decompresses, and verifies `orig_len` and `orig_hash` before
  delivering the payload and emitting `RESOURCE_PROOF`. Any mismatch discards
  the segment without exposing partial bytes. Cancellation (`0x26`) releases
  all buffers.
