# protocol.pubsub

**Release:** 1.14.0

Topic-scoped publish/subscribe with subscriber state and a pinned relay rule.
Envelope `type` is `app.topic`. This is not `app.pubsub`, which keeps room logs
without relay targeting.

## Limits

| Name | Value |
|---|---|
| `MAX_TOPICS` | 32 |
| `MAX_SUBSCRIBERS` | 32 subscribers on one topic |
| `MAX_POSTS` | 64 posts on one topic |
| `MAX_TEXT` | 1024 Unicode scalar values |
| name | 1 to 64 characters, each in `A–Z`, `a–z`, `0–9`, `.`, `_`, `-` |

A name is a `topic` or a `peer`.

## Messages

`app` is exactly `topic`.

```json
{"app":"topic","op":"subscribe","topic":"news","peer":"alice"}
{"app":"topic","op":"subscribe","topic":"news","peer":"alice","pk":"<64 lowercase hex>"}
{"app":"topic","op":"unsubscribe","topic":"news","peer":"alice"}
{"app":"topic","op":"publish","topic":"news","peer":"alice","text":"hello","seq":0}
{"app":"topic","op":"publish","topic":"news","peer":"alice","box":"<sealed hex>","seq":1}
```

Validation mirrors `app.pubsub` with `topic` / `peer` fields.

A `publish` carries exactly one of `text` or `box`, with the same rules as
`protocol.chat` `post` / `box` / `pk`.

Associated data for a sealed publish is the canonical JSON bytes of:

```json
{"app":"topic","op":"publish","peer":"<peer>","seq":<seq>,"topic":"<topic>"}
```

## State

`state()` returns `topics` with `subscribers` and `posts` (`peer`, `seq`, and
either `text` or `box`). When at least one subscribe carried `pk`, the topic
also has `keys` sorted by `peer` (`peer`, `pk`).

## Relay

`relay_targets(mode, topic, subscribers, peers)` returns peer names in code-point
order:

| `mode` | Result |
|---|---|
| `flood` | every name in `peers` |
| `scoped` | names in `peers` that appear in `subscribers[topic]` |

Any other mode returns `[]`. `subscribers` maps topic name to subscriber peer
names.

## Mesh client

`topic_node` exposes `subscribe`, `unsubscribe`, `publish`, `state`, `mode`
(`flood` only in this release’s client default, vectors also pin `scoped`),
`peer_add`, and `relay`.

`conformance/vectors/protocol-pubsub.json` covers object replay and relay cases.