# channel.meshtastic

**Release:** 1.21.0

Meshtastic LoRa channel URI and an in-memory datagram bus. Envelope bytes MAY be
split into canonical JSON fragments that fit a 237-byte UTF-8 datagram. Adapter
bytes only: no ACK, timeout, PHY, or PSK.

See also `wire.channel` for shared address rules and `channel-adapters.md` for
the in-memory bus shape.

## Constants

| Name | Value |
|---|---|
| `DATA_PAYLOAD_LEN` | 237 |
| `MESHTASTIC_PORTNUM` | 256 |
| `DEFAULT_MAX_FRAGMENTS` | 16 |
| `DEFAULT_MAX_ENVELOPE_BYTES` | 1024 |

Meshtastic text chat uses port 1; this port is not chat.

## Address

Form, exact, no case folding:

`meshtastic:!<8 lowercase hex>` with an optional `/` and one digit `0`–`7`.

`parse_address` stores `canonical` as the input. `scheme` and `cap` are
`meshtastic`. `meshtastic:!00000001` and `meshtastic:!00000001/0` are
different addresses.

On rejection `scheme`, `canonical`, and `cap` are empty. Reject uppercase
scheme or hex, a missing `!`, 7 or 9 hex digits, `/8`, `/00`, a trailing
slash, `://`, userinfo, `?`, `#`, and a PSK marker in the URI.

`is_connect_allowed` is true when parse succeeds.

`LinkMesh.join` on a meshtastic URI returns false. `HOP_CAP` is unchanged.

## Bus

Same operations as `AdapterBus`: `listen`, `dial`, `send`, `recv`, `close`.
Inbox items are `{data, from}`. `data` is lowercase hex. Decoded length MUST be
`1..=237`. Odd length, empty, and uppercase hex fail. 238 decoded bytes fail.
The bus does not parse fragments.

Factory: `meshtastic_bus()` / `meshtastic_bus()` / `meshtasticBus()` with
scheme `meshtastic` and 237-byte payloads.

## Fragments

Canonical JSON (wire-v1 §1), UTF-8, length `<= 237`, keys exactly `count`,
`id`, `index`, `payload` in that order. `id` is 64 lowercase hex. `index` and
`count` are integers with no leading zeros in the wire form. `payload` is
non-empty lowercase hex of one envelope slice. Parse with the canonical parser;
`JSON.parse` alone is non-conformant in TypeScript.

Reject booleans, floats, exponent tokens, strings where integers are required,
extra keys, duplicate keys, whitespace, `count < 1`, `index < 0`,
`index >= count`, empty payload, odd or uppercase hex, and any datagram longer
than 237 bytes.

### Split

`split_envelope(body, max_count, max_envelope)` slices the given envelope
bytes. It does not re-encode them. The body MUST already parse as one envelope.
`id` in every fragment is that envelope's `id`.

```
digit_width = decimal length of max_count
overhead    = 104 + 2 * digit_width
slice_cap   = (237 - overhead) // 2
```

Defaults: width 2, overhead 108, `slice_cap` 64. Reject when `max_count < 1`,
`max_envelope < 1`, `slice_cap < 1`, the body is empty or not an envelope,
`len(body) > max_envelope`, or `ceil(len(body) / slice_cap) > max_count`.

### Reassembly

`FragmentBuffer.push` keeps partials per `id` until dropped. Out of order is
valid. The same `(id, index)` and the same slice is a no-op. A different slice
for that pair is rejected and the stored slice stays. A second `count` for an
`id` is rejected and the first count stays. A full set is concatenated in index
order, parsed as one envelope, and kept only when `envelope.id` equals the
fragment `id`. The returned body is those bytes. The `id` is then forgotten.

A full set that fails parse, or whose id mismatches, drops that `id` and applies
nothing.

Python raises `ProtocolError` on a bad fragment and returns no envelope while
the set is incomplete. Rust returns `Err(Error::Protocol)` and
`Ok(None)` / `Ok(Some(bytes))`. TypeScript raises `ProtocolError`.

Vectors are `conformance/vectors/channel-meshtastic.json` and
`conformance/vectors/channel-meshtastic-fragments.json`.