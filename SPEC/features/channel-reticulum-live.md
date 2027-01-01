# channel.reticulum.live

**Release:** 1.22.1

Wire-level RNode KISS framing and live TCP/UDP AutoInterface-style peer bridges
for `channel.reticulum`.

Wire envelope `v` remains 1.

## Constants

| Name | Value |
|---|---|
| `KISS_FEND` | `0xC0` |
| `KISS_FESC` | `0xDB` |
| `KISS_TFEND` | `0xDC` |
| `KISS_TFESC` | `0xDD` |
| `KISS_CMD_DATA` | `0x00` |
| `KISS_CMD_TXDELAY` | `0x01` |
| `KISS_CMD_P` | `0x02` |
| `KISS_CMD_SLOTTIME` | `0x03` |
| `KISS_CMD_TXTAIL` | `0x04` |
| `KISS_CMD_FULLDUPLEX` | `0x05` |
| `KISS_CMD_READY` | `0x0F` |
| `KISS_CMD_RETURN` | `0xFF` |
| `RNODE_LORA_MTU` | 500 |

## KISS Framing

- `kiss_encode(payload, cmd=KISS_CMD_DATA, mtu=RNODE_LORA_MTU)`:
  - Rejects `cmd` outside `0..=255` or `mtu < 1`.
  - Rejects empty payload when `cmd == KISS_CMD_DATA`.
  - Rejects `len(payload) > mtu`.
  - Escapes `0xC0` as `0xDB 0xDC` and `0xDB` as `0xDB 0xDD`.
  - Wraps as `[0xC0, cmd, ...escaped_payload, 0xC0]`.
- `kiss_decode(frame, mtu=RNODE_LORA_MTU)`:
  - Requires `len(frame) >= 3`, leading `0xC0`, trailing `0xC0`, and no
    unescaped `0xC0` inside the body.
  - Rejects dangling `0xDB` or any escape byte other than `0xDC` or `0xDD`.
  - Rejects empty payload for `cmd == KISS_CMD_DATA` and any `len(payload) > mtu`.
  - Returns `{"cmd": int, "payload": bytes}`.
- `KissStreamDecoder(mtu=RNODE_LORA_MTU)`:
  - `feed(chunk)` extracts zero or more complete KISS frames across arbitrary
    chunk boundaries, ignoring consecutive `0xC0` sync delimiters.

## Live TCP and UDP Peer Bridges

- `TcpReticulumBridge`: binds a local TCP socket (ephemeral port `0` supported)
  and exchanges KISS-framed `channel.reticulum` datagrams (default MTU 512 for
  LAN sockets, 500 for LoRa RNode).
- `UdpReticulumBridge`: binds a local UDP socket and exchanges one KISS frame
  per UDP datagram.
- Browser safety in TypeScript: `kissEncode`, `kissDecode`, and
  `KissStreamDecoder` are pure JS and safe in browsers. `isLiveSocketSupported()`
  reports whether Node sockets are available; calling live bridge socket methods
  in a browser raises `ProtocolError` without breaking browser bundles.
