# The format of a recording

A recording says how somebody plays: what the player saw, what they did, and
when. The bots can write such files about themselves today; the web client may
one day write them about a person who agreed to it. `otbot learn` reads them and
turns them into habits and routes.

- **It speaks the neutral words of the game**, those of the [API](api.md) and of
  [adding a version](adding-a-version.md): a thing has its name, a place its
  three numbers on the map. No number of one version of the protocol is in it,
  no item id and no creature id.
- **No passwords, no accounts.** A writer never puts them in, nor the name of the
  character that plays.
- **Nothing anybody said.** At most *that* somebody spoke. The player's own words
  are left out too: they may name others, or be a password typed into the wrong
  window. The words of a spell are not talk.
- **No names of other players.** Each has a number instead, which means something
  within this one file only.

## The file

Text in UTF-8, one JSON object a line. The first line is the header; every other
line is one moment. Lines are in the order things happened.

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

| Field | | What |
| --- | --- | --- |
| `learning` | mandatory | The version of the format: `1`. |
| `began` | mandatory | When the file begins, in whole milliseconds since 1970, UTC. |
| `session` | optional | When the time in the game began. A long session may be cut into several files; this is the same in all of them. Without it, the file is a session of its own. |
| `by` | optional | `"bot"` or `"player"`. |

### Every other line

| Field | | What |
| --- | --- | --- |
| `t` | mandatory | Whole milliseconds since `began`. It never goes back, and never passes seven days. |
| `saw` or `did` | mandatory, one of them | What kind of line it is. |

The rest depends on the kind. Which kinds a file has is up to its writer: only
`me` with a `place`, once at the beginning, and `step` are needed for routes. What
a file does not have is simply not learned from it.

A place is `{"x": 1000, "y": 1000, "z": 7}`, a direction `"north"`, `"northeast"`
and so on, and a share (of health, of mana) a number from 0 to 1.

What the player saw:

| `saw` | Mandatory | Optional | What |
| --- | --- | --- | --- |
| `me` | | `place`, `health`, `mana`, `level` | How the player is. All of it at the beginning of a file, then only what changed. |
| `step` | `to` | | The player is on another tile. If it is not the next one, something took it there: stairs, a boat, a spell. |
| `creature` | `id` | `kind`, `name`, `place`, `health` | A creature came into view, or this has changed about it. `kind` is `"monster"`, `"npc"` or `"player"`, and mandatory the first time an `id` is there. A player never has a `name`. With `health` 0 it died. |
| `gone` | `id` | | It is out of view. |
| `spoke` | | `id` | Somebody said something. |
| `died` | | | The player died. |
| `gap` | | | Lines are missing here: do not conclude anything from before to after. |

What the player did:

| `did` | Mandatory | Optional | What |
| --- | --- | --- | --- |
| `walk` | | `way`, `to` | Asked for one step this way, or for a walk to a place. |
| `turn` | `way` | | Looked another way. |
| `attack` | `id` | | Chose a creature to fight. |
| `stop_attack` | | | |
| `cast` | `spell` | `heals` | Said a spell's words. |
| `say` | | | Said anything else. |
| `use` | `item` | `place`, `on`, `heals` | Used a thing it carries, or the one at `place`; `on` is the creature it was used on. |
| `take` | `item`, `from` | `count` | Took a thing: `from` is `"container"` (a body, a box) or `"ground"`. |
| `buy`, `sell` | `item` | `count` | |
| `leave` | | | Asked to leave the game. |

Bots set `heals` to `true` for healing spells and any item used on themselves,
including mana potions. Omit it if unknown; then nothing is learned about healing.
`count` is 1 when it is left out.

An `id` is a number of this file: 0 is the player who is recorded, everybody else
gets the next free one when first seen. Another file starts anew.

## How it grows

- A new kind of line, or a new optional field, may be added at any time without
  a new version. **A reader passes over what it does not know.**
- What is here keeps its name and its meaning. Changing one, or making something
  mandatory, makes version 2. A reader refuses a file with a version it does not
  know.
- New words come from the neutral ones in `crates/ot-game`, and never carry what
  the first section rules out.
- A last line that was cut off is passed over: whoever writes may be interrupted.

## Recording the bots

Off unless `config.toml` says so:

```toml
[learning]
record = true
file_mb = 5       # a file that is this large is closed, and the next one begun
keep_files = 40   # of all bots together; the oldest go first
```

The files are in `recordings` in the runtime folder, readable by their owner only.
Each filename gives the file's start time and the bot's name. The header gives
both file and session start times. Recordings say where a bot was and when,
so they stay out of git.

A bot never waits for its recording: a thread of its own writes the files. If that
one cannot keep up, lines are lost and a `gap` says so.

What the bots do not record yet: how other creatures move once they are in view,
what is in an open container, and messages of the server.

## Learning from recordings

```
otbot learn var/recordings/*.jsonl > learned.toml
```

needs no config and no server. It prints TOML:

- **habits**: how long pauses are and how often (two seconds or more in which the
  player neither does anything nor walks), its share of health when `heals` is
  `true`, time from a target's death to the next withdrawal from any container
  (only one target death since the last withdrawal, counting back at most
  two minutes), how long it stands
  at a place without a step (ten seconds or more, fights left out) and where, how
  long its sessions are and at which hours of the day (UTC). Each measure is given
  as how often it was seen and a `low`, `typical` and `high` value: a tenth of
  all cases are below `low`, half below `typical`, a tenth above `high`.
- **routes**: walks from one such place to another, reduced to the points where
  they bend or change floors, with how often each was taken. Walks between the
  same two places that keep close to each other are one route. A bot can follow
  it point by point with the walking it has.

Nothing uses them yet: the bots behave the same with or without them.
