# channel.reticulum.transport

**Release:** 1.22.0

Signed destination announces, deterministic multi-hop path table, path
request/response discovery, transport relay forwarding, and `LinkMesh` bridge
integration for `channel.reticulum`.

Wire envelope `v` remains 1. `LinkMesh.join` on a `reticulum:` URI and
`HOP_CAP` remain unchanged for backward compatibility with `channel.reticulum`.

## Constants

| Name | Value |
|---|---|
| `ANNOUNCE_DOMAIN` | UTF-8 `channel.reticulum.announce` |
| `MAX_HOPS` | 16 |
| `DEFAULT_ANNOUNCE_TTL` | 3600 |

## Signed Announces

An announce binds a 16-byte destination hash (`destination`, 32 lowercase hex)
to an Ed25519 public key (`sign_pub`, 64 lowercase hex), an X25519 public key
(`box_pub`, 64 lowercase hex), `timestamp`, and `expires_at` (`> timestamp`).

`announce_digest` is:
`SHA-256(ANNOUNCE_DOMAIN || ":" || canonical_bytes({"box_pub", "destination", "expires_at", "sign_pub", "timestamp"}))`.

The Ed25519 `signature` signs `announce_digest`. `segment` (`"auto"` or
`"rnode"`) and `hops` (`0..=MAX_HOPS`) are excluded from the origin signature
so transport relays can increment `hops` and re-announce across segments without
invalidating origin authenticity.

- `create_announce(destination, sign_sec, box_pub, segment, timestamp, ttl=3600)`
  creates an announce with `hops = 0` and `expires_at = timestamp + ttl`.
- `verify_announce(announce, now)` validates fields, checks `0 <= hops <= MAX_HOPS`,
  `timestamp < expires_at`, `now <= expires_at`, and verifies the Ed25519 signature.
- `forward_announce(announce, next_segment, now)` verifies the announce at
  `now`, rejects if `hops + 1 > MAX_HOPS`, and returns a copy with
  `hops + 1` and `segment = next_segment`.

## Multi-Hop Path Table

`PathTable` stores one active route per `destination`:
`{"box_pub", "destination", "expires_at", "hops", "next_hop", "segment", "sign_pub", "timestamp"}`.

- `ingest(announce, via_hop, now)`: verifies `announce` at `now` and requires
  `via_hop` to be 32 lowercase hex (for `hops == 0`, `via_hop` must equal
  `destination`). Replaces an existing route only when:
  1. no entry exists, or the existing entry is expired (`now > existing.expires_at`), or
  2. `new.hops < existing.hops`, or
  3. `new.hops == existing.hops` and `new.timestamp > existing.timestamp`, or
  4. `new.hops == existing.hops`, `new.timestamp == existing.timestamp`, and
     `via_hop < existing.next_hop` (lexicographic tie-break).
- `lookup(destination, now)`: returns the active entry if `now <= expires_at`, else none.
- `prune(now)`: deletes all entries with `now > expires_at` and returns the count removed.
- `entries(now)`: returns all active entries sorted by `destination`.

## Path Discovery

- `path_request(destination, requester, request_id)` builds a canonical request
  object `{"destination", "kind": "path_request", "request_id", "requester"}`.
- `PathTable.path_response(request, now, relay_id, out_segment)` returns a
  canonical `path_response` with `hops = entry.hops + 1` when an active entry
  exists for `destination` and `entry.hops + 1 <= MAX_HOPS`, else none.

## Transport Relay and LinkMesh Bridge

`TransportRelay(relay_id, table)` provides loop-free packet forwarding:

- `forward(packet_id, destination, now)` returns `{"action", "next_hop", "reason", "segment"}`:
  - `action: "drop", reason: "duplicate"` if `packet_id` was already forwarded.
  - `action: "drop", reason: "no_path"` if no active route exists at `now`.
  - `action: "deliver"` when `entry.hops == 0`.
  - `action: "forward"` with `next_hop: entry.next_hop` when `entry.hops > 0`.

`ReticulumMeshBridge(relay)` maps Reticulum destination hashes to `LinkMesh`
member addresses via `register_gateway(destination, mesh_addr)` and routes
Chaincraft gossip envelopes across multi-hop Reticulum topologies using
`route_gossip(mesh, src_mesh_addr, destination, type_name, data, now)`.
