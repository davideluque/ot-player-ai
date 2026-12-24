# Example messages

One folder per version of the game. Each file is one message as plain JSON:

| field | what it holds |
| --- | --- |
| `version` | the version of the game the bytes belong to, e.g. `"8.60"`; `"8.60-canary"` holds only what a Canary server writes in another way |
| `from` | `"server"` for what a server reports, `"player"` for what a player does |
| `about` | one line about the message |
| `bytes` | the message as it travels inside a frame, before any encryption: hex, a space between bytes |
| `meaning` | the same message in neutral words: a `Report` (from the server) or a `Deed` (from the player) of the crate `ot-game` |
| `items_with_a_count` | only where it matters: the item ids that are followed by a count. The message does not say which items are; a reader knows it from the server's item file |

The words in `meaning` are the same for every version: a slot is `"left_hand"`
and never a number, a way of talking is `"from_npc"`, a condition is
`"in_a_fight"`. Only `bytes` differ from version to version.

The module of each version is tested against its folder in both directions:
the bytes must read as the meaning, and the meaning must be written as the
bytes. For both folders that is `crates/ot-protocol/tests/examples.rs`, which also
writes the files (`cargo test -p ot-protocol --test examples -- --ignored`).
Any other program that speaks the same version can test against the same
files.

Everything in these files is invented: the names, the ids, the numbers of the
items. Nothing here comes from a real server, account or game file, and it
must stay so.
