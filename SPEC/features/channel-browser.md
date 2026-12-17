# channel.browser

**Release:** 1.20.1

Browser mesh over a caller-supplied data-channel sink. A page loads
`@chaincraft/core/browser`, joins `webrtc:` addresses, and exchanges Chaincraft
envelopes as canonical JSON text on an attached string link. The library does
not construct `RTCPeerConnection` and does not call a PeerJS broker.

`channel.peer` remains the id grammar, broker options, and in-memory relay.
`channel.webrtc` remains the in-memory adapter bus. Live ICE stays outside
this feature.

## Addresses

`join(addr)` is true only when `parse_address` succeeds, the scheme is
`webrtc`, and that canonical address is not already a member. Any other
scheme, including `tcp` and `udp`, is refused. A second `join` of the same
canonical address is false.

## Links

`MemoryLink` carries UTF-8 text between two ends. `MemoryLink.pair(a, b)`
connects two links so a `send` on one enqueues text on the other. A page
passes its WebRTC data channel as `MemoryLink.send(text)`.

`attach(addr, link)` is false unless `join` already succeeded for `addr`, no
link is attached yet, and a second `attach` of the same address is false.

## Send

`send(local, type, data)` builds an envelope with `ts` fixed at 0 and writes
`canonical_json` of the full envelope on the link attached to `local`. It
returns the payload id when `local` is a member with a link and `type` and
`data` are valid. It does not deliver to itself. No attachment, an unknown
local address, or an invalid envelope returns nothing and writes nothing.

For the browser hello, `data` is `{v: 1, impl: "<diagnostic>", caps: ["digest-sync", "gossip"]}`.
Caps are sorted by code point. There is no `listen` field and `udp` is not
advertised.

## Deliver

`deliver(from_addr, text)` accepts text of 1 to 65507 UTF-8 bytes that
parses as one envelope. The first copy is queued for every joined member
except the member whose canonical address equals `from_addr`. The same id
again returns true and does not queue. Empty text, oversize text,
non-envelope JSON, and a `from_addr` that fails `parse_address` return false
and leave every inbox unchanged. `CanonicalError` and `ProtocolError` on
this path return false; they do not escape.

Queued items are `{id, type, from}` where `from` is the canonical sender
address.

## Take

`take(addr)` returns that member's inbox in arrival order and clears it. An
address that is not a member returns an empty list.

## Vectors

`conformance/vectors/channel-browser.json` pins join acceptance and
rejection, a paired-link `ctl.hello` handshake, send before attach, duplicate
delivery, and refuse oversize or non-envelope text. The hello `impl` field
stays at `chaincraft-browser/1.19.0` so spec release bumps do not rewrite
envelope ids in this file; `conformance/generate_vectors.py` uses the same
constant.