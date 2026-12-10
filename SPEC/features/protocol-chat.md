# protocol.chat

**Release:** 1.14.1

Named chat groups on the mesh. Envelope `type` is `app.chat`. There is no fork
choice; nodes that accepted the same messages hold the same membership and
history.

Room-style subscribe/publish with rooms is `app.pubsub`. This object names a
`group` and uses `join` / `leave` / `post`.

## Limits

| Name | Value |
|---|---|
| `MAX_GROUPS` | 32 |
| `MAX_MEMBERS` | 32 members in one group |
| `MAX_POSTS` | 64 posts in one group |
| `MAX_TEXT` | 1024 Unicode scalar values |
| name | 1 to 64 characters, each in `A–Z`, `a–z`, `0–9`, `.`, `_`, `-` |

A name is a `group` or an `author`.

## Messages

`app` is exactly `chat`. Extra keys are ignored.

```json
{"app":"chat","op":"join","group":"general","author":"alice"}
{"app":"chat","op":"join","group":"general","author":"alice","pk":"<64 lowercase hex>"}
{"app":"chat","op":"leave","group":"general","author":"alice"}
{"app":"chat","op":"post","group":"general","author":"alice","text":"hello","seq":0}
{"app":"chat","op":"post","group":"general","author":"alice","box":"<sealed hex>","seq":1}
```

## Validation

Same rules as `app.pubsub` with `group` / `join` / `leave` / `post` replacing
`room` / `subscribe` / `unsubscribe` / `publish`.

A `post` carries exactly one of `text` or `box`.

- `text`: unchanged, 1 to 1024 Unicode scalar values.
- `box`: lowercase hex of a `crypto.box` `seal` output. Decoded length is 29 to
  1052 bytes (12-byte nonce, 16-byte tag, 1 to 1024 plaintext bytes). Uppercase
  hex, odd length, both fields, or neither field is rejected.

`join` may include `pk`, 64 lowercase hex characters (32-byte X25519 public key).
Absent `pk` keeps prior behaviour.

Associated data for a sealed post is the canonical JSON bytes of:

```json
{"app":"chat","author":"<author>","group":"<group>","op":"post","seq":<seq>}
```

## State

`state()` returns `groups`: sorted by group name, each with `members` (sorted)
and `posts` sorted by `seq` then `author`. Each post stores either `text` or
`box`. When at least one join carried `pk`, the group also has `keys` sorted by
`author` (`author`, `pk`).

## Mesh client

`chat_node` is a mesh client (not a core-node command). JSON-lines commands:
`join`, `leave`, `post`, `open`, `state`, plus `connect`, `send`, `ids`,
`quit`. A `post` with `to`, `sk`, and `nonce` (hex) seals UTF-8 `text` and
broadcasts `box`; without those fields it still broadcasts `text`. An `open`
command (`box`, `sk`, `pk`, plus the same name fields and `seq`) returns the
plaintext locally; secrets stay on the command and are not written into gossip
state. Accepted chat operations are broadcast on `app.chat`.

`conformance/vectors/protocol-chat.json` replays acceptance and state.