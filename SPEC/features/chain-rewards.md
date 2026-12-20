# chain.rewards

**Release:** 1.21.0

Block reward schedules for `chain.transfer`. Schedules mint coinbase to
`header.producer` once per accepted block (including empty blocks). Legacy
integer `reward` on `chain.transfer` is unchanged; see `chain-transfer.md`.

Integers are in `0..=2^53-1`. `BPS = 10000`.

## Mutual exclusion

`reward` and `reward_schedule` must not both appear in a preset config. Constructing
`TransferChain` with non-zero `reward` and a schedule is rejected.

## Legacy mode

When no schedule is bound, each applied transfer credits `fee + reward` to the
producer (existing behaviour). Empty blocks mint nothing. `state().reward_schedule`
reports `{"kind":"legacy","reward":N}`. `last_reward` at the tip is `N` times the
transaction count of that block.

## Schedule mode

Transfers credit **fees only** to the producer. After all transactions in a block,
credit `mint(h)` to `header.producer` (create account if needed). Reject the block
when producer balance plus mint would exceed `2^53-1`. `state_root` is computed after
mint. `last_reward` is `mint(h)` on the tip block; `0` at height `0`.

## Schedule object

`reward_schedule` may be a full object or one of the names below (expanded to the
object shown).

| Name | Object |
|---|---|
| `fixed` | `{"kind":"fixed","initial":1}` |
| `halving` | `{"kind":"halving","initial":50,"interval":4}` |
| `tail` | `{"kind":"tail","initial":50,"interval":4,"tail":1}` |
| `linear` | `{"kind":"linear","initial":20,"decay":2,"floor":1}` |
| `geometric` | `{"kind":"geometric","initial":100,"decay_bps":1000,"floor":1}` |

Any object may add optional `cap` (`>=` genesis supply, `<= 2^53-1`).

### Kinds

**fixed** — `raw(h) = initial`.

**halving** — `interval >= 1`, `e = floor((h-1)/interval)`, `raw(h) = 0` when
`e >= 53`, else `floor(initial / 2^e)`.

**tail** — halving raw, then `raw(h) = max(tail, halving_raw(h))`.

**linear** — `decay >= 0`, `floor` default `0`, `delta = decay * (h-1)` (overflow
treats `raw = floor`), then `raw = max(floor, initial - delta)` when `initial > delta`.

**geometric** — `decay_bps` in `0..=9999`, iterate `r(1)=initial`,
`r(h) = floor(r(h-1) * (BPS - decay_bps) / BPS)`, `raw = max(floor, r(h))` with
`floor` default `0`.

### Supply cap

`genesis_supply = sum(genesis balances)`. `circulating_before` is the sum of
balances after applying the block's transactions and before mint. `room = cap -
circulating_before`. `mint(h) = min(raw(h), max(0, room))`. When `room = 0`, mint
`0` and still accept the block.

## `state()` additions

Always present on transfer chain snapshots:

| Key | Meaning |
|---|---|
| `total_supply` | Sum of balances |
| `last_reward` | Mint on the tip block (see above) |
| `reward_schedule` | Normalized schedule object, or legacy report |

## Vectors

`conformance/vectors/chain-rewards.json` pins schedule parsing rejections and
replay cases. `chain-transfer.json` is unchanged.