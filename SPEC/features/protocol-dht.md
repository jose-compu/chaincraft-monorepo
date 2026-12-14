# protocol.dht

**Release:** 1.18.0

Pedagogical Kademlia-style routing table and key-value store on the mesh.
One local table per mesh client. Gossip type is `app.dht`. This is not
Mainline DHT, libp2p, or iterative lookup over UDP.

## Limits

| Name | Value |
|---|---|
| `K` | 4 |
| `ID_HEX` | 64 |
| buckets | 256 |
| `MAX_VALUES` | 32 |
| `MAX_VALUE_BYTES` | 256 |

Node ids are 32 bytes (64 lowercase hex digits). Distance is XOR.
The bucket index is `floor(log2(distance))` where bit 0 is the least
significant bit, range `0..=255`. Distance 0 (the local id) is rejected.

With local id all zeros: `…0001` is bucket 0 and `800…0` (bit 255 set) is
bucket 255.

A bucket keeps insertion order. A repeat id stays put. A fifth distinct id
for that bucket is not inserted when `K` ids are already present. There is
no eviction, refresh, or replacement cache.

Closest-node order to a target is XOR distance ascending, truncated to `K`,
excluding self.

## Messages

`app` is `dht`. Extra keys are ignored. `from` is a well-formed id other
than self.

```json
{"app":"dht","from":"<64>","op":"ping","to":"<self>"}
{"app":"dht","from":"<64>","key":"<64>","op":"store","value":"<even lowercase hex>"}
{"app":"dht","from":"<64>","op":"find_node","target":"<64>"}
{"app":"dht","from":"<64>","key":"<64>","op":"find_value"}
```

`ping.to` must equal the table self id. `store.value` decodes to 1..256
bytes. A new key when `MAX_VALUES` entries exist rejects the whole message.
Replacing an existing key does not take a new slot.

`is_valid` has no side effects. On accept: insert `from` when the bucket has
room, apply the op, then set `last`. On reject, state is unchanged.

## Snapshot

```json
{"self":"<64>","buckets":[{"index":0,"ids":["<64>"]}],"values":[{"key":"<64>","value":"<hex>"}],"last":null}
```

Non-empty buckets only, sorted by `index`. `values` sorted by `key`. `last`
is `null` until an accept, then one of:

- `{"op":"ping","from":"<64>"}`
- `{"op":"store","key":"<64>"}`
- `{"op":"find_node","target":"<64>","nodes":["<64>"]}`
- `{"op":"find_value","key":"<64>","value":"<hex>"}` on a hit
- `{"op":"find_value","key":"<64>","nodes":["<64>"]}` on a miss

`conformance/vectors/protocol-dht.json` pins ping routing, bucket caps,
value store, and lookup behaviour.