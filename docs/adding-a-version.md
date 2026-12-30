# Adding a version of the game, or another server

The bots are not tied to one version of the game or to one server. This page
says how the program is cut for that, and what to write to make the bots play
somewhere new.

## The cut

Three things differ from game to game, and each sits behind its own interface:

| what differs | the interface | what there is |
| --- | --- | --- |
| the wire: how bytes say what happens | `ot_game::Wire` | `ot_protocol::v860` (version 8.60, in two dialects) |
| the server's data files: items, map, monsters, NPCs, spawns, spells | `ot_data::Reader` | `ot_data::tfs` (The Forgotten Server's files), `ot_data::canary` (Canary's) |
| the rules: speeds, how far one sees, fights, what one says to an NPC, the lines the server writes | `ot_game::Rules` | one constant for each of the profiles `tfs-860` and `canary-860` |

A **profile** names one of each. `profile` under `[server]` in `config.toml`
chooses the profile, and with it all three:

```toml
[server]
profile = "tfs-860"
```

Everything else, the bot's senses, its knowledge of the map, its brain, its
memory, speaks in neutral words only:

- `ot-game` holds the words: `Position`, `Item`, `Outfit`, creatures and what
  kind they are, `Slot` and `Place` for where a thing is, `Report` for what a
  server reports (a creature stepped, somebody said something, a shop opened)
  and `Deed` for what a player does (walk, say, attack, move a thing, buy). It
  depends on no version and holds no number of any wire.
- `ot-data` holds the picture of a server's data: `ItemTypes`, `Map`,
  `Monsters`, `Spells`, `Npcs`, `Spawn`, `Passages`, `Food`. A reader fills it;
  the picture itself names no file format.
- `ot-bot` uses only these. The file `crates/ot-bot/src/profile.rs` is the one
  place that knows versions, readers and servers by name.

The HTTP API uses the same neutral words, so that whoever reads it never
depends on a version either.

## What keeps it so

`crates/ot-bot/tests/neutral.rs` fails when

- anything in the bot but `profile.rs` names a version module (`ot_protocol`)
  or a reader of data files (`ot_data::tfs`),
- the neutral crate `ot-game` depends on a version,
- the neutral picture in `ot-data` names a reader,
- one of the server's own lines or words comes back into the bot's code as a
  text.

The tests run with every pull request.

## A new version of the wire

0. If only a few messages differ, no new module is needed. For 8.60, see
   `crates/ot-protocol/src/game/dialect.rs` for message layouts and `server.rs`
   beside it for Canary-only opcodes. `messages/8.60-canary` holds only the
   messages that differ.
1. Make a module for it next to `v860` (or a crate of its own, if it shares
   nothing) and implement `ot_game::Wire`:

   ```rust
   pub trait Wire: Send {
       fn version(&self) -> &'static str;
       fn received(&mut self, bytes: &[u8]);
       fn enter(&mut self, login: &Login) -> Result<Entry, Fault>;
       fn reports(&mut self, items: &dyn ItemLayout) -> Result<Option<Reports>, Fault>;
       fn deed(&mut self, deed: &Deed) -> Result<Vec<u8>, Fault>;
   }
   ```

   A `Wire` never touches a socket: it is fed the bytes that came and hands
   back the bytes to send. `enter` is called until it says `Entry::In`;
   whatever the version does to get in (a challenge, keys, a queue) happens
   inside. After that `reports` turns the bytes into `Report`s and `deed`
   turns a `Deed` into bytes.
2. Keep every number of the version inside the module. 8.60 has them in
   `crates/ot-protocol/src/game/numbers.rs`: slots, the addresses of carried
   things, ways of talking, kinds of line on the screen, condition bits,
   skulls, how an id tells a monster from a player. What the version knows
   and the neutral words do not have yet goes into an `Other(number)` or gets
   a new word in `ot-game`; a number never travels into the bot.
3. If the version has something no version before it had (a new kind of
   report, say), add it to `Report` or `Deed` as a new case in plain words.
   Existing cases keep their meaning: the bot, the example messages and the
   HTTP API all read them.
4. Write example messages for it (below) and test the module against them.

## Example messages

`messages/<version>/` holds one small JSON file per message: the version, the
bytes as hex, and the meaning in the neutral words. `messages/README.md`
describes the fields. For 8.60 the test `crates/ot-protocol/tests/examples.rs`
reads every file in both directions: the bytes must mean what the file says,
and the meaning must be written as those bytes.

A new version gets its own folder and the same kind of test. Where two
versions say the same thing, the `meaning` in their files is the same and only
the `bytes` differ; that is a good first test of a new module. Other programs
that speak the same version can test against the same files.

Only invented names, ids and numbers go into these files: never a real
account, a key, a capture from a real server, or anything from a game file.

## Another server's data files

Implement `ot_data::Reader`:

```rust
pub trait Reader: Send + Sync {
    fn name(&self) -> &'static str;
    fn read(&self, source: &Source) -> Result<GameData, DataError>;
}
```

`Source` is the server's data folder and, if the folder does not say which,
the map. `GameData` is everything a bot learns from the files before it logs
in: the item types, the map, the spawns, the NPCs with what kind each is and
what it trades in, the monsters, the ladders and doors, the spells, the food,
and the words the chat refuses. The reader for The Forgotten Server is
`crates/ot-data/src/tfs/`; a server that keeps the same things in other files
gets a module of its own next to it and fills the same picture, as
`crates/ot-data/src/canary/` does; it uses what the two have in common. Its
`a_real_server_is_read_whole` counts everything in a real server's folder, which
is how to know that a reader misses nothing.

What a reader must get right, because the bots lean on it:

- an item's flags (does it block, can it be picked up, is it a pile), its
  name as players see it, and for weapons what kind and how far they reach;
- for every tile what lies on it, whether it is a protection zone and whether
  it belongs to a house;
- which items are stairs, ladders, holes and doors, and which way they lead;
- for monsters their health, their attacks with the worst hit and whether
  they reach from afar; for spells who can cast them and what they cost;
- for NPCs what kind they are (a shop, a bank) and what they buy and sell.

The game files themselves never go into this repository; tests build small
pictures by hand or write tiny files of their own.

## Another server's rules

The rules are a plain value, `ot_game::Rules`: how long a step takes and what
a diagonal one costs, how far a player sees, how long a fight lasts and blocks
logging out, how much a pile holds, what the coins are worth, from how far an
NPC hears, what one says to an NPC (`hi`, `trade`, `bye`, `balance`), the
lines the server writes that a bot reads ("You are full.", "Your account
balance is …"), which weapon each vocation fights with. Every field says in
its comment which rule of the game it is.

A server with other rules gets its own constant. One test pins every rule
of the default profile, `tfs-860`.

Not everything a server does is in `Rules` yet. Still written into the bot's
knowledge of the map, and to be looked at when a server differs there: where
stairs and ladders come out, how doors open, and that houses are closed to
strangers.

## A new profile

In `crates/ot-bot/src/profile.rs`, add an entry to `PROFILES` that names the
wire, the reader and the rules. Then:

1. `otbot check` with the new profile in `config.toml` reads the data and
   says what it found.
2. `otbot knowledge` prints what the bots know of the map: places, spots to
   stand on, ways between floors. Look it over; a reader that gets flags
   wrong shows here first.
3. `otbot dangers` prints the hunting places with the level each one calls for.
   That comes from `Rules::fighters`: what a usual character of each level takes
   off a monster and what it bears, at the pace of that server. Compare a few
   places with what players say.
4. Log one bot in on a server of your own and watch it: walk, eat, shop,
   bank, hunt. Something is only done when it has been seen in the game.

The first profile is `tfs-860`: a server built on The Forgotten Server that
speaks 8.60. It is the default when `config.toml` names none. The second is
`canary-860`: Canary with an 8.60 port and the map of the real Tibia world.

## A large world

The bots of a large world live in one part of it. A behavior file says which (put
it in the behavior folder of that world's config; without it they live on the
whole map):

```toml
[home.town]
name = "Thais"     # a town on the map
reach = 170        # tiles from its temple
hunt_floors = 5    # how many floors above or below the temple's they hunt
hunt_reach = 250   # and how many tiles from the temple
```

Or in several cities, with boats between them:

```toml
[home.cities]
reach = 170
hunt_floors = 5
hunt_reach = 250
# names = ["Thais", "Carlin"]   # without it: the cities of the profile
```

Which towns of a map are fit to live in is a rule of that server (`Rules::cities`
in the profile). Where the boats go and what they cost the reader finds in the
server's own files, as `Npc::sails`: only passages anybody can buy, without a
quest or a condition. A boat no other boat leads back from is not used. Each bot
has a home among the cities: `home = "Carlin"` in config.toml, or one drawn
from its name. Why and when it travels is in `behavior/travel.toml`.

Where `Rules::beginners` names a town on the map, it comes in addition to
either choice above. Beginners live there without a vocation until the NPC lets
them go. A bot with no `home` is at home in one of the towns the NPC offers,
drawn from its name by the numbers beside them. One with another home chooses
among them too and goes on from there. With no vocation to choose, or the
island itself for a home, it stays. There is no way back.
At home on the island the wish to hunt fades with level until `island_until_level` in
`behavior/hunting.toml`. All bots there leave the ground to a real player who asks
or stays in sight, however brave the bot is.
They neither learn from hunts there nor use past hunts to choose a ground there.

On the mainland, `[hunt.memory]` in the same file sets how many levels a bot
waits after a death or a flight for its life. The brave return sooner. Running
out of mana or arrows adds no wait in levels. The bot compares its experience
and gold per minute with its own average. A good ground gets a small advantage.
A bot remembers which monsters it fought on its last few trips until the
program stops. Each kind counts once per trip, even on a short visit.
Hunting other monsters makes the old ones tempting again.

The log and dashboard give the first reason that fits, if any.

- “with nowhere else to go” when the bot returns to a place it would avoid.
- “tired of snake” when, with the same luck and past earnings, it would have
  chosen a snake ground if it hadn't hunted those monsters so often. On a
  mixed ground it names the kind whose numbers and recent hunts together
  cost the ground the most appeal.
- “went well there last time” when past earnings gave the chosen ground a bonus.

`otbot knowledge` then also shows how far it is from each temple to every depot,
shop and bank there, and what the boats cost. Which hunting places are for whom
`otbot dangers` shows.

`otbot hunts` shows the five best reachable grounds from each temple for each
vocation at levels 20, 40, 60, 80, 100 and 150. It assumes a solo hunter with
2,000 gold, middling courage and greed, no past hunts and no competition.
The distance is in tiles as the crow flies. Worth combines experience and gold
per minute over the usual hunt plus the walk there and back without haste.
The hunt lasts halfway between the two limits in `behavior/hunting.toml`.
The separate rates are for time on the ground, before expenses.
A kill takes at least one turn, plus three seconds to loot and move
on. Each spawn can supply only as many monsters as come back in a minute.
The profile's `respawn_rate` scales the map's return rate. Where the map
gives no time, the estimate starts at one per minute.
