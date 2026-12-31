# The format of a recording

A recording describes what a player saw and tried to do. Bots can record
their own play. `otbot learn` summarises habits and routes offline.

Use the neutral words of [the game](adding-a-version.md). Use item names
and file-local creature numbers. Keep accounts, passwords, character names
and chat text out of the contents. Spell words are allowed. The filename
identifies the bot, so keep the files private.

Record a person's play only with their agreement. Keep the learned TOML
private too. It contains play times, favourite places and routes.

## The file

Use UTF-8 with one JSON object per line. Start with a header, then write
moments in order.

```
{"learning":1,"began":1760000000000,"session":1760000000000,"by":"bot"}
{"t":0,"saw":"me","place":{"x":1000,"y":1000,"z":7},"health":1.0,"mana":0.6,"level":8}
{"t":0,"saw":"creature","id":1,"kind":"monster","name":"Rat","place":{"x":1004,"y":1000,"z":7},"health":1.0}
{"t":0,"saw":"creature","id":2,"kind":"player","place":{"x":1001,"y":1003,"z":7},"health":0.9}
{"t":310,"did":"walk","way":"east"}
{"t":980,"saw":"step","to":{"x":1001,"y":1000,"z":7}}
{"t":1200,"saw":"spoke","id":2}
{"t":1500,"did":"attack","id":1}
{"t":3500,"saw":"me","health":0.55}
{"t":3900,"did":"cast","spell":"exura","heals":true}
{"t":4000,"saw":"me","health":0.7,"mana":0.2}
{"t":5500,"saw":"creature","id":1,"health":0.0}
{"t":5600,"saw":"gone","id":1}
{"t":6800,"did":"use","item":"dead rat","place":{"x":1002,"y":1000,"z":7}}
{"t":7400,"did":"take","item":"gold coin","count":3,"from":"container"}
{"t":9000,"did":"use","item":"health potion","on":0,"heals":true}
{"t":9900,"did":"leave"}
```

### The header

| Field | Presence | Meaning |
| --- | --- | --- |
| `learning` | mandatory | Format version `1`. |
| `began` | mandatory | When the file begins, in whole milliseconds since 1970, UTC. |
| `session` | optional | Session start in UTC milliseconds. Use the same time in all parts. If absent, later than `began` or over seven days earlier, the learner uses `began`. |
| `by` | optional | `"bot"` or `"player"`. |

### Every other line

| Field | Presence | Meaning |
| --- | --- | --- |
| `t` | mandatory | Whole milliseconds since `began`. It never goes back, and never passes seven days. |
| `saw` or `did` | mandatory, one of them | What kind of line it is. |

For routes, start with `me` and a `place`, then record `step` and enough
time at each end for a stay. A walk request alone gives no proof of movement.

A place is `{"x": 1000, "y": 1000, "z": 7}`, a direction `"north"`, `"northeast"`
and so on, and a share (of health, of mana) a number from 0 to 1.

### Observations

| `saw` | Mandatory | Optional | What |
| --- | --- | --- | --- |
| `me` | | `place`, `health`, `mana`, `level` | Bots give the initial place and available stats, then changes to stats. |
| `step` | `to` | | The player changed tiles. A jump can mean stairs, a boat or a spell. |
| `creature` | `id` | `kind`, `name`, `place`, `health` | A creature came into view, or this has changed about it. `kind` is `"monster"`, `"npc"` or `"player"`, and given on the first full sighting. A player never has a `name`. With `health` 0 it died. |
| `gone` | `id` | | It is out of view. |
| `spoke` | | `id` | Somebody said something. |
| `died` | | | The player died. |
| `gap` | | | Lines are missing. Break the trail here. |

### Actions

These are attempts. The server may refuse them.

| `did` | Mandatory | Optional | What |
| --- | --- | --- | --- |
| `walk` | | `way`, `to` | Asked for one step this way, or for a walk to a place. |
| `turn` | `way` | | Looked another way. |
| `attack` | `id` | | Chose a creature to fight. |
| `stop_attack` | | | Stopped targeting a creature. |
| `cast` | `spell` | `heals` | Said a spell's words. |
| `say` | | | Said anything else. |
| `use` | `item` | `place`, `on`, `heals` | Used an item. `place` is the item's tile for direct use or the target tile when a tool is used on something. `on` is the target creature's file-local id. |
| `take` | `item`, `from` | `count` | Took an item from a `"container"` (a body or box) or the `"ground"`. |
| `buy`, `sell` | `item` | `count` | Asked an NPC to trade. |
| `leave` | | | Asked to leave the game. |

Missing `count` means 1. Missing `heals` means false. Bots mark known
self-healing spells and items used on themselves, including mana potions.
A spell to heal a friend is a `cast` with only the spell words and no target
name. World Chat, private messages and other speech are `say`. Hearing
another speaker can give `spoke`, even before seeing them.

Id 0 means the player being recorded. Other numbers start at 1 and belong
to one file only. The same player keeps a number when heard and seen.

### Reader behaviour

The reader requires a valid version 1 header. It ignores extra fields and
blank lines. It counts unknown or malformed moments, including a truncated
line, backwards times and times past seven days, in `lines_passed_over`.
A file it cannot read gets a warning if another file is usable.
With no usable file the command fails.

## Recording the bots

Recording is off by default. To enable it in `config.toml`, use

```toml
[learning]
record = true
file_mb = 5       # start a new file at this size
keep_files = 40   # shared by all bots, oldest closed files go first
```

The recorder creates `recordings/` under the runtime folder with mode `700`
and new recording files with mode `600`. Filenames start with the file time
and include the bot's name. Open files stay until closed. If the writer
falls behind, the recorder tries to mark missing lines with `gap`.

Bots omit container contents, moves between depot and backpack windows,
server notices and the steps of other creatures already in sight.

## Learning from recordings

Use a new output file. An existing file keeps its old permissions.

```sh
(umask 077 && ./target/release/otbot learn var/recordings/*.jsonl > var/learned.toml)
```

This needs no settings or server. The TOML contains `learning`, `files`,
`lines`, `lines_passed_over`, `habits` and a list of routes under `route`.
Measurements with samples give `seen` and the 10th, 50th and 90th
percentiles (`low`, `typical`, `high`).

- Habits include hours played, minutes by UTC hour, session length, pauses
  of at least two seconds before an action, health at healing attempts,
  target deaths and time to loot. A step restarts the pause clock. Loot
  timing needs exactly one target death in the last two minutes since
  the previous take from a container.
- A stay lasts at least ten seconds without moving or fighting. The learner
  lists up to ten favourite places and up to 100 routes between stays.
  Similar walks count together. Each route gives `times`, the shortest
  walk's `steps` and `points` as `[x, y, z]` at the ends, bends and floor changes.
  Gaps and deaths break the trail.

Bots do not use this output to choose actions.
