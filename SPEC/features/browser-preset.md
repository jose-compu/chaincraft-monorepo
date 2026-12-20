# browser.preset

**Release:** 1.21.0

JSON configuration that constructs the same protocol objects as `node.preset`
without a TCP mesh. Envelopes move on caller-attached `webrtc:` links. The
browser package exports `startBrowser`; Python and Rust expose
`start_browser` with the same keys and behaviour.

## `start_browser(config)` / `startBrowser(config)`

Uses the same `protocol`, `consensus`, `genesis`, `reward`, `reward_schedule`,
`authorities`,
and consensus optional keys as `node.preset`. Unknown keys are rejected.
`listen` and `udp` are rejected. Every `peers` entry MUST parse as an address
whose scheme is `webrtc`.

| Key | Rule |
|---|---|
| `webrtc` | Required. This node's canonical `webrtc:` address (valid peer id). |
| `peers` | Optional list of other `webrtc:` addresses to join for relay. Default `[]`. |
| `block_time_ms` | Optional positive integer (finite); same automatic tick behaviour as `node.preset`. When omitted, no automatic timer runs. |
| Other keys | Same as `node.preset` for the chosen `protocol`. |

## Handle

`state()`, `submit(message)`, and `produce(time, producer)` (transfer only)
match the TCP preset semantics. `defaultBlockTimeMs(protocol, consensus?)` matches
`node.preset` (see that document for the default table). With `block_time_ms`, the handle also exposes
`pauseAutoProduce()`, `resumeAutoProduce()`, `isAutoProducePaused()`,
`blockTimeMs()`, `setBlockTimeMs(ms)`, and `close()` (stops timers). `submit` applies locally and writes one
envelope with `ts` fixed at 0 and type `app.<protocol>` on every attached
link. Invalid messages return false and write nothing.

`attach(addr, link)` follows `BrowserMesh.attach`. `link` exposes `send(text)`
for outbound UTF-8 and queues inbound strings.

`deliver(from_addr, text)` accepts one envelope as canonical JSON text (1 to
65507 UTF-8 bytes). The first time an `id` is seen, the message is applied
when `type` is `app.<protocol>` using the same rules as the TCP mesh
`onApp` path. Every other joined member receives `{id, type, from}` in its
inbox. Duplicate `id` returns true and leaves state unchanged.

`take(addr)` drains that member's inbox and clears it.

`ready(impl)` returns
`{"event":"ready","webrtc":"<local>","protocol":"<protocol>","impl":"<impl>"}`.

## Vectors

`conformance/vectors/browser-preset.json` pins initial state, transfer
`produce`, `submit` and `deliver`, rejections, `peer_socket_url`,
`parse_signal`, and `ready`. `channel-browser.json` keeps its prior
`impl` stamp; new vectors use the current spec release only where this
document says so.

## TypeScript-only

`openPeerSession({ Peer, origin, fetchImpl, token })` waits for the PeerJS
client `open` event and returns `{ id, addr }` with `addr` =
`webrtc:<id>`. `connect(addr)` yields a link with `send(text)` and queued
inbound strings. Binary frames are ignored. This module does not import
`node:net`.