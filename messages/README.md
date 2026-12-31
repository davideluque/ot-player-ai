# Example messages

Each JSON file describes one message inside a game frame. [8.60](8.60/)
contains player actions and server reports for the TFS dialect.
[8.60-canary](8.60-canary/) covers differences and extra messages,
including a [choice window](8.60-canary/server-choice-window.json)
and the [player's answer](8.60-canary/player-answer-choice.json).

| Field | Meaning |
| --- | --- |
| `version` | `8.60` or `8.60-canary`, matching the folder |
| `from` | `server` or `player` |
| `about` | Short description |
| `bytes` | Unframed message before encryption, lowercase hex with spaces |
| `meaning` | An `ot-game` `Report` from the server or `Deed` from the player |
| `items_with_a_count` | Optional list of item ids followed by a count on the wire. Supplies the item layout for reading reports |

Use the same neutral terms across versions, such as `left_hand` and
`from_npc`. The available fields and values can differ between dialects.

[examples.rs](../crates/ot-protocol/tests/examples.rs) lists the examples
in `examples()` and `canary_examples()`. It checks filenames, meanings
and bytes, decoding and encoding each message. The ignored writer
`write_the_example_messages` regenerates both folders from those lists.
World Chat actions have separate examples in the
[client code](../crates/ot-protocol/src/game/client.rs).

Use invented names and numbers. Keep accounts, keys, captures and game
files out of the examples.
