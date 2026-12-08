# protocol.chat

**Release:** 1.13.0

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
{"app":"chat","op":"leave","group":"general","author":"alice"}
{"app":"chat","op":"post","group":"general","author":"alice","text":"hello","seq":0}
```

## Validation

Same rules as `app.pubsub` with `group` / `join` / `leave` / `post` replacing
`room` / `subscribe` / `unsubscribe` / `publish`.

## State

`state()` returns `groups`: sorted by group name, each with `members` (sorted)
and `posts` sorted by `seq` then `author`.

## Mesh client

`chat_node` is a mesh client (not a core-node command). JSON-lines commands:
`join`, `leave`, `post`, `state`, plus `connect`, `send`, `ids`, `quit`.
Accepted chat operations are broadcast on `app.chat`.

`conformance/vectors/protocol-chat.json` replays acceptance and state.