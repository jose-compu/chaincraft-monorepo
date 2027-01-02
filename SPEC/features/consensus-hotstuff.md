# consensus.hotstuff

**Release:** 1.23.1

Experimental HotStuff-style views (prepare / pre-commit / commit / decide).
One replica's log, driven by messages — it does not broadcast. A `tick`
message advances the view without a wall clock.

## Parameters

| Name | Default | Rule |
|---|---|---|
| `replicas` | `r0`, `r1`, `r2`, `r3` | Unique non-empty ids, stored sorted by code point. `N >= 1`. |

`f = (N - 1) // 3`. Quorum `q = (2 * N) // 3 + 1` (strictly greater than `2N / 3`, so any two quorums overlap in at least `f + 1` replicas for every `N >= 1`). Leader for view `v` is
`replicas[v % N]`.

## Message

Vote:

```json
{"consensus":"hotstuff","digest":"<64 hex>","phase":"prepare","replica":"r0","view":0,"value":"hello"}
```

`phase` is `prepare`, `pre-commit`, `commit`, or `decide`.
`view >= 0`. `replica` is a member of the set.
`digest` is 64 lowercase hex chars.

`value` is allowed only on `prepare` from the leader; any other message
carrying `value` is invalid. The leader's `prepare` must carry `value`, and
`digest` must match `merkle_digest(value)`. That message is also the leader's
prepare vote. Other prepare votes omit `value`.

Tick:

```json
{"consensus":"hotstuff","phase":"tick","view":0}
```

## `is_valid`

False on structural, leader, digest, or `value` placement violations.
Boolean `view` is rejected. A well-formed message for a different view is
valid; `add_message` ignores it.

## `add_message`

Operate only when `view` matches the object's current view (initially `0`):

1. **prepare.** If no proposal is stored, accept only from the leader, and
   only if the lock is empty or `digest` equals `locked_digest`. Later
   prepares are votes: ignored until a proposal exists or when `digest`
   differs. First vote per replica is kept. At `q`, `prepare_qc` is the
   sorted list of replica ids that voted.
2. **pre-commit.** Ignored until `prepare_qc` is non-empty. At `q`, set
   `precommit_qc` and `locked_digest` to the proposal digest.
3. **commit.** Ignored until `precommit_qc` is non-empty. At `q`, set
   `commit_qc`.
4. **decide.** Ignored until `commit_qc` is non-empty. At `q`, append
   `{digest, view}` to `decided`, increment `view`, and clear the proposal,
   vote maps, QC lists, and lock.
5. **tick.** Increment `view`, clear the proposal, vote maps, and QC lists;
   keep `locked_digest`.

## Snapshot

Alphabetical keys: `commit`, `commit_qc`, `decide`, `decided`, `locked_digest`,
`precommit`, `precommit_qc`, `prepare`, `prepare_qc`, `view`.

`emit_state_memento()` returns
`normalize(merkle_digest({"decided":[...digests],"v":1,"view":v}), [])`.
`is_merkelized()` is true.

`conformance/vectors/consensus-hotstuff.json` pins quorum decide, ignored
votes, tick with lock, and boolean `view` rejection.