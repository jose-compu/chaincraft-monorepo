# consensus.tendermint

**Release:** 1.23.1

Experimental Tendermint-style rounds (propose / prevote / precommit). One
replica's log, driven by messages — it does not broadcast. A `tick` message
advances the round without a wall clock.

## Parameters

| Name | Default | Rule |
|---|---|---|
| `replicas` | `r0`, `r1`, `r2`, `r3` | Unique non-empty ids, stored sorted by code point. `N >= 1`. |

`f = (N - 1) // 3`. Quorum `q = (2 * N) // 3 + 1` (strictly greater than `2N / 3`, so any two quorums overlap in at least `f + 1` replicas for every `N >= 1`). Proposer for `(height, round)` is
`replicas[(height - 1 + round) % N]`.

## Message

Vote:

```json
{"consensus":"tendermint","digest":"<64 hex>","height":1,"phase":"propose","replica":"r0","round":0,"value":"hello"}
```

`phase` is `propose`, `prevote`, or `precommit`.
`height >= 1`, `round >= 0`. `replica` is a member of the set.
`digest` is 64 lowercase hex chars.

On `propose`, `value` is a required string and
`digest == sha256_hex(canonical_json(value))`. The `replica` MUST be the
proposer for `(height, round)`. Prevotes and precommits omit `value`.

Tick (no `replica`, `digest`, or `value`):

```json
{"consensus":"tendermint","phase":"tick","height":1,"round":0}
```

## `is_valid`

False on structural, proposer, or digest violations. Boolean numeric fields
are rejected. A well-formed message for a different height or round is valid;
`add_message` ignores it.

## `add_message`

Operate only when `height` and `round` match the object's current pair
(initially height `1`, round `0`):

1. **propose.** If none stored, store `(digest, value)` unless `locked_digest`
   is non-empty and differs — then ignore. A second propose is ignored.
2. **prevote.** Ignored until a proposal is stored or when `digest` differs.
   First vote per replica is kept. At `q` prevotes for the stored digest, set
   `locked_digest` and `locked_round` to this round.
3. **precommit.** Ignored until `locked_digest` equals the stored proposal
   digest and `locked_round` equals the current `round` (a polka of `q`
   prevotes in the current round). First vote per replica is kept. At `q` precommits, append
   `{digest, height, round}` to `decided`, increment `height`, reset `round`
   to `0`, and clear the proposal, vote maps, and lock.
4. **tick.** Increment `round`, clear the proposal and vote maps, keep the
   lock.

## Snapshot

Alphabetical keys: `decided`, `height`, `locked_digest`, `locked_round`,
`precommits` (count for the stored digest), `prevotes` (same), `round`.

`emit_state_memento()` returns
`normalize(merkle_digest({"decided":[...digests],"height":h,"v":1}), [])`.
`is_merkelized()` is true.

`conformance/vectors/consensus-tendermint.json` pins quorum decide, ignored
votes, tick with lock, and duplicate prevote behaviour.