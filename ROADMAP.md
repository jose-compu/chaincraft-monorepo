# Chaincraft Roadmap

Chaincraft is an open-source framework for peer-to-peer protocols. The ordinary
object is local: a chat room, publish-subscribe, a BitTorrent swarm, or a
content-addressed store. Consensus, ledgers, and sync are a feature class in
the same library, not the default.

Three implementations — Python, Rust, and TypeScript — are held at **100%
feature parity**. The spec release is **1.20.2** (`SPEC/release.yaml`). The
wire envelope `v` stays **1**. Tagged
[`v1.20.2`](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.20.2).
Published: [PyPI `chaincraft` 1.20.2](https://pypi.org/project/chaincraft/1.20.2/),
[crates.io `chaincraft` 1.20.2](https://crates.io/crates/chaincraft/1.20.2),
[npm `@chaincraft/core` 1.20.2](https://www.npmjs.com/package/@chaincraft/core/v/1.20.2).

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
| [1.4.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.4.0) | Pedagogical Avalanche (Slush, Snowflake, Snowball) and last-write-wins CRDT | [#5](https://github.com/jose-compu/chaincraft-monorepo/issues/5), [#11](https://github.com/jose-compu/chaincraft-monorepo/issues/11) |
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
| [1.17.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.17.0) | Pedagogical Kademlia-style DHT (`protocol.dht`) | [#12](https://github.com/jose-compu/chaincraft-monorepo/issues/12) |
| [1.18.0](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.18.0) | Reticulum (RNS) channel adapter (`channel.reticulum`) | [#113](https://github.com/jose-compu/chaincraft-monorepo/issues/113) |
| [1.20.2](https://github.com/jose-compu/chaincraft-monorepo/releases/tag/v1.20.2) | Browser data-channel mesh (`channel.browser`) | [#53](https://github.com/jose-compu/chaincraft-monorepo/issues/53) |

Consensus already in the library: PoW, PoS, PBFT, Tendermint, HotStuff, PoA,
PoET, Avalanche (Slush / Snowflake / Snowball), the VRF beacon, PoX, and
Ouroboros. Ledgers are balance and UTXO.

Channel adapters shipped in 1.0.0 are pedagogical: mail, WebRTC, and forum are
in-memory buses. A live SMTP/IMAP path, ICE-backed data channels, and a live
forum adapter remain open (see §6). The 1.3.0 UDP listener is localhost; TCP
stays the interop default.

---

## 6. Upcoming

### Next

**1.21.0** (lockstep minor: spec, vectors, and all three implementations)

- **Block rewards for transfer / PoW blockchains.** Coinbase / block reward
  crediting the miner or producer on valid blocks, across Python, Rust, and
  TypeScript with parity vectors and spec.
- **Configurable reward and tokenomics schedules as part of the chosen preset.**
  `node.preset` and `browser.preset` select from built-in reward and tokenomics
  schedules (such as fixed block reward, halving schedule, tail emission, linear
  or geometric decay, and supply cap rules) as preset parameters.
- **Playground transaction transfer and gossip.** A Transfer button and
  transaction signing/submission flow in the browser build and Playground so
  browser peers can submit transfers, gossip transactions over PeerJS, and
  mine or produce blocks that include those transactions and block rewards.

- [#18](https://github.com/jose-compu/chaincraft-monorepo/issues/18) Ethereum Gasper (Casper FFG + LMD-GHOST)

### Later 1.x

Each item is a lockstep minor: spec, vectors, and all three implementations.

**Consensus backfill** (pedagogical objects, ticks as messages, no live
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
  Stellar SCP (Federated Byzantine Agreement). Spec work is also in
  [PR #69](https://github.com/jose-compu/chaincraft-monorepo/pull/69).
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

Yggdrasil is brought in the way Reticulum and Meshtastic were: a pedagogical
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
