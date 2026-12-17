# channel.reticulum

**Release:** 1.20.1

Reticulum-style destination URI and an in-memory datagram bus. Peers announce on
an `auto` or `rnode` segment. Messages and files are sealed with `crypto.box`
(X25519 and ChaCha20-Poly1305). File bodies are split into canonical JSON
fragments that fit a 512-byte UTF-8 datagram. Adapter bytes only: no RNS
packets, sockets, multicast, or serial ports.

See also `wire.channel` for shared address rules and `channel-adapters.md` for
the in-memory bus shape.

## Constants

| Name | Value |
|---|---|
| `MAX_PACKET_BYTES` | 512 |
| `DEFAULT_MAX_CHUNKS` | 32 |
| `DEFAULT_MAX_FILE_BYTES` | 4096 |

Message AAD is UTF-8 `channel.reticulum.msg`. File AAD is UTF-8
`channel.reticulum.file`. The nonce is 12 bytes, supplied by the caller.

## Address

Form, exact, no case folding:

`reticulum:` plus 32 lowercase hex digits (16-byte destination hash).

`parse_address` stores `canonical` as the input. `scheme` and `cap` are
`reticulum`.

On rejection `scheme`, `canonical`, and `cap` are empty. Reject uppercase
scheme or hex, 31 or 33 hex digits, empty rest, `://`, `@`, `?`, `#`, a
trailing slash, `/auto`, and `/rnode`. The interface is not part of the URI.

`is_connect_allowed` is true when parse succeeds.

`LinkMesh.join` on a reticulum URI returns false. `HOP_CAP` is unchanged.

## Bus

Same operations as `AdapterBus`: `listen`, `dial`, `send`, `recv`, `close`.
Inbox items are `{data, from}`. `data` is lowercase hex. Decoded length MUST be
`1..=512`. Odd length, empty, uppercase hex, and 513 decoded bytes fail.

Factory: `reticulum_bus()` / `reticulum_bus()` / `reticulumBus()` with scheme
`reticulum` and 512-byte payloads.

## Discovery

`announce(segment, destination_hex, public_hex)`. `segment` is only `auto` or
`rnode`. Destination is 32 lowercase hex. Public is 64 lowercase hex (32-byte
X25519). Anything else is rejected. A repeat of the same segment and
destination replaces the public key.

`discover(segment)` returns `{destination, public}` sorted by destination. The
other segment is invisible. No expiry and no sockets.

## Messages and files

`seal_message` / `open_message` use `crypto.box` with the message AAD.
`split_file` seals the file with the file AAD, then splits the sealed bytes.
`open_file` opens with the file AAD. Length and authentication failures follow
the `crypto.box` table.

## File chunks

Canonical JSON (wire-v1 §1), UTF-8, length `<= 512`, keys exactly `count`,
`id`, `index`, `payload` in that order. `id` is lowercase hex SHA-256 of the
sealed box. Same integer, hex, duplicate-key, and whitespace rejects as
`channel.meshtastic` fragments.

```
digit_width = decimal length of max_chunks
overhead    = 104 + 2 * digit_width
slice_cap   = (512 - overhead) // 2
```

Defaults: width 2, overhead 108, `slice_cap` 202. Reject `max_chunks < 1`,
`max_file < 1`, empty file, `len(file) > max_file`, `slice_cap < 1`, or
`ceil(len(sealed) / slice_cap) > max_chunks`. Each datagram is at most 512
UTF-8 bytes.

`FileBuffer.push` matches meshtastic reassembly: out of order is valid; an
identical `(id, index)` slice is a no-op; a different slice is rejected and the
stored slice stays; a second `count` is rejected and the first stays. A full
set is concatenated and kept only when SHA-256 equals `id`. The return is those
sealed bytes. A hash miss drops that `id` and returns nothing. Opening the file
is `open_file`, so a relay can reassemble without the recipient key.

## Hop

`route(directory, origin_segment, dest_hex)` returns `{mode, via}`.

- `direct` and `via: ""` when `dest` is announced on `origin_segment`.
- Otherwise `hop` when some other hash is announced on both `auto` and `rnode`
  with the same public key, and `dest` is announced on the other segment. `via`
  is the lexicographically smallest such hash.
- Otherwise `mode: "none"` and `via: ""`. That is a result, not an error.
- A relay whose two publics differ is ignored. `dest` is not its own relay.
  Same-segment delivery stays `direct` even if a relay exists.