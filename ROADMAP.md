# Chaincraft Roadmap

Chaincraft is an open-source framework for peer-to-peer protocols. The ordinary
object is local: a chat room, publish-subscribe, a BitTorrent swarm, or a
content-addressed store. Consensus, ledgers, and sync are a feature class in
the same library, not the default.

Three implementations — Python, Rust, and TypeScript — are held at **100%
feature parity**. The spec release is **1.22.1** (`SPEC/release.yaml`). The
wire envelope `v` stays **1**. Tagged
[`v1.22.1`](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.22.1).
Published: [PyPI `chaincraft` 1.22.1](https://pypi.org/project/chaincraft/1.22.1/),
[crates.io `chaincraft` 1.22.1](https://crates.io/crates/chaincraft/1.22.1),
[npm `@chaincraft/core` 1.22.1](https://www.npmjs.com/package/@chaincraft/core/v/1.22.1).

Parity is a CI gate, not a promise. This document states the commitment, the
machinery that enforces it, what has already shipped, and what comes next.

---

## 1. The commitment

> Every capability of Chaincraft exists in all three implementations, with
> identical observable behaviour, verified by shared conformance vectors on
> every pull request.

### What parity means

- **Wire parity.** Byte-identical output for the same input. Any node talks to
  any node.
- **Semantic parity.** The same message sequence produces the same state and
  the same digests in all three.
- **Feature parity.** Every protocol, consensus algorithm, ledger model, fee
  policy, mempool behaviour, and storage rule exists in all three.
- **Behavioural parity.** The same inputs produce the same outputs, the same
  rejections, and the same error *classes*.

### What parity does not mean

Parity is of **capability and behaviour**, not of syntax. Forcing one language
to imitate another's idiom produces code that is bad in all three. These differ
freely:

| Free to differ | Example |
|---|---|
| Naming convention | `add_message` / `addMessage` / `add_message` |
| Async model | `asyncio` / `tokio` / promises |
| Error representation | exceptions / `Result<T, E>` / thrown `Error` subclasses |
| Memory and ownership | GC / borrow checker / GC |
| Package layout | modules / crates / ESM entry points |
| Native optimizations | `coincurve` / `secp256k1` crate / WebCrypto |

A user should be able to describe a behaviour in prose and find it in all
three. They should not expect to copy code between them.

The one registry exemption is `wire.framing-udp` for TypeScript: browsers have
no raw UDP socket, and UDP is optional at Level 0. Node.js may grow a datagram
path later; browser builds must not claim the cap.

---

## 2. Why this is tractable

Full parity across languages usually fails because drift is invisible and
porting is manual. Both are now solvable:

1. **The spec is the source of truth, not any implementation.** Features are
   specified in `SPEC/` before they are written. Three implementations target a
   document, not each other.
2. **Conformance vectors make behaviour executable.** Every feature ships
   golden vectors. A divergence is a red test on a pull request, not a bug
   report months later. The tree currently holds conformance cases across 48
   vector files under `conformance/vectors/`.
3. **A machine-readable parity registry.** `SPEC/features.yaml` records every
   feature and its status per language. All 62 features are implemented in
   Python and Rust; TypeScript implements 61, plus the UDP framing exemption.
4. **A CI gate that fails on drift.** `tools/parity_check.py` cross-checks the
   registry against what each implementation reports, and enforces the 14-day
   porting deadline.
5. **`AGENTS.md` is the contributor contract.** Every contributor, human or
   otherwise, reads the same rules.

---

## 3. The three levels

Levels no longer describe *how much* compatibility we want — all three are
mandatory. They describe **how each layer is verified**.

### Level 0 — Wire parity · verified byte-for-byte

**Spec:** `SPEC/wire-v1.md` · **Gate:** golden vectors + live 3×3 mesh matrix

Canonical JSON, payload digest, envelope, framing, control messages, version
negotiation, signatures, and the gossip / link-control split (`wire.paths`).

Envelope `v` stays 1. A change to envelope bytes is a protocol version bump. A
new vector file for a Level 2 feature is not. CI still posts a wire-protocol
notice for any diff under `conformance/vectors/`. The pull request must name
the files and say why.

### Level 1 — Semantic parity · verified by replay

**Spec:** `SPEC/semantics-v1.md` · **Gate:** replay vectors, no networking

Apply pipeline, `receive` for a prototype, `StateMemento` when a consensus
object syncs, merkelized digests, replacement tie-breaking. Each implementation
replays a fixed message sequence and must produce identical state.

### Level 2 — Feature parity · verified by the parity registry

**Spec:** `SPEC/features.yaml` plus per-feature specs · **Gate:**
`tools/parity_check.py`

Non-consensus protocols (publish-subscribe, BitTorrent, storage), consensus
algorithms, ledger models, fee policies, mempool, discovery, CLI. Gossip is
relayed. `link.*` and `ctl.*` stay on the peer that delivered them. Every
feature carries an entry in the registry and a status per language.

---

## 4. The parity machine

### 4.1 Feature registry

`SPEC/features.yaml` is the single record of what exists:

```yaml
- id: consensus.pow
  level: 2
  spec: SPEC/features/consensus-pow.md
  summary: Proof-of-work consensus object
  vectors: conformance/vectors/consensus-pow.json
  status:
    python:     { state: implemented, since: "2026-09-09" }
    rust:       { state: implemented, since: "2026-09-09" }
    typescript: { state: implemented, since: "2026-09-09" }
```

Four states:

| State | Meaning |
|---|---|
| `implemented` | Present, vectors passing |
| `in-progress` | Being ported; `issue` is required |
| `planned` | Accepted, not started |
| `exempt` | Genuinely inapplicable; `reason` is required and reviewed |

`exempt` is narrow. It covers *implementation mechanisms* that cannot cross a
language boundary — a WebCrypto backend has no meaning in Rust. It never covers
a capability a user can observe.

### 4.2 Self-reporting manifests

Each implementation exports the feature IDs it claims:

| Language | Command |
|---|---|
| Python | `python -m chaincraft.features` |
| Rust | `cargo run --bin chaincraft-features` |
| TypeScript | `npm run --silent features` |

`tools/parity_check.py` runs all three and diffs them against the registry. A
registry claiming a feature the implementation does not report is a hard
failure.

### 4.3 The gate

`tools/parity_check.py` fails a pull request when:

1. A registry entry disagrees with an implementation's manifest.
2. A feature is `implemented` somewhere and `planned` elsewhere with no
   tracking issue.
3. A feature has been non-`implemented` in some language for longer than the
   grace period, currently **14 days**.
4. An `exempt` entry has no reason, or the reason is unreviewed.
5. A feature has no vectors and is not Level 2 documentation-only.

A feature may land in one language first. It then has **14 days** to reach the
other two. On merge of a feature that is not yet universal, CI opens a
`parity-gap` issue per missing language. At day 14 the parity gate turns red
on `main` and blocks releases until the gap is closed.

---

## 5. Shipped

The original build-out (wire freeze, three language cores, the parity gate,
live 3×3 interop, Level 1 replay, Level 2 backfill, and a mixed-language
BitTorrent swarm) landed in **1.0.0**. Later minors add features in lockstep.

| Version | What shipped | Issues |
|---|---|---|
| [1.0.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.0.0) | Lockstep packages, wire v1, channel URIs, in-memory adapters (`udp`, `mailto`, `webrtc`, `forum`, `pipe`), NAT traversal, `app.pubsub`, `app.stream` | [#1](https://github.com/jose-compu/chaincraft-monorepo/issues/1), [#38](https://github.com/jose-compu/chaincraft-monorepo/issues/38), [#39](https://github.com/jose-compu/chaincraft-monorepo/issues/39), [#40](https://github.com/jose-compu/chaincraft-monorepo/issues/40) |
| [1.1.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.1.0) | Public unicast IPv4 and DNS `connect`, default listen `0.0.0.0:9735`, live peer cap 256 | [#49](https://github.com/jose-compu/chaincraft-monorepo/issues/49), [#50](https://github.com/jose-compu/chaincraft-monorepo/issues/50), [#51](https://github.com/jose-compu/chaincraft-monorepo/issues/51) |
| [1.2.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.2.0) | PeerJS ids, `fetch_peer_id`, `@chaincraft/core/browser` (no `node:net`) | [#53](https://github.com/jose-compu/chaincraft-monorepo/issues/53), [#54](https://github.com/jose-compu/chaincraft-monorepo/issues/54), [#55](https://github.com/jose-compu/chaincraft-monorepo/issues/55) |
| [1.3.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.3.0) | Hybrid mesh across schemes, localhost UDP listener, `cli.node` channel URIs | [#2](https://github.com/jose-compu/chaincraft-monorepo/issues/2), [#45](https://github.com/jose-compu/chaincraft-monorepo/issues/45) |
| [1.4.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.4.0) | Experimental Avalanche (Slush, Snowflake, Snowball) and last-write-wins CRDT | [#5](https://github.com/jose-compu/chaincraft-monorepo/issues/5), [#11](https://github.com/jose-compu/chaincraft-monorepo/issues/11) |
| [1.5.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.5.0) | Optional validated message-field index (`storage.index`) | [#4](https://github.com/jose-compu/chaincraft-monorepo/issues/4) |
| [1.6.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.6.0) | Proof of Authority | [#8](https://github.com/jose-compu/chaincraft-monorepo/issues/8) |
| [1.7.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.7.0) | Proof of Elapsed Time (closes the rest of #8) | [#8](https://github.com/jose-compu/chaincraft-monorepo/issues/8) |
| [1.8.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.8.0) | Chained VRF randomness beacon | [#14](https://github.com/jose-compu/chaincraft-monorepo/issues/14) |
| [1.9.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.9.0) | Proof of Transfer (PoX) | [#15](https://github.com/jose-compu/chaincraft-monorepo/issues/15) |
| [1.10.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.10.0) | Peer banning and unsolicited-message policy | [#3](https://github.com/jose-compu/chaincraft-monorepo/issues/3) |
| [1.11.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.11.0) | Ouroboros slot-leader PoS | [#19](https://github.com/jose-compu/chaincraft-monorepo/issues/19) |
| [1.12.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.12.0) | Signed account transfers (`chain.transfer`) and `node.preset` | |
| [1.12.1](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.12.1) | Transfer driver fixes across all nine consensus modules | |
| [1.12.2](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.12.2) | `node.preset` consensus config keys, object `state()` on preset handles, expanded preset vectors | |
| [1.13.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.13.0) | Safer `chain.transfer` verification, `protocol.chat`, `protocol.pubsub` | [#95](https://github.com/jose-compu/chaincraft-monorepo/issues/95), [#9](https://github.com/jose-compu/chaincraft-monorepo/issues/9), [#10](https://github.com/jose-compu/chaincraft-monorepo/issues/10) |
| [1.14.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.14.0) | `crypto.box`, opt-in sealed `protocol.chat` and `protocol.pubsub` | [#13](https://github.com/jose-compu/chaincraft-monorepo/issues/13) |
| [1.14.1](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.14.1) | Faster CI: affected tests, opt-in pre-push hook, daily full suite | |
| [1.15.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.15.0) | Tendermint-style BFT and HotStuff (`consensus.tendermint`, `consensus.hotstuff`) | [#6](https://github.com/jose-compu/chaincraft-monorepo/issues/6) |
| [1.16.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.16.0) | Meshtastic LoRa channel and envelope fragments (`channel.meshtastic`) | [#61](https://github.com/jose-compu/chaincraft-monorepo/issues/61), [#62](https://github.com/jose-compu/chaincraft-monorepo/issues/62) |
| [1.17.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.17.0) | Experimental Kademlia-style DHT (`protocol.dht`) | [#12](https://github.com/jose-compu/chaincraft-monorepo/issues/12) |
| [1.18.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.18.0) | Reticulum (RNS) channel adapter (`channel.reticulum`) | [#113](https://github.com/jose-compu/chaincraft-monorepo/issues/113) |
| [1.20.2](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.20.2) | Browser data-channel mesh (`channel.browser`) | [#53](https://github.com/jose-compu/chaincraft-monorepo/issues/53) |
| [1.21.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.21.0) | Block reward schedules (`chain.rewards`) on `chain.transfer` | [#138](https://github.com/jose-compu/chaincraft-monorepo/issues/138) |
| [1.22.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.22.0) | Reticulum suite: LXMF (`protocol.lxmf`), multi-hop transport (`channel.reticulum.transport`), and live KISS/TCP (`channel.reticulum.live`) | [#161](https://github.com/jose-compu/chaincraft-monorepo/issues/161), [#162](https://github.com/jose-compu/chaincraft-monorepo/issues/162), [#163](https://github.com/jose-compu/chaincraft-monorepo/issues/163) |
| [1.22.1](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.22.1) | Sloth VDF delay soundness (`crypto.vdf`) and BFT quorum threshold `floor(2N/3)+1` (`consensus.tendermint`, `consensus.pbft`, `consensus.hotstuff`) | [#170](https://github.com/jose-compu/chaincraft-monorepo/issues/170), [#171](https://github.com/jose-compu/chaincraft-monorepo/issues/171) |
| [1.23.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.23.0) | Reticulum forward-secret links, Channel, Buffer streams (`channel.reticulum.link`) and resumable windowed resource transfers (`channel.reticulum.resource`) | Reticulum Stack Expansions |

Consensus already in the library: PoW, PoS, PBFT, Tendermint, HotStuff, PoA,
PoET, Avalanche (Slush / Snowflake / Snowball), the VRF beacon, PoX, and
Ouroboros. Ledgers are balance and UTXO.

Channel adapters shipped in 1.0.0 are prototypes: mail, WebRTC, and forum are
in-memory buses. A live SMTP/IMAP path, ICE-backed data channels, and a live
forum adapter remain open (see §6). The 1.3.0 UDP listener is localhost; TCP
stays the interop default.

---

## 6. Upcoming

### Next

- **Playground transaction transfer and gossip** (website `docs` branch): Transfer
  control, signed submits, and halving-style rewards in `playground.html` after
  npm publish (see [#138](https://github.com/jose-compu/chaincraft-monorepo/issues/138)).

- [#18](https://github.com/jose-compu/chaincraft-monorepo/issues/18) Ethereum Gasper (Casper FFG + LMD-GHOST)

### Later 1.x

Each item is a lockstep minor: spec, vectors, and all three implementations.

**Consensus backfill** (experimental objects, ticks as messages, no live
timeouts in the object)
- [#7](https://github.com/jose-compu/chaincraft-monorepo/issues/7) —
  DAG, Hashgraph, and gossip-relay engines.
- [#16](https://github.com/jose-compu/chaincraft-monorepo/issues/16) —
  Nano Open Representative Voting (block-lattice).
- [#17](https://github.com/jose-compu/chaincraft-monorepo/issues/17) —
  Avalanche Snowman and Avalanche DAG (beyond the 1.4.0 family).
- [#18](https://github.com/jose-compu/chaincraft-monorepo/issues/18) —
  Ethereum Gasper (Casper FFG + LMD-GHOST).
- [#20](https://github.com/jose-compu/chaincraft-monorepo/issues/20) —
  Algorand BA*.
- [#21](https://github.com/jose-compu/chaincraft-monorepo/issues/21) /
  [#28](https://github.com/jose-compu/chaincraft-monorepo/issues/28) —
  Solana Proof of History and Tower, including a simplified cluster.
- [#22](https://github.com/jose-compu/chaincraft-monorepo/issues/22) —
  Stellar SCP (Federated Byzantine Agreement). See
  [Stellar SCP and Federated Byzantine Agreement](#stellar-scp) below; initial
  spec work is in [PR #69](https://github.com/jose-compu/chaincraft-monorepo/pull/69).
- [#23](https://github.com/jose-compu/chaincraft-monorepo/issues/23) —
  Chia Proof of Space and Time.
- [#24](https://github.com/jose-compu/chaincraft-monorepo/issues/24) —
  Narwhal mempool + Bullshark / Mysticeti DAG-BFT.
- [#25](https://github.com/jose-compu/chaincraft-monorepo/issues/25) —
  Polkadot BABE + GRANDPA.
- [#26](https://github.com/jose-compu/chaincraft-monorepo/issues/26) —
  IOTA Tangle (approval-weighted DAG).
- [#27](https://github.com/jose-compu/chaincraft-monorepo/issues/27) —
  Simplified Ethereum 2.0 Beacon Chain.

**Live channels and radio**

These extend adapters that already exist as in-memory or localhost buses.

- [#30](https://github.com/jose-compu/chaincraft-monorepo/issues/30) —
  Email (SMTP/IMAP store-and-forward).
- [#31](https://github.com/jose-compu/chaincraft-monorepo/issues/31) —
  Live WebRTC data channels (ICE), beyond the in-memory bus.
- [#32](https://github.com/jose-compu/chaincraft-monorepo/issues/32) —
  Live web-forum / append-only thread adapter.
- [#63](https://github.com/jose-compu/chaincraft-monorepo/issues/63),
  [#65](https://github.com/jose-compu/chaincraft-monorepo/issues/65),
  [#66](https://github.com/jose-compu/chaincraft-monorepo/issues/66) —
  Meshtastic hybrid hop, host companion, and firmware extra.
- Bitchat-style Bluetooth LE mesh (~7 hops, offline-first) with Nostr relay
  fallback when the internet is available.
- Briar-style privacy-focused local + Tor transport channel.

**Yggdrasil-style routing**

Yggdrasil is brought in the way Reticulum and Meshtastic were: an experimental
feature specified in `SPEC/`, pinned by conformance vectors, and shipped in
lockstep across Python, Rust, and TypeScript. Envelope `v` stays 1.

- **Native routing strategy.** Each node is a router. Routing is mostly
  shortest-path greedy routing over a spanning tree, and peers exchange bloom
  filters that summarize what is reachable through each link (keys, peers, or
  topics). Lookups and messages follow the tree links whose filters match,
  instead of a Kademlia-style DHT (`protocol.dht`). Nodes stay reachable in a
  sparse network, and behind NAT once a peering exists, and the tree re-forms
  when a link fails. This is an opt-in dissemination strategy for larger
  meshes, chosen per node or through a `node.preset` option, next to the
  `flood` and `scoped` relay modes of `protocol.pubsub`. Flooding or gossip
  stays the default for small networks, where it is simpler and good enough.
  A working name is `protocol.yggdrasil`, carried as gossip like `app.dht`.
- **Identity and addressing.** Each node has a location-independent
  cryptographic identity. Yggdrasil derives a stable IPv6 address in
  `200::/7` from the public key, and the address stays with the node when it
  moves. In Chaincraft the identity would be an existing node key (Ed25519 or
  the X25519 key of `crypto.box`). A `yggdrasil:<ipv6>` form would join the
  address schemes of `wire.channel`, next to `reticulum:` and `meshtastic:`.
- **Peering and discovery.** Peerings run over any IP link (TCP or TLS in
  Yggdrasil today). Nearby nodes on the same LAN find each other by
  multicast. This maps onto the channel adapters and local discovery, with
  `ctl.hello.listen` still one `host:port`.
- **Interop over an existing overlay.** Separate from the native strategy, a
  node could carry Chaincraft envelopes over a running Yggdrasil network,
  either by using a local Yggdrasil daemon's IPv6 addresses as a plain
  transport or by joining a public peer. This is a channel adapter in the
  sense of `channel.meshtastic`, where the other network already routes.
  Yggdrasil is an alpha research project and its wire format may change, so
  interop is experimental and gated on a supported version.
- **Non-goals.** No anonymity guarantee, unlike Tor or I2P. No exit nodes,
  and not a VPN product. Joining a public peer bridges the local network with
  that peer's network.
- **Open questions.** Bloom filter size and false-positive rate; rebuilding
  the spanning tree under churn; how tree routing interacts with digest
  deduplication and shared objects; how tree and filter announcements are
  authenticated and bound to the node identity; which key an address is
  derived from; and which Yggdrasil wire version an interop adapter accepts.

**Node live console and RPC inspection**

A lockstep minor adds an attachable operator surface for a **running** mesh
node, complementary to the stdin JSON-lines protocol of `cli.node` (interop
runner and `connect` / `send` / `ids` / `quit`). Mesh gossip and envelope
`v` stay **1**; inspection uses a separate JSON-RPC 2.0 control plane that
does not alter wire framing. Working feature id: `cli.console`.

- **CLI entry (`chaincraft console`, alias `attach`).** Interactive REPL and
  one-shot query mode (`--exec` / `-c`) targeting a node RPC endpoint.
  Python: `python3 -m chaincraft.console`; Rust: `chaincraft-console`; TypeScript:
  `chaincraft-ts-console` (Node.js; not bundled in `@chaincraft/core/browser`).
- **Transports.** Local HTTP POST for request/response; WebSocket (and optional
  Server-Sent Events) for `subscribe` notifications; optional Unix domain
  socket / named pipe on platforms that support it. Default bind:
  `127.0.0.1` with an ephemeral or configurable port, or a filesystem socket
  path. Remote bind requires explicit `--rpc-addr` (or equivalent) and is
  discouraged in presets.
- **Inspection methods (read-only default).**
  - **Node identity:** `node_info` (implementation string, spec release,
    peer id / listen address, uptime, active `node.preset` / protocol and
    consensus labels, wire envelope `v` = 1).
  - **Peers and transport:** `peers` (addresses, connection state, RTT where
    available), gossip relay counters, message drop and rejection tallies.
  - **Consensus and chain:** `consensus_state` (height, round, slot, view as
    applicable), configured `block_time_ms`, auto-produce paused flag, latest
    `StateMemento` / Merkle digest, recent blocks or envelopes via
    `get_block` / `get_envelope`.
  - **Ledger and mempool:** `state` (balance, UTXO, or CRDT KV snapshot per
    active preset), `mempool` (pending queue summary).
- **Live events.** `subscribe` over WebSocket or SSE streams new blocks,
  consensus round transitions, peer join/leave, and rejected envelopes (with
  rejection class, not stack traces).
- **Optional write/admin controls (opt-in).** Disabled unless the node starts
  with `--rpc-admin` (name illustrative). When enabled, methods may include:
  `pause_auto_produce` / `resume_auto_produce`, `set_block_time_ms`,
  `submit` (signed transfer or protocol message), `connect` / `drop_peer`.
  Bearer token auth via `--rpc-token` or environment variable when any write
  method is enabled.
- **Security defaults.** Read-only inspection on loopback only; no anonymous
  write surface. Admin and token flags are documented as local-operator
  features, not safe on `0.0.0.0`.
- **Parity and conformance.** One normative method catalogue and JSON-RPC
  error code table in `SPEC/features/cli-console.md`; registry entry
  `cli.console` in `SPEC/features.yaml`; golden request/response and
  subscription fixtures under `conformance/vectors/cli-console.json`
  (generated with the first implementation). Python, Rust, and TypeScript
  MUST return byte-identical JSON for vector cases. Browser mesh clients keep
  using Playground and `browser.preset`; they do not expose this RPC server.

**Standalone web explorer**

Ships in the same lockstep minor family as `cli.console`, as a separate binary
so core node installs stay lean. The explorer is a thin HTTP server plus a
static UI bundle; it talks to any Chaincraft node over the shared JSON-RPC 2.0
and WebSocket API (`cli.console` on the node). One build works against Python,
Rust, and TypeScript nodes without reimplementation. Working feature id:
`cli.explorer`.

- **Executable and entry points.** Standalone `chaincraft-explorer` (or
  `chaincraft explorer --rpc <url>`) binding loopback by default. Flags pass
  through RPC base URL, optional bearer token, and listen address for the UI
  server. Python, Rust, and TypeScript each publish their own explorer binary;
  behaviour and RPC usage are identical across implementations.
- **Network and peers (live).** Peer list or simple graph, per-peer connection
  state, gossip throughput, drop and rejection counters, and `node_info`
  (implementation version, wire envelope `v` = 1, active preset).
- **Protocol and consensus (live).** Surfaces the active engine (`pow`, `poa`,
  `pos`, `pbft`, `poet`, `avalanche`, `beacon`, `pox`, `ouroboros`,
  `tendermint`, `hotstuff`, and future presets), current height / round / slot /
  view, configured `block_time_ms`, auto-produce status, quorum or finality
  progress where the preset exposes it. WebSocket subscriptions mirror
  `cli.console` `subscribe` for round and block updates.
- **Blockchain and historical data.** Paginated block list and detail,
  envelope and transaction feed, mempool / pending queue, state browser
  (accounts and balances, UTXO sets, CRDT keys, pubsub topics, Merkle and
  memento digests). Search by block height, envelope or transaction hash,
  peer id, or address. Historical pages use RPC `get_block`, `get_envelope`,
  and `state`; optional local index or SQLite cache (opt-in) accelerates
  repeated scans without changing node wire behaviour.
- **Security and deployment.** Read-only UI by default; no admin actions in the
  explorer process. Optional `Authorization: Bearer` header when the target
  node requires a token. Static assets are prebuilt (no heavyweight SPA
  runtime shipped with the binary); suitable for air-gapped or CI artifact
  download. Spec: `SPEC/features/cli-explorer.md`; vectors:
  `conformance/vectors/cli-explorer.json` for RPC proxy behaviour and fixed
  UI fixture snapshots where testable without a browser driver.

**Seamless coordinated node and protocol upgrades (height/time-activated hard forks)**

A lockstep minor adds an operator-controlled path to schedule and activate a
node binary or P2P protocol ruleset change at a future **block height** or
**UTC timestamp**, in the style of a coordinated hard fork without silent
forced updates. Mesh gossip and envelope `v` stay **1** until a future envelope
bump explicitly ships in 2.0; rule changes within `v` = 1 are expressed as
preset or feature-flag activations pinned by height or time. Working feature
id: `node.coordinated_upgrade`.

- **Activation trigger.** Each published upgrade plan names exactly one
  activation point: either `activate_at_height` (consensus chain height on the
  active blockchain preset) or `activate_at_utc` (wall-clock instant in UTC).
  Before the point, the node runs the **current** ruleset and advertises
  **current** capability bits in `ctl.hello` and console `node_info`. At and
  after the point, an opted-in node switches atomically to the **staged**
  ruleset (consensus validation, transaction acceptance, optional wire handler
  extensions registered in spec). Vectors pin boundary behaviour at height
  *H − 1*, *H*, and *H + 1* (or the timestamp equivalents).

- **Signed upgrade manifests.** Community upgrades ship as canonical, signed
  manifest documents (plan id = digest of canonical bytes). Each manifest
  declares `fork_type` (`patch`, `soft_fork`, or `hard_fork`), the target
  source (`git_branch`, `git_tag`, or `git_commit`) and/or release
  `artifact_hash`, spec release, staged ruleset feature set, and exactly one
  activation point (`activate_at_height` or `activate_at_utc`). Optional
  **M-of-N maintainer signatures** on the manifest digest let a node accept
  only plans that meet a configured threshold from a pinned maintainer key
  set. Nodes reject manifests with unknown fork types, bad signatures, or
  activation points already passed.

- **Per-node upgrade acceptance policy.** Config key (e.g. `upgrade_policy`)
  selects how manifests interact with admin consent; default is `manual`.
  - `manual`: explicit admin approval for every upgrade (patch, soft fork, or hard fork).
  - `auto-patches`: auto-accept `fork_type: patch` only (non-consensus bug and security fixes); soft and hard forks still need approval.
  - `auto-soft-forks`: auto-accept backward-compatible `soft_fork` manifests from a configured trusted branch, tag, or maintainer quorum; `hard_fork` requires explicit approval.
  - `auto-all`: auto-accept soft and hard forks from a configured upstream branch, tag, or signed release channel when manifest signatures satisfy policy.
  - `veto-window`: pre-stage signed upgrades and activate at the scheduled height or UTC unless the admin vetoes or pins the old ruleset before activation.
  Trusted sources, quorum keys, and release channels are local config. No
  policy silently overwrites a running binary without a verified manifest and
  successful staging. Nodes that decline or veto stay on the prior ruleset;
  interop with adopters is defined in spec.

- **Delivery and staging ahead of activation.** From an accepted manifest, the
  node fetch or build path resolves the artefact (git checkout, signed release
  bundle: Python wheel, crate, npm package, `chaincraft-node` binary). It
  verifies checksums against `artifact_hash`, optional code-signatures, and
  preset compatibility, then **pre-stages** the new binary or protocol handler
  without switching live behaviour until activation.

- **Peer readiness and version signaling.** From acceptance through
  activation, each node advertises upgrade state in `ctl.hello` (or successor)
  and `cli.console` / `cli.explorer`: manifest plan id, `fork_type`, spec
  release, activation height or UTC, staged **ready** flag, active ruleset
  version, and intended fork choice. Operators can poll peers and aggregate
  adoption before the trigger. Gossip may relay compact readiness summaries
  for dashboards without altering envelope `v`.

- **Clean activation and rollback safety.** At the trigger, the node applies
  the staged ruleset in one deterministic step (no half-old/half-new block
  validation). If staging failed or the artefact is missing at activation, the
  node refuses to adopt new rules and logs a hard error; it does not fall back
  silently to a different ruleset than configured. **Rollback:** before
  activation, the operator may revoke approval and delete staged artefacts to
  remain on the current ruleset; after activation, rollback to pre-fork rules
  requires an explicit down-grade plan (out of scope for automatic revert) and
  is documented as operator responsibility. Optional pre-activation dry-run
  mode replays recent blocks against the staged handler on a read-only path.

- **Parity and conformance.** Normative plan schema and state machine in
  `SPEC/features/node-coordinated-upgrade.md`; registry entry
  `node.coordinated_upgrade` in `SPEC/features.yaml`; golden vectors under
  `conformance/vectors/node-coordinated-upgrade.json` (manifest verification,
  each `upgrade_policy` mode, staging, boundary activation, veto-window,
  declined-peer behaviour). Python, Rust, and TypeScript
  MUST match observable transitions; browser mesh clients document that
  coordinated binary upgrades apply to Node-hosted nodes, not in-tab WASM
  runtimes.

**Stellar SCP and Federated Byzantine Agreement**

<a id="stellar-scp"></a>

A future lockstep minor adds `consensus.scp` for
[#22](https://github.com/jose-compu/chaincraft-monorepo/issues/22). Each node
chooses the peers it trusts, and agreement depends on those per-node quorum
slices rather than the global replica list used by `consensus.pbft`. This track
expands the draft in [PR #69](https://github.com/jose-compu/chaincraft-monorepo/pull/69),
whose Python object trusts a quorum list supplied by the sender and checks only
a majority overlap with one local slice. The new design follows the federated
voting rules of the Stellar Consensus Protocol and derives every quorum from
verified statements. It remains a deterministic, tick-driven object; Stellar
Core compatibility, XDR encoding, rippled UNLs, and a separate overlay are out
of scope.

**Quorum slices and verification**

- **Nested threshold sets.** Each node owns a quorum set
  `{"threshold": k, "validators": [...], "inner_sets": [...]}`. The owner is
  implicit in every one of its slices. With `m = len(validators) + len(inner_sets)`,
  a set `S` satisfies the quorum set when at least `k` of its members are
  satisfied: a validator is satisfied if it is in `S`, and an inner set is
  satisfied recursively. Require `1 <= k <= m`; only the root of an explicitly
  single-node configuration may be empty with `k = 0`. Reject unknown ids,
  boolean or non-integer thresholds, duplicate validators within one node's
  tree, duplicate inner sets, and unknown fields. Limits: 64 nodes, 3 nesting
  levels, and 64 members per level. Canonical form sorts `validators` by code
  point and `inner_sets` by their canonical JSON bytes.
- **Quorum check.** `is_quorum(U)` is true for a non-empty `U` when every
  member of `U` is satisfied by `U`. `find_quorum(v, S)` starts from the nodes
  in `S` that support a statement, removes in sorted order every node whose
  quorum set is not satisfied, and repeats until nothing changes. It returns the
  remaining maximal quorum if it contains `v`, otherwise none. A list of node
  ids supplied in a message is never evidence of a quorum.
- **Blocking check.** A set `B` is **v-blocking** when it intersects every
  quorum slice of `v`. `is_blocking(v, B)` ignores `v` itself and counts the
  direct validators in `B` plus the inner sets that are recursively blocking.
  It returns true when that count is greater than `m - k`. An empty root is
  never blocked by peers. The same recursion yields a deterministic minimal
  blocking witness by removing nodes in reverse code point order while the set
  remains blocking.
- **Safety verification.** `verify_quorum_intersection(config, max_faults)`
  enumerates subsets in order of size and then sorted node ids, finds all
  minimal quorums, and checks every pair for an intersection. For each set of up
  to `max_faults` faulty nodes, it repeats the check after deleting those nodes
  (a slice containing a deleted node is unavailable) and reports remaining
  nodes that can no longer form a quorum. Results are `safe`, `unsafe`, or
  `unknown`, with the first counterexample pair and fault set in canonical
  order. Exhaustive verification is limited to 12 nodes and `max_faults <= 2`;
  larger inputs return `unknown`, never `safe`.
- **Configuration pinning.** The object takes the local `node`, `network_id`,
  `slot`, and a map of every node's quorum set and public key. The digest of
  this canonical configuration is carried in every message. By default a node
  refuses to start when verification is `unsafe` or `unknown`. An explicit
  `allow_unsafe_simulation` option permits diagnostic runs, emits a
  `non_intersecting_quorums` or `quorum_check_inconclusive` warning, and marks
  any result as unverified. Quorum sets are frozen for the slot; changes apply
  only at a later slot boundary.

**Federated voting and state machine**

A node votes for a statement only if it has neither voted for nor accepted a
contradictory statement. It **accepts** a statement when a quorum containing it
has voted for or accepted that statement, or when a v-blocking set has accepted
it. It **confirms** the statement when a quorum containing it has accepted it.
A blocking set of votes alone does not cause acceptance. Accepting through a
blocking set may override the node's own earlier contradictory vote, but an
honest node never accepts two contradictory statements. Each input is processed
to a fixed point in a fixed order: verify and store, update nomination, update
preparation and aborts, update commits, then check externalization.

The observable phases are `NOMINATE` -> `PREPARE` -> `CONFIRM` ->
`EXTERNALIZE`. `CONFIRM` corresponds to the COMMIT phase in the SCP paper.

- **Ballots.** A ballot is `(n, x)`, where `n` is an unsigned 32-bit counter
  (active ballots start at 1) and `x` is a UTF-8 string. Order is lexicographic:
  `(n1, x1) < (n2, x2)` when `n1 < n2`, or when `n1 == n2` and the unsigned
  UTF-8 bytes of `x1` precede those of `x2`. `null` sorts before every ballot.
  Two ballots are compatible when their values are equal. `commit(b)` and
  `abort(b)` contradict each other. `prepare(b)` means `abort(b')` for every
  `b' < b` whose value differs from `x`.
- **NOMINATE.** Keep disjoint sets `X` (voted nominations) and `Y` (accepted
  nominations); a value in both is stored only in `Y`. Nomination values are
  compatible with each other. In round `r`, starting at 1, compute
  `SHA-256(canonical_json(["chaincraft.scp.leader", network_id, slot, r, id]))`
  for the local node and every node referenced by its quorum set. The leader is
  the highest digest, with ties going to the lowest node id by code point. If
  the local node leads, it votes for its local value; otherwise it echoes valid
  nominations from that leader. Leaders from earlier rounds remain eligible to
  be echoed when their messages arrive late, processed by descending round and
  then descending priority. A nomination timeout advances the round. Once any
  nomination is confirmed, the node adds no new values to `X` but continues to
  accept and confirm nominations. The candidate set `Z` contains all confirmed
  nominations. The composite value is the member of `Z` with the highest
  `SHA-256(canonical_json(["chaincraft.scp.composite", network_id, slot, value]))`,
  breaking ties by the smallest UTF-8 byte sequence. Nomination ends when some
  ballot is confirmed prepared.
- **PREPARE.** The first confirmed candidate starts ballot `(1, composite)`.
  A node still in `NOMINATE` also listens for ballot messages and may enter
  `PREPARE` if a v-blocking set has accepted a prepared ballot. The node keeps:
  - `b`: the current ballot, whose counter never decreases. Its value changes
    only when its counter changes.
  - `prepared`: the highest accepted prepared ballot.
  - `prepared_prime`: the previous `prepared` ballot saved when `prepared`
    changes to a different value. When both exist, they have different values
    and `prepared_prime < prepared`; every ballot below the lower of the two is
    aborted regardless of value.
  - `h`: the highest confirmed prepared ballot.
  - `c`: the ballot for which the node voted to commit, initially `null`.

  On a timeout, or when a v-blocking set reports higher counters, the node
  advances to a higher counter and chooses its value in this order: `h.value`;
  otherwise the composite of `Z`; otherwise `prepared.value`. A timeout
  increments the counter by one. A blocking set advances it to the smallest
  counter at which that blocking condition no longer holds. One peer's higher
  ballot does not abort anything. If `prepared > b` within the same counter
  because of value ordering, the transmitted prepared ballot is lowered to
  `(b.n - 1, prepared.value)`, which preserves the abort statements needed;
  counter 0 is allowed only for this transmitted field and can never commit.
- **Commit vote.** The node sets `c = b` only after confirming `prepare(b)`,
  with `h == b`. If a later accepted `prepared` has a different value and is
  greater than `c`, or the accepted aborts cover `c`, the node clears `c`.
  Invariants: a node never votes both to commit and to abort the same ballot;
  it votes to commit only a confirmed prepared ballot. Whenever a transition
  ends with `c` set, `1 <= c.n <= b.n`, `c.n <= h.n`, and `c.value == h.value`.
  The node advertises a commit vote only when `b.value == c.value`.
- **CONFIRM.** Enter when the node has confirmed `prepare(b)` for some ballot
  and accepted `commit(b)`. The value is now fixed for this node. It broadcasts
  the accepted commit range and ignores any attempt to change the value.
- **EXTERNALIZE.** Enter when a quorum confirms `commit(b)`. Emit the decided
  value exactly once and retain the externalization message so lagging nodes can
  catch up. A single peer's `EXTERNALIZE` message is treated as evidence of
  accepted commits, not as a decision by itself. The phase is terminal for the
  slot.
- **Ticks and limits.** Time advances only through local `tick` messages.
  Nomination round `r` lasts `r + 1` ticks. The ballot timer starts when a
  quorum is at or above the current counter and lasts `b.n + 1` ticks. Limit
  ballot counters to `1000 + local ticks` for the slot, and stop safely with an
  error before counter overflow. Persist the complete state before releasing
  outgoing messages, and restore it after restart so a node cannot sign a
  contradictory vote.

**Wire format and architecture**

- **Envelope.** Keep the wire envelope `v = 1` unchanged. Send SCP payloads as
  additive `app.scp` gossip messages. Each payload contains `consensus: "scp"`,
  `network_id`, `slot`, `config_digest`, `node`, a per-sender `seq`, `phase`,
  the phase-specific fields, and an origin signature over a domain-separated
  digest of the remaining payload. The inner signature uses the existing
  Schnorr or Ed25519 schemes and is verified against the configured public key,
  so relayed messages retain their author. Reject unknown fields, invalid
  signatures, mismatched networks or configurations, and payloads over 64 KiB.
  Limit values to 1024 UTF-8 bytes and nomination sets to 32 values.
- **Shared object.** Implement `SCP` as a `SharedObject` in Python
  (`python/chaincraft/consensus_scp.py`), an `ApplicationObject` in Rust
  (`rust/src/consensus_scp.rs`), and the corresponding shared object in
  TypeScript (`typescript/src/consensusScp.ts`). `is_valid` stays pure and
  checks structure and authenticity; `add_message` applies the transition
  atomically. The object queues outgoing messages, and the `ChaincraftNode`
  integration (through the existing node and preset adapters and
  `ObjectRegistry`) drains that queue to `LinkMesh`. Ticks and local proposals
  are accepted only from the local application, never from the mesh.
- **Byzantine handling.** Record signed evidence when one sender signs two
  different payloads for the same slot and `seq`, changes its quorum
  configuration, regresses its phase or ballot counter, removes previously
  nominated values, or asserts contradictory commits or aborts. Compare successive statements
  in increasing `seq` order; ignore delayed messages with a lower `seq` rather
  than treating reordering as equivocation. Different nomination values alone
  are valid. Quarantine the equivocating sender for that
  slot: stop counting its statements, reject its later messages, and do not
  relay them. Do not lower thresholds or rewrite quorum sets after quarantine.
  If conflicting evidence makes the outcome ambiguous, emit a warning and halt
  further decisions unless the slot is already externalized; an externalized
  value is never replaced. Quarantine state and evidence are included in the
  snapshot.
- **Snapshots and bounds.** The canonical snapshot includes the configuration
  digest, slot, phase, nomination sets and rounds, `b`, `prepared`,
  `prepared_prime`, `h`, `c`, retained signed peer statements, evidence,
  timers, and the externalized result. Keep the latest cumulative statement per
  sender and phase, plus bounded evidence. Buffer a bounded number of messages
  for the next slot only, and discard messages for older slots.
- **Browser safety.** Export the TypeScript object from both the main entry and
  `typescript/src/browser.ts`. Use only browser-safe canonical JSON, hashing,
  and signature code, with no `node:*` imports, filesystem, sockets, or
  implicit timers. Browser clients send through `BrowserMesh`.

**Golden conformance vectors**

`conformance/vectors/consensus-scp.json` records the full configuration, an
ordered sequence of proposals, signed messages, and ticks, and the expected
disposition, phase, ballot fields, warnings, outgoing messages, and snapshot
digest after each step. All three languages replay the same file.

| Case | Required outcome |
|---|---|
| Normal agreement | Nested quorum sets across several nodes reach `NOMINATE`, `PREPARE`, `CONFIRM`, and `EXTERNALIZE`; every node externalizes the same value once. |
| Ballot bump and timeout recovery | A leader stalls; ticks raise the ballot counter, a blocking set of higher ballots pulls a lagging node forward, and the previously prepared value is preserved. |
| Split-vote and baffle resolution | Nodes nominate different values and split their votes; later nomination rounds and the composite rule produce one agreed value, including an exact hash-priority tie. |
| v-blocking neutrality and abort | A non-blocking minority leaves the node unchanged; a blocking set of votes alone does not force acceptance; a blocking set of accepted statements causes acceptance or abort without violating commit safety. |
| Non-intersecting quorum safety warning | Two disjoint groups produce a deterministic counterexample; strict mode refuses to start, simulation mode warns, and an oversized graph returns `unknown`. |
| Byzantine equivocation | A node signs contradictory commits; receivers store both signed messages as evidence, quarantine the sender, and honest nodes still agree or halt safely without externalizing conflicting values. |

Additional cases cover invalid quorum sets, forged signatures, duplicate and
reordered delivery, stale and future slots, restart from a snapshot, and ballot
ordering across counters and non-ASCII values.

**Phased acceptance criteria**

- **Phase A: Specification.** Write `SPEC/features/consensus-scp.md` with the
  complete transition rules, error classes, and canonical encodings, resolving
  every detail needed to implement from the document alone.
- **Phase B: Lockstep implementation.** One implementation pull request replaces
  the Python-only draft in PR #69 with Python, Rust, and TypeScript together.
  It registers `consensus.scp` as implemented in all three languages in
  `SPEC/features.yaml` and the three feature manifests, and adds the golden
  vectors. No language ships with a grace period.
- **Phase C: Release gate.** All vectors pass unchanged in all three languages;
  `python3 tools/parity_check.py` passes; a mixed-language `LinkMesh` test
  reaches the same externalized value; the TypeScript browser build contains no
  Node-only dependency; and existing `v = 1` wire vectors remain unchanged.

**Reticulum Stack Expansions**

<a id="reticulum-stack-expansions"></a>

Future lockstep minors add an experimental protocol research track for testing
new mesh, delay-tolerant, and cryptographic protocol ideas in practice. It
builds on `channel.reticulum` (v1.18.0) and on `protocol.lxmf`,
`channel.reticulum.transport`, and `channel.reticulum.live` (v1.22.0). The
prototypes follow the design of Reticulum (RNS), LXMF, and NomadNet, and measure
delivery, airtime, latency, and recovery under loss, low MTUs, and long
partitions. Each feature is deterministic and tick-driven: the caller supplies
time, randomness, and incoming bytes, and the object returns outgoing bytes and
events.

- **Native profile.** The default Chaincraft profile uses compact binary
  frames with a one-byte frame kind, big-endian integer fields, and
  domain-separated keys and signatures. It fits the 512-byte
  `channel.reticulum` datagram and the 500-byte `RNODE_LORA_MTU`, including
  all headers and authentication tags. The existing canonical JSON formats stay
  unchanged.
- **Stock profile.** An opt-in compatibility profile encodes the reference RNS
  packet and cryptographic formats. The two profiles are selected explicitly
  per interface and never inferred by trying one decoder after another. Stock
  RNS uses AES-CBC with HMAC-SHA256 tokens, whereas Chaincraft uses
  ChaCha20-Poly1305, so sharing a TCP connection alone does not make the two
  profiles interchangeable.

**Forward-Secret Links, Channels, and Buffers (`channel.reticulum.link`)** *(Shipped in v1.23.0)*

- **Three-packet handshake.** The initiator finds the destination through
  `PathTable` and uses the Ed25519 key from its verified signed announce.
  1. **Link request.** The initiator sends a fresh 32-byte ephemeral X25519
     public key, a 16-byte random nonce, the requested MTU, and the offered
     cipher suites. The 16-byte `link_id` is the first 16 bytes of
     `SHA-256("channel.reticulum.link.id" || ":" || destination || request)`.
     Transport relays record the reverse path for `link_id` so the proof
     returns through the same hops.
  2. **Link proof.** The responder sends its own fresh ephemeral X25519 public
     key and selected suite, with an Ed25519 signature over the domain,
     destination, `link_id`, and the hash of both handshake messages. The
     initiator verifies it against the announced identity.
  3. **RTT measurement.** The initiator sends an encrypted and authenticated
     RTT value in integer milliseconds. The responder verifies it, records the
     larger of its own measurement and the reported value, and activates the
     link. Neither side sends application data before activation.
- **Session keys.** Both sides compute X25519 and reject an all-zero shared
  secret. HKDF-SHA256 (RFC 5869), with the transcript hash as salt and separate
  info strings, derives one ChaCha20-Poly1305 key per direction. Nonces are a
  4-byte direction prefix followed by a 64-bit counter. AAD binds `link_id`,
  frame kind, and counter. A 64-packet sliding replay window rejects duplicates
  and packets older than the window, and advances only after successful
  authentication. Ephemeral secrets are erased after key derivation; session
  keys are erased on close, so later compromise of a long-term identity key does
  not decrypt recorded sessions. Before a counter wraps or a configured packet
  or time limit is reached, the endpoints open a new link.
- **Optional initiator identification.** The initiator is anonymous by default.
  It may send an encrypted `LINKIDENTIFY` message containing its Ed25519 public
  key and a signature over `link_id` and the transcript hash. Restricted
  request handlers can require this identification.
- **Keepalive and teardown.** The keepalive interval adapts to RTT between 5
  and 360 seconds. After twice that interval without authenticated traffic the
  link is stale; an unanswered probe closes it. An authenticated teardown
  closes both directions and fails pending streams. `CLOSED` is terminal, and
  a reconnect always uses fresh ephemeral keys. Limit pending handshakes per
  interface and expire them after a per-hop timeout.
- **Reliable ordered `Channel`.** Each direction carries typed messages with
  a 16-bit message type and a monotonically increasing sequence number.
  Retransmit unacknowledged messages with exponential backoff derived from RTT,
  buffer out-of-order messages within a bounded window, deliver each message
  once and in order, and close the link when the retry limit is exhausted.
  Identical duplicates are reacknowledged; a different message for an already
  received sequence closes the link as a protocol violation.
- **`Buffer` streams.** Multiplex up to 16 active byte streams over one
  `Channel`, using stream ids in `0..=16383`. Each stream preserves byte
  order, supports partial reads and writes, and signals end of stream with an
  EOF flag. Credit-based flow control applies backpressure per stream and
  across the link; exceeding a credit or buffer limit is rejected without
  changing state.

**Windowed Resource Transfers (`channel.reticulum.resource`)** *(Shipped in v1.23.0)*

- **Advertisement.** Chain snapshots, state sync, and blobs travel over an
  active `channel.reticulum.link`. The advertisement header carries the
  resource id, kind, original and transferred lengths, part size, part count,
  compression mode, segment index and segment count, SHA-256 of the original
  bytes, SHA-256 of the transferred bytes, and expiry. The receiver accepts or
  rejects before allocating storage. Defaults: 16 MiB per resource, 1 MiB
  segments, and 4 concurrent incoming resources per link. Reject inconsistent
  counts, oversized resources, and unknown compression modes.
- **Compression.** Use raw DEFLATE (RFC 1951) for the native profile, with a
  stored mode when compression does not reduce size. The stock profile uses
  RNS bzip2. Decompression stops at the advertised original length and rejects
  truncated streams, trailing data, and expansion beyond that length. Golden
  vectors fix the compressed bytes sent by the sender; receivers must also
  accept other valid compressed encodings of the same content.
- **Parts and selective acknowledgements.** Split each segment into parts that
  fit the negotiated link MTU. Each part carries the resource id and part
  index. The receiver returns a bitmap whose bit `i` of byte `i // 8`
  (least significant bit first) marks part `base + i` as received, together
  with the cumulative contiguous count. Unused padding bits must be zero.
  Identical duplicate parts are ignored; conflicting duplicates abort the
  transfer.
- **Adaptive window.** Start with 2 parts in flight. Grow by one after a window
  completes without loss and halve, to a minimum of 2, after loss or timeout.
  Cap the window at 4 on very slow radio, 10 on slow links, and 64 on fast
  links. Retransmit only missing parts, and fail after a bounded retry count.
- **Resume.** Persist a checkpoint containing the advertisement, received
  parts, and bitmap. After a disconnect, the sender reopens a link to the same
  authenticated identity and offers the same resource id and digests; the
  receiver returns its bitmap and only missing parts are sent. A changed digest
  or expired checkpoint starts a new transfer. Checkpoints are encrypted at rest
  or stored as ciphertext, and never retain closed link session keys.
- **Completion.** Reassemble in index order, verify the transferred digest,
  decompress, and verify the original length and digest. Only then deliver the
  content and send a completion proof. A mismatch discards the segment and
  reports an error without exposing partial content to the application.
  Cancellation by either side releases buffers.

**Stock RNS Interop and Interface Bridges (`channel.reticulum.interfaces`)**

- **HDLC framing.** Add TCP client and server modes compatible with reference
  Python RNS `TCPServerInterface` and `TCPClientInterface` (default port
  4242). Each frame is delimited by `0x7E`; escape `0x7E` as `0x7D 0x5E`
  and `0x7D` as `0x7D 0x5D`. The incremental decoder handles arbitrary chunk
  boundaries, ignores empty frames, discards a malformed or oversized frame,
  and resynchronizes at the next delimiter. The existing KISS-framed TCP and
  UDP bridges remain available as a separate mode.
- **RNS packets.** Pin the compatibility profile to a tested reference RNS
  release. Encode the flags byte, hop count, 16-byte destination hash (preceded
  by a 16-byte transport id in header type 2), context byte, and payload.
  Support data, announce, link request, and proof packets. Derive destination
  hashes from the application name, aspects, and identity hash as RNS does:
  the first 16 bytes of `SHA-256(name_hash || identity_hash)`, where
  `name_hash` is the first 10 bytes of the SHA-256 of the expanded name.
  Implement signed RNS announces, path requests and responses, and the stock
  link handshake, Channel, and Resource formats in successive phases.
- **Identity and translation.** Keep stock RNS identities and Chaincraft
  identities in separate directories unless the operator maps them explicitly.
  A translating gateway verifies incoming packets, applies size limits, and
  forwards only explicitly enabled destination mappings. It does not claim
  end-to-end authentication across a translation that it performs itself.
  Unsupported packet types and interface access codes (IFAC) are reported and
  dropped; add IFAC support as a later phase before claiming compatibility with
  access-controlled interfaces.
- **RNode serial LoRa configuration.** Extend the KISS codec with an RNode
  command profile: frequency `0x01` and bandwidth `0x02` as big-endian
  32-bit hertz, TX power `0x03` as one byte in dBm, spreading factor `0x04`,
  coding rate `0x05` (5 to 8 for 4/5 to 4/8), and radio state `0x06`.
  These command bytes differ in meaning from standard KISS commands already
  listed in `channel.reticulum.live`, so the profile is explicit. Detect the
  device with `0x08` and read firmware version, then send parameters, compare
  the device's reported values, and enable the radio only when all match.
  Reject out-of-range values and configurations outside the operator's
  permitted band and power limits. Report RSSI, SNR, and airtime statistics,
  and use `READY` flow control to bound the transmit queue.
- **WebSocket-to-Reticulum gateway.** A host process accepts binary WebSocket
  messages, one Reticulum packet per message, from browser peers and forwards
  them to a configured Reticulum interface. Require `wss://` outside localhost,
  an origin allowlist, and authenticated sessions. Bind each session to its
  authenticated peer, cap connections, message sizes, rates, and queued bytes,
  and disconnect slow clients when their bounded queue fills. The gateway
  forwards end-to-end encrypted links without holding their session keys.
  Browser clients reconnect with backoff and reannounce after reconnecting.

**Destination Ratchets and Hybrid Post-Quantum Keys (`channel.reticulum.ratchet`)**

- **Rotating destination ratchets.** Each destination generates independent
  X25519 ratchet keys and publishes the current public key in a new signed
  announce format. The signature covers the destination, identity keys,
  ratchet public key, ratchet id, generation, timestamp, and expiry. The ratchet
  id is the first 10 bytes of the SHA-256 of the ratchet public key. Relays
  preserve the signed fields. Rotate on a configured interval or message count,
  retain at most 16 recent private ratchets, and erase expired ones.
- **Single-packet sealed messages.** The sender generates a fresh ephemeral
  X25519 key, combines it with the latest verified recipient ratchet, and
  derives a ChaCha20-Poly1305 key with HKDF-SHA256. The packet carries the
  ephemeral public key, ratchet id, and ciphertext; AAD binds the destination,
  suite, and ratchet id. Once the recipient and sender erase their corresponding
  secrets, recorded packets remain confidential. An optional additive LXMF
  envelope uses the same sealing while preserving the existing LXMF envelope
  for legacy peers.
- **Rollback and enforcement.** Accept a ratchet update only from the pinned
  destination identity and only with a newer generation. A legacy announce
  cannot remove a known ratchet. In enforced mode, reject messages sealed to
  the static key and refuse to send when no valid ratchet is known; request a
  fresh path instead. Migration mode may fall back to the static `box_pub`
  only when local policy allows it.
- **Hybrid post-quantum agreement.** Align with the
  [Quantum-Resistant Cryptography Roadmap](#quantum-resistant-cryptography-roadmap)
  using `x25519+ml-kem-768` (FIPS 203), with optional ML-KEM-1024. A
  destination publishes a signed ML-KEM encapsulation key, and a sender returns
  the KEM ciphertext. Combine the X25519 and ML-KEM secrets with HKDF-SHA256,
  binding both public keys, both ciphertexts or ephemeral values, the suite,
  and the destination into the transcript. Use the same combiner for hybrid
  links. Optional `ed25519+ml-dsa-65` signatures authenticate hybrid announces
  and require both signatures to verify.
- **Size and downgrade rules.** An ML-KEM-768 public key is 1184 bytes and its
  ciphertext is 1088 bytes, so hybrid key material cannot fit in one 500-byte
  packet. Distribute it through bounded fragments or
  `channel.reticulum.resource`, and verify the complete signed object before
  use. The initial fragment distribution must not itself require a hybrid link.
  Bind offered and selected suites into every signed transcript. A peer that
  requires hybrid mode rejects classical fallback, and unknown suites are
  rejected without side effects. PQC remains an optional dependency.

**Extended LXMF (`protocol.lxmf.extended`)**

- **Propagation Node peering.** Two `PropagationNode` instances open a
  `channel.reticulum.link` and identify themselves. Each announces its stamp
  cost, cost flexibility, peering cost, transfer limit, and sync limit. Peering
  requires an allowed identity or a valid peering stamp, and a node refuses a
  peering cost above its configured maximum.
- **Offer and get digest tables.** The sender offers a sorted table of up to 64
  message digests with their sizes and stamp difficulties. The receiver replies
  with the subset it wants, excluding digests already stored or recently
  expired. The sender then transfers only those envelopes, using
  `channel.reticulum.resource` for large batches. The receiver verifies every
  envelope and reports stored, duplicate, and rejected results. Recipients
  retrieve their own messages only after proving their identity over the link.
  Track per-peer synchronization state so the same message is not repeatedly
  offered, and use digest deduplication to stop forwarding loops.
- **Stamp-cost policies.** Each node sets a target difficulty and a flexibility
  range within `0..=MAX_STAMP_DIFFICULTY`. It accepts a stamp at or above
  `max(0, target - flexibility)`, preferring higher-cost messages when storage
  is full. A sender can add a stronger stamp without changing the signed message
  digest. Verify the actual stamp rather than trusting the declared difficulty.
- **Forwarding quotas.** Apply per-peer and per-source token buckets for
  message count and bytes, plus limits per transfer and per sync session.
  Return a retry delay when a quota is exhausted. Expire messages by TTL, retain
  bounded tombstones for expired and delivered digests, and never forward
  plaintext.
- **Paper messages.** Encode a signed, sealed message as `lxm://` followed by
  unpadded URL-safe base64, and render the URI as a QR code for air-gapped
  sneakernet delivery. The native payload is a versioned wrapper around the
  Chaincraft envelope; the stock profile uses the reference LXMF paper format.
  Decoding rejects padding, invalid base64, noncanonical encodings, wrong
  destinations, and bad signatures. Importing the same message twice is a
  no-op. Split messages that exceed one QR code into numbered parts carrying a
  common digest, and assemble them only when complete. Carriers can transport
  and submit paper messages without opening them.
- **NomadNet-style Micron pages.** Fetch pages addressed as
  `<destination>:/page/<path>.mu`, defaulting to `/page/index.mu`, through
  request and response messages on a Reticulum Link. Small responses use one
  packet; larger ones use `channel.reticulum.resource`, up to 64 KiB. Serve
  only registered paths, reject path traversal, and optionally require an
  identified initiator. Parse a minimal Micron subset: headings, dividers,
  plain text, bold and italic spans, and links. Render to a structured document
  or escaped text, never raw HTML, and do not execute dynamic page scripts.
  Cache pages by destination and path with a bounded TTL.

**Intermittent-Mesh Chaincraft Consensus and Playground Preset**

- **Shared-object routing.** Extend `ReticulumMeshBridge` so
  `chain.transfer` and other shared objects publish signed gossip through
  `channel.reticulum.transport`. Use direct multi-hop links when a path exists
  and fall back to `protocol.lxmf` store-and-forward when the destination is
  offline or partitioned. Batch small gossip messages to reduce radio airtime,
  and send snapshots and missing blocks through `channel.reticulum.resource`.
  Preserve the original signed `v = 1` envelope inside the carrier, and verify
  its origin signature after delivery.
- **Consensus experiments.** Run transfer, `consensus.poa`, `consensus.pow`,
  and BFT (`consensus.pbft`, `consensus.tendermint`, `consensus.hotstuff`)
  over the same mesh. Measure convergence time, duplicate traffic, bytes per
  committed transaction, and airtime under different loss rates and contact
  schedules.
- **Delay-tolerant behavior.** Persist bounded outbound queues with priority
  for consensus votes and control messages, then transactions, then bulk
  snapshots. Deduplicate by origin envelope digest across direct, relayed,
  LXMF, and paper delivery. On reconnection, exchange inventory digests and
  request only missing data. Expired messages are dropped before forwarding.
- **Consensus safety.** BFT timeouts scale with measured RTT and expected
  contact windows, but quorum thresholds never decrease during a partition.
  Nodes persist votes before sending and revalidate delayed votes against the
  current height and round. Transfer nodes queue locally signed transactions
  offline and reconcile them deterministically after reconnection, reporting
  rejected transactions and conflicting spends. A delivery receipt confirms
  transport delivery only; it is not a consensus vote or proof of finality.
- **Playground preset.** Add an interactive Reticulum mesh and LXMF preset to
  `playground.html` on the website `docs` branch, backed by a `node.preset`
  definition. Users create a multi-hop topology, announce destinations, open
  links, send LXMF messages to offline peers, transfer a resource, and exchange
  paper messages by URI or QR code. Controls inject loss, latency, relay
  failure, and partitions, and switch between transfer, PoA, PoW, and BFT.
  The view shows path tables, link state, propagation queues, resource progress,
  and consensus results. A seeded simulation mode replays the same event trace,
  and a live mode connects browser peers through the WebSocket gateway.

**Parity, compatibility, and conformance**

- **Lockstep delivery.** Each phase ships its `SPEC/features/` document,
  golden vectors, and Python, Rust, and TypeScript implementations together,
  with matching entries in `SPEC/features.yaml` and all three feature
  manifests. No language ships with a grace period.
- **Wire compatibility.** The Chaincraft wire envelope stays `v = 1`. New
  capabilities are opt-in and carried as additive messages or separate
  Reticulum frames. Existing announces, sealed messages, file fragments, KISS
  frames, and LXMF envelopes remain valid and byte-identical. `LinkMesh.join`
  on a `reticulum:` URI and `HOP_CAP` remain unchanged.
- **Browser-safe TypeScript.** Export codecs and protocol state machines from
  both the main entry and `typescript/src/browser.ts`. The browser entry uses
  no `node:*` imports, filesystem, TCP sockets, serial ports, or implicit
  timers. TCP, serial, and gateway hosting live in separate Node entry points;
  browsers use the injected WebSocket transport.
- **Deterministic vectors.** Generate golden vectors once from the Python
  reference with fixed keys, randomness, and ticks, and run them unchanged in
  all three languages.

| Vector file | Required scenarios |
|---|---|
| `conformance/vectors/channel-reticulum-link.json` | Exact handshake bytes and derived keys; forged proof; zero shared secret; replayed and reordered packets; keepalive timeout; teardown; ordered Channel retransmission; Buffer EOF and backpressure. |
| `conformance/vectors/channel-reticulum-resource.json` | Compressed and stored transfers; selective-ACK bitmaps; window changes; resume after disconnect; conflicting parts; decompression limit; digest mismatch; cancellation. |
| `conformance/vectors/channel-reticulum-interfaces.json` | HDLC and RNS packet fixtures captured from reference Python RNS; fragmented and malformed streams; RNode configuration and readback mismatch; gateway size and rate limits. |
| `conformance/vectors/channel-reticulum-ratchet.json` | Ratchet rotation and erasure; single-packet sealing; stale ratchet rollback; enforced mode; hybrid key agreement and downgrade rejection. |
| `conformance/vectors/protocol-lxmf-extended.json` | Peering refusal; offer and get exchange; stamp-cost flexibility; quota exhaustion; paper URI and multipart QR round trips; Micron page fetch, parsing, and path rejection. |
| `conformance/vectors/reticulum-delay-tolerant-mesh.json` | Partition and heal; fallback to LXMF; cross-carrier deduplication; snapshot sync; transfer, PoA, PoW, and BFT replay with identical committed results. |

**Phased acceptance criteria**

- **Phase A: Links and resources.** Ship `channel.reticulum.link` and
  `channel.reticulum.resource`. A mixed-language test transfers a chain
  snapshot across multiple hops, interrupts the connection, and resumes to the
  same verified digest.
- **Phase B: Interfaces and ratchets.** Ship `channel.reticulum.interfaces`
  and the classical part of `channel.reticulum.ratchet`. Integration tests
  exchange announces and packets with a pinned reference Python RNS instance
  over TCP in both directions, and a browser peer exchanges an encrypted
  message through the WebSocket gateway. Ship hybrid post-quantum mode after
  the corresponding post-quantum primitives are available.
- **Phase C: Extended LXMF and mesh consensus.** Ship
  `protocol.lxmf.extended`, the delay-tolerant consensus bridge, and the
  Playground preset. A mixed-language partition test delivers queued transfers
  and reaches the same committed state after healing.
- **Release gate.** All new and existing vectors pass in all three languages;
  `python3 tools/parity_check.py` passes; the TypeScript browser build contains
  no Node-only dependency; and existing `v = 1` wire vectors remain unchanged.

### Quantum-Resistant Cryptography Roadmap

<a id="quantum-resistant-cryptography-roadmap"></a>

This track adds **NIST-standard post-quantum cryptography (PQC)** across Python,
Rust, and TypeScript without breaking wire envelope **`v` = 1**. New algorithms
are opt-in via explicit `alg` tags and optional dependency extras. Lockstep
spec, vectors, and three implementations apply to each phase, same as any
other Level 2 feature.

#### Current posture

**Already strong against a harvest-now, decrypt-later threat to symmetric
cryptography (Grover’s bound):**

| Area | Mechanism | Notes |
|---|---|---|
| Payload digests | SHA-256 over canonical JSON | Envelope `id` (wire-v1 §2) |
| Merkle roots | SHA-256 of canonical JSON | Transfers, blocks, mementos, BitTorrent piece trees |
| PoW | Double SHA-256 style work | Consensus object, not broken by Shor |
| AEAD payloads | ChaCha20-Poly1305 (RFC 8439) | `crypto.box` / sealed chat and pubsub |
| Symmetric key size | 256-bit shared secret material | X25519 output used directly as AEAD key |

**Needs migration (broken by a cryptographically relevant quantum computer via
Shor’s algorithm on elliptic-curve problems):**

| Area | Today | Risk |
|---|---|---|
| Envelope signatures | `ed25519`, `schnorr` (secp256k1) | Forged envelopes and gossip |
| `chain.transfer` | Schnorr over secp256k1 | Forged transactions |
| `crypto.box` transport | X25519 ECDH | Session keys decrypted later if recorded |
| `crypto.vrf` | Deterministic ECDSA on secp256k1 | Predictable or forged VRF outputs |
| Consensus votes / proposals | Digest signatures tied to node keys | Equivocation, forged commits (PoA, PoS, PBFT, Transfer, Balance, UTXO presets) |

BLS (e.g. future Gasper work in [#18](https://github.com/jose-compu/chaincraft-monorepo/issues/18)) is likewise vulnerable and would migrate with the same agility framework.

#### Standards and interop baseline

Primary parameter sets (NIST process, 2024):

| Standard | Algorithm | Role in Chaincraft |
|---|---|---|
| FIPS 203 | **ML-KEM-768** (optional ML-KEM-1024 for high-assurance profiles) | PQC key encapsulation for transport and sealed sessions |
| FIPS 204 | **ML-DSA-65** (optional ML-DSA-87) | PQC signatures on envelopes, transactions, consensus messages |
| FIPS 205 | **SLH-DSA-SHA2-128s** or **SLH-DSA-SHAKE-128s** | Long-lived, infrequently rotated root keys (genesis, validator set roots, recovery) |

**Hybrid transition (recommended default during migration):**

| Hybrid | Classical + PQC | Use when |
|---|---|---|
| `ed25519+ml-dsa-65` | Ed25519 and ML-DSA-65 on the same 32-byte envelope digest | Envelopes, txs, hot consensus keys |
| `x25519+ml-kem-768` | X25519 and ML-KEM-768 shared secrets combined (e.g. HKDF-SHA256) | `crypto.box`, peer session keys, WebRTC-adjacent channels |

Wire envelope `v` stays 1. New `alg` string values and, where needed, `pk`
/ `sig` encodings as hex (length implied by algorithm) are registered in
`SPEC/wire-v1.md` §6 and feature specs. Nodes that do not implement PQC MUST
reject unknown `alg` values without processing payload side effects.

Cross-language interop targets **byte-identical** KEM ciphertexts, signature
bytes, and hybrid combiner outputs. Golden vectors in `conformance/vectors/`
are generated once from the Python reference path and consumed unmodified by
Rust and TypeScript.

#### Recommended dependencies (verified on registries, Dec 2026)

Packages below are **maintained**, map to FIPS 203/204/205, and favor easy
install (prebuilt wheels or pure Rust / pure JS) over a mandatory liboqs compile
for end users.

| Language | Primary (default recommendation) | Standards | Install / runtime | Why |
|---|---|---|---|---|
| **Python** | [`pqcrypto`](https://pypi.org/project/pqcrypto/) 1.0.0 | ML-KEM, ML-DSA, SLH-DSA | `pip install pqcrypto`; manylinux / macOS / Windows wheels (`cp39-abi3`) | One extra covers all three FIPS families without CMake or liboqs |
| **Python** (pure, slower) | [`kyber-py`](https://pypi.org/project/kyber-py/) 1.2.0, [`dilithium-py`](https://pypi.org/project/dilithium-py/) 1.5.1 | ML-KEM (FIPS 203), ML-DSA (FIPS 204) | Pure Python ≥3.9; no native build | Vectors, CI without wheels, teaching; pair with `pqcrypto` for SLH-DSA |
| **Python** (optional native) | [`liboqs-python`](https://pypi.org/project/liboqs-python/) 0.17.0 | Broad PQ suite via liboqs | Requires liboqs on the host | Accelerated lab setups only; not default for `pip install chaincraft` |
| **Rust** | [`ml-kem`](https://crates.io/crates/ml-kem) 0.3.x, [`ml-dsa`](https://crates.io/crates/ml-dsa) 0.1.x, [`slh-dsa`](https://crates.io/crates/slh-dsa) 0.2.x | FIPS 203, 204, 205 | Pure Rust; `default-features = false` per crate docs | RustCrypto stacks; highest recent download volume on crates.io |
| **Rust** (alternate pure API) | [`fips203`](https://crates.io/crates/fips203) 0.5.x, [`fips204`](https://crates.io/crates/fips204) 0.5.x, [`fips205`](https://crates.io/crates/fips205) 0.5.x | FIPS 203, 204, 205 | Pure Rust | Parallel implementations for cross-checking vectors |
| **Rust** (optional FFI) | [`pqcrypto-mlkem`](https://crates.io/crates/pqcrypto-mlkem), [`pqcrypto-mldsa`](https://crates.io/crates/pqcrypto-mldsa), [`pqcrypto-sphincsplus`](https://crates.io/crates/pqcrypto-sphincsplus) | ML-KEM, ML-DSA, SPHINCS+ family | liboqs-backed | Optional performance path behind a Cargo feature |
| **TypeScript** | [`@noble/post-quantum`](https://www.npmjs.com/package/@noble/post-quantum) 0.8.x | FIPS 203, 204, 205 (`ml-kem`, `ml-dsa`, `slh-dsa` subpaths) | Pure JS; works in browser, Node, and Playground | Matches Chaincraft’s `@chaincraft/core/browser` constraint (no native addons) |

Suggested optional extras (names illustrative, exact feature IDs land with spec):

```text
pip install "chaincraft[pqc]"          # pulls pqcrypto
cargo build --features chaincraft/pqc  # ml-kem + ml-dsa + slh-dsa
npm install @chaincraft/core @noble/post-quantum
```

#### Phased milestones

Each phase is a lockstep minor (or dedicated patch series if only docs and
`planned` registry entries). No envelope `v` bump until an explicit 2.0 decision.

**Phase 1: Crypto agility and algorithm-tagged material**

- Extend `SPEC/wire-v1.md` §6 with a versioned algorithm registry (`alg` strings,
  public key and signature byte lengths, hybrid encoding rules).
- Plumb algorithm dispatch in all three `crypto` modules; verification remains
  failure-safe (invalid, never uncaught exceptions on the receive path).
- Add `ctl.hello` (or successor) fields for offered signature and KEM algorithms;
  retain full interop with existing Ed25519-only peers.
- Register features in `SPEC/features.yaml` as `planned`, then `implemented`
  with vectors: `crypto.pqc.agility` (or split per primitive).
- **Deliverable:** nodes can advertise and verify at least one PQC `alg` on test
  envelopes while production defaults stay classical.

**Phase 2: Post-quantum and hybrid signatures**

- Implement **ML-DSA-65** and **hybrid Ed25519 + ML-DSA-65** for:
  - wire envelopes (`id` digest unchanged; dual `sig` or structured hybrid field per spec),
  - `chain.transfer` and preset block headers,
  - consensus presets: PoA, PoS, PBFT, Transfer, Balance, UTXO (vote / proposal / commit paths).
- Size budget: ML-DSA-65 signatures are ~3.3 KiB; gossip and Meshtastic fragment
  paths must account for larger envelopes (spec maximum frame sizes, fragmentation).
- **Deliverable:** `conformance/vectors/crypto-pqc-signatures.json` (and preset
  replay slices) pass in Python, Rust, and TypeScript.

**Phase 3: Post-quantum and hybrid transport key exchange**

- Implement **ML-KEM-768** and **hybrid X25519 + ML-KEM-768** for `crypto.box` and
  any future encrypted transport (browser data channel, TCP session upgrade).
- Define KDF input order and domain separation strings in spec (parity-critical).
- **Deliverable:** cross-language vectors for seal/open round-trips and hybrid
  session keys; optional interop with recorded classical-only peers (classical-only mode).

**Phase 4: Stateless hash-based signatures and Playground demo**

- **SLH-DSA** (FIPS 205, SHA2-128s or SHAKE-128s profile) for long-lived keys:
  genesis trust anchors, validator set commitments, slow-rotation recovery keys.
- Document operational constraints (stateless signing CPU cost, signature size ~8 KiB
  for 128s parameters) and restrict usage to low-frequency signing roles.
- Browser **Playground preset**: pure JS demo using `@noble/post-quantum` (keygen,
  sign envelope digest, verify) alongside existing Ed25519 controls.
- **Deliverable:** vectors for SLH-DSA on fixed digests; Playground documents payload
  limits for WebRTC / PeerJS gossip.

#### Conformance and performance guardrails

- **Vectors:** all PQC behaviour is pinned under `conformance/vectors/` with fixed
  seeds and known answer tests aligned to NIST ACVP-style byte fixtures where available.
- **Default install stays lean:** PQC crates and packages are optional extras; classical
  Ed25519 / Schnorr / X25519 remain the default code path until a preset opts in.
- **Payload budgeting:** document maximum safe message rates for Meshtastic fragments,
  UDP datagram cap (65507 bytes), and browser gossip when ML-DSA or SLH-DSA signatures
  dominate frame size; presets may cap concurrent PQC peers.
- **Parity gate:** each phase updates `SPEC/features.yaml` in the same pull request as
  the three manifests; `tools/parity_check.py` and `conformance/run_all.py` are mandatory.
- **Security review:** hybrid combiner and algorithm identifier strings receive explicit
  spec text to prevent downgrade and ambiguity attacks.

### Octra Fork, FHE, and STARK Aggregation

This track forks the Octra execution model into Chaincraft: deterministic **OCTB**
bytecode on the **Octra VM**, **Applied** (AppliedML / AML) for on-chain programs,
**HFHE / Circles** fully homomorphic encryption for private state, and a **Rust STARK
aggregation** layer that compresses PQ signature checks, VM traces, and FHE
state-transition proofs into compact block proofs. Wire envelope **`v` = 1** stays
frozen; new execution, FHE, and proof artefacts are opt-in preset and registry
features with lockstep spec and vectors where they affect observable node behaviour.
Node consensus, networking, post-quantum cryptography, and STARK aggregation remain
aligned with the **Quantum-Resistant Cryptography Roadmap** above and Chaincraft's
existing Rust-centric mesh core.

#### Recommended layer and language architecture

| Layer | Language / runtime | Rationale |
|---|---|---|
| Node, consensus, networking, PQ crypto, STARK aggregation | **Rust** | Performance, memory safety, and mature PQ and STARK crate ecosystems; matches Chaincraft's production Rust node and parity-critical paths |
| On-chain programs / private-state apps | **Applied (AML)** or **Rust/WASM** | Retain or refine Octra's **Applied** language (AppliedML / AML), which compiles to **OCTB** for the **Octra VM**, exposes standard types (`int`, `bool`, `address`, maps, structs, enums), keeps execution visible, and targets tokens, bridges, state machines, and encrypted-state apps (HFHE / Circles). Applied suits application logic, not node or consensus layers. Optional **Rust/WASM** complements Applied for general contracts that call FHE host functions |
| Low-level FHE cryptographic core (HFHE / Circles) | **C++/OCaml via FFI** (selective Rust port) | Preserve performance and audit surface of the existing HFHE / Circles engine behind a narrow Rust FFI boundary first; port hot paths to Rust only where benchmarking and review justify it |

#### Optional VM presets for programmable blockchain transactions

Blockchain presets gain an optional execution layer **beside** base account-model and
UTXO transfers (including block rewards from upcoming **1.21.0** work). The default
stays lightweight; VM overhead applies only when a preset opts in.

| Preset key | Execution engine | Scope |
|---|---|---|
| `none` (default) | No VM | Base transfers only (balance / UTXO + rewards); zero VM metering or state-root extension beyond existing mementos |
| `wasm` | Deterministic Rust/WASM runtime | General-purpose deploy/call transactions; optional FHE host functions for encrypted arguments or state slots |
| `octb` | Octra VM (OCTB bytecode) | Applied (AML) programs with HFHE / Circles encrypted state, bridges, and state machines |
| `evm` | Embeddable Rust EVM (e.g. `revm`) | Solidity/EVM-compatible deploy/call on any blockchain preset; EVM gas metering; optional Ethereum JSON-RPC compatibility for tooling |
| Custom / extensible | Registered backend | Third-party or experimental engines implementing the shared **ExecutionEngine** interface |

**`VmPreset` / `ExecutionEngine` abstraction (all blockchain presets that enable a VM):**

- Uniform **transaction payload dispatch**: classify and route base transfer vs.
  contract deploy vs. contract call without forking block structure.
- **Deterministic gas / metering** tied to preset parameters (block gas limit,
  per-op costs for OCTB, WASM, or EVM, FHE op surcharges where applicable).
- **State-transition hooks** into the active ledger model (balance, UTXO, or
  hybrid) so VM writes and base transfers commit in one block.
- **State-root commitments** (Merkle or memento digests) that cover VM storage and
  encrypted-state handles consistently across validating nodes.
- **Interop:** blocks may mix base transfers and VM transactions; validators that
  set `vm: none` never accept VM payloads on that preset.

Explorer and console surfaces (`cli.console`, `cli.explorer`) should expose active
`VmPreset`, gas usage summaries, and proof aggregation status when STARK batching is
enabled on the node.

#### Decoupled consensus and detached block execution

This track splits **block proposal, lightweight verification, and ordering** (the
consensus hot path) from **block execution** (a detached execution pipeline). Consensus
finalizes an ordered transaction list as soon as structural, proposer, and cheap
precheck rules pass. It does not wait for VM (`wasm`, `evm`, `octb`), HFHE /
Circles, or full state-transition execution. Working feature id (illustrative):
`consensus.detached_execution`.

**Core pipeline**

- **Consensus-time work:** validate block structure, proposer / consensus rules,
  transaction syntax, signatures, nonce ordering, and configured fee / balance /
  reserve prechecks; enforce max block size and transaction count for DoS bounds.
- **Finalize immediately:** commit the ordered transaction list and consensus
  metadata (height, parent hash, consensus votes) without requiring a fresh
  execution state root in the same block.
- **Detached execution:** a worker (in-process queue or dedicated executor) replays
  finalized blocks, runs VM and ledger transitions, emits per-transaction receipts,
  and advances the execution state on a deterministic schedule.

**Execution failure without block invalidation**

Individual transactions MAY **revert or fail** during detached execution. A failed
transaction produces a **deterministic failed receipt** (status, gas used, logs as
applicable) and charges inclusion / execution fees where the preset configures them.
The failure does **not** invalidate an already-finalized block and does **not** stall
consensus voting on the next height.

**Why this accelerates the chain (and pairs with VM presets, FHE, and STARKs)**

| Benefit | Mechanism |
|---|---|
| Shorter `block_time_ms` | Block production is no longer gated on slow WASM, OCTB, EVM, or HFHE work |
| Pipelining | Execution of block *H* overlaps proposal and voting on block *H + 1* |
| Parallelism | Disjoint state accesses within a block may execute concurrently behind a deterministic merge rule |
| Delayed state-root commitments | Commit execution state root of block *H − k* in block *H* (`execution_lag` / *k* configurable); validators stay aligned on deterministic execution while provers get a stable window |
| STARK batching | Detached execution hands traces to the **Rust STARK aggregation** layer; lag *k* matches proof generation and recursive verify cadence |

**Preset configuration and compatibility**

| Key | Values | Default |
|---|---|---|
| `execution_mode` | `sync` (execute before finalize) \| `detached` / `deferred` (decoupled pipeline) | `sync` for backward compatibility |
| `execution_lag` | Non-negative integer *k* for delayed state-root header fields | `0` in `sync`; preset-defined in `detached` (e.g. 2 to 32) |

Wire envelope **`v` = 1** stays frozen. Delayed state-root fields in block headers,
execution receipt envelopes (including failed-tx status), executor lag metrics on
`cli.console` / `cli.explorer`, and registry entries are **additive** preset features
with lockstep spec (`SPEC/features/consensus-detached-execution.md` or equivalent),
`SPEC/features.yaml` updates, and cross-language vectors under
`conformance/vectors/`.

**Design and safety requirements**

- **Deterministic failure semantics:** a reverted transaction never mutates application
  state beyond any configured fee deduction; every node emits the same receipt bytes
  for the same finalized block and execution inputs.
- **Consensus-time spam bounds:** signature verification, size limits, and optional
  balance / fee reserves must reject unexecutable spam before it enters the detached
  executor queue.
- **Reorg and finality alignment:** execution replays follow the same canonical chain
  choice as consensus; receipts for orphaned blocks are discarded per spec.
- **Bounded lag backpressure:** if execution falls behind a configurable safety
  watermark (e.g. finalized height minus executed height exceeds `max_execution_lag`),
  nodes MAY pause auto-produce, throttle ingress, or shed load until the executor
  catches up. Consensus does not silently fork execution state.

**Phased increments (spec-first, vector-backed)**

**Phase A: Specification and `sync` baseline**

- Normative split between consensus validation and execution replay; receipt encoding
  for success and deterministic failure.
- Registry `planned` entries; vectors for receipt bytes and lag-*k* header commitments
  on a minimal transfer-only preset.

**Phase B: Detached executor and delayed state roots**

- `execution_mode: detached` on selected blockchain presets; executor worker API in
  Rust with Python and TypeScript parity for replay-only nodes and tests.
- Delayed state-root header fields, `cli.console` lag / throughput metrics, explorer
  views for executed vs. finalized height.

**Phase C: VM, FHE, and STARK integration**

- Wire detached execution to `ExecutionEngine` presets (`wasm`, `octb`, `evm`) and HFHE
  transitions without blocking `block_time_ms`.
- Optional parallel execution scheduler with spec-pinned merge order; STARK trace export
  aligned with `execution_lag` and Phase 3 STARK milestones above.

#### Phased engineering milestones

Each phase below is a spec-first, vector-backed increment. Phases may ship as
dedicated registry features or as grouped lockstep minors; they do not imply an
envelope `v` bump.

**Phase 1: Octra VM and OCTB execution integration**

- Embed a deterministic **OCTB bytecode runtime** as a Chaincraft Rust
  protocol / state-machine backend behind **`ExecutionEngine`** with `octb` preset.
- Gas and metering, VM storage commitments, and state-root hooks aligned with
  existing `StateMemento` / Merkle rules.
- **Applied (AML) to OCTB** compiler and SDK integration: host-call ABI for private
  state, local test harness, reference private token, bridge, and state-machine apps.
- Wire **`wasm`** and **`evm`** presets (deterministic WASM engine and embeddable
  EVM via `revm` or equivalent) sharing the same dispatch and metering interface;
  optional Ethereum JSON-RPC subset for `evm` presets; FHE host calls optional in
  a later phase.

**Phase 2: HFHE / Circles FHE engine integration**

- Safe Rust **FFI bindings** to the C++/OCaml HFHE / Circles core: key generation,
  ciphertext serialization, homomorphic evaluation, threshold / Circles decryption.
- **Deterministic parameter sets** pinned in spec and vectors; rejection of unknown
  parameter IDs on the receive path.
- Client-side encryption and decryption wrappers in Python (`chaincraft`) and
  TypeScript (`@chaincraft/core`) SDKs; Rust remains the verifier and executor of
  on-chain FHE transitions.

**Phase 3: Rust STARK aggregation layer**

- Integrate a mature Rust STARK stack (evaluate **Plonky3**, **Winterfell**, or
  **Stwo**) to batch and recursively aggregate:
  - post-quantum and hybrid signature verification (from the PQ roadmap),
  - VM execution traces (`wasm`, `octb`, and `evm`),
  - FHE state-transition proofs where the preset requires them.
- Compact **block proofs** verifiable by light clients; wire-protocol message types
  for proof gossip and `cli.console` / explorer inspection hooks.

**Phase 4: Chaincraft core alignment (consensus, networking, PQ crypto, tooling)**

- Connect execution, FHE, and STARK pipeline to Chaincraft Rust **P2P networking**
  and consensus presets (including configurable **`block_time_ms`**).
- **Quantum-Resistant Cryptography Roadmap** integration: FIPS 203/204/205 hybrid
  material on envelopes, transactions, and consensus votes where presets opt in.
- Telemetry for proof sizes, prover latency, and FHE op counts on operator surfaces.

**Phase 5: Verification, benchmarking, and security gates**

- Cross-language test vectors for OCTB replay, WASM and EVM determinism, FHE
  round-trips, and STARK verify paths.
- FFI fuzzing and memory-safety checks on the HFHE / Circles boundary.
- STARK prover/verifier latency and proof-size benchmarks against preset gas limits.
- External cryptographic audit gates before production presets advertise `octb`,
  `evm`, or FHE-enabled `wasm` on public networks.

### 2.0

2.0 is reserved for a breaking change that cannot ship as a 1.x minor —
typically a new wire envelope (`v` > 1). Until then, envelope `v` stays 1, and
new capabilities keep landing as lockstep 1.x releases.

A 2.0 would also be the place to treat production-grade channels (real mail,
ICE/TURN, radio) and a browser-first mesh as default deployments rather than
optional adapters. Applications such as `nostraft` stay **outside** this
repository and consume the published packages.

---

## 7. Versioning

Full parity implies **lockstep releases**. All three packages and
`SPEC/release.yaml` carry the same version:

```
chaincraft (PyPI)          1.20.2
chaincraft (crates.io)     1.20.2
@chaincraft/core (npm)     1.20.2
SPEC/release.yaml          1.20.2
```

The git tag is `v1.20.2`. A later minor version still ships all three together.
A language cannot ship a minor version alone, because a minor version means a
new feature, and a new feature means all three have it.

Patch releases MAY be per-language for language-specific bug fixes, tagged
`v1.0.1-python`.

The wire protocol keeps its own number, envelope `v` = 1. It does not move when
the spec release moves.

---

## 8. Working rules

1. **Spec first.** A feature is specified in `SPEC/` before implementation.
   Pull requests adding behaviour with no spec entry are closed.
2. **Vectors with the first implementation.** The language that implements
   first writes the vectors. Porting without vectors is guesswork.
3. **Registry updated in the same pull request.** `SPEC/features.yaml` is never
   updated retroactively.
4. **Atomic cross-language changes.** A spec change plus three implementations
   lands in one pull request when possible. This is why it is a monorepo.
5. **Changed vectors need justification.** A diff under `conformance/vectors/`
   requires an explicit explanation in the pull request description.
6. **`exempt` needs a reviewer.** Self-approved exemptions are how parity
   commitments quietly die.
7. **Path-filtered CI, unfiltered parity gate.** A TypeScript-only pull request
   skips the Rust suite but never skips `parity_check`.
8. **Spec release stays in lockstep.** `SPEC/release.yaml` matches the three
   package versions. The parity gate fails when a stamp drifts.

See `AGENTS.md` for the contributor contract, human and agent alike.
