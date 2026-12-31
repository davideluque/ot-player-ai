# Adding a version or server

Start with [profile.rs](../crates/ot-bot/src/profile.rs). Each entry in
`PROFILES` combines a wire, a data reader and rules. Reuse the parts that
match. Select the entry with `[server]` → `profile` in `config.toml`.

| Profile | Wire | Reader and data folder |
| --- | --- | --- |
| `tfs-860` (default when omitted) | `8.60`, `Dialect::Tfs` | `ot_data::tfs::Tfs`, the server's data folder |
| `canary-860` (example) | `8.60-canary`, `Dialect::Canary` | `ot_data::canary::Canary`, the parent of `data` and the datapack |

Keep version choices in the profile. Use neutral terms in the brain,
[dashboard](api.md) and [recordings](learning-format.md).
[neutral.rs](../crates/ot-bot/tests/neutral.rs) checks protocol and reader
references, dependencies of `ot-game`, selected server phrases and server
and city names in code and shipped behaviour. Extend its coverage for
new readers and profiles. Keep the existing checks.

## Wire

For small differences see [dialect.rs](../crates/ot-protocol/src/game/dialect.rs).
It handles field widths, outfits, shop money, text items and choice windows.
See `game/server.rs` for incoming messages, `game/client.rs` for actions
and `game/numbers.rs` for translations such as equipment slots and voices.

For a new protocol, implement [`ot_game::Wire`](../crates/ot-game/src/wire.rs)
alongside [v860](../crates/ot-protocol/src/v860.rs).

1. Return the version label from `version`. Buffer bytes in `received`.
   The connection in `ot-bot/src/net.rs` handles sockets and timing.
2. Use `enter` for login. Return `Entry::Waiting`, `Send`, `Queue`, `Refused`
   or `In` as appropriate.
3. In `reports`, wait for a whole frame. Use `ItemLayout` to read counts.
   Preserve report order and any reports read before a fault.
4. Encode each `Deed` in `deed`. For new actions or observations add neutral
   cases to `ot-game` and follow them through `world.rs` and the brain.
   For example, public chat uses `Deed::OpenChannel`, `Speech::Channel`
   and the channel on incoming `Speak` reports.
5. Add [example messages](../messages/README.md) and check encoding and
   decoding with invented data. Keep captures and game files private.

## Server data

Implement [`ot_data::Reader`](../crates/ot-data/src/lib.rs) in a reader
module. Supply `name` and `read(&Source)`. Read only. `Source.dir` is
`data_dir`. An explicit `map_file` can be absolute or relative to that
folder. Otherwise the supplied readers look for a single map.

Fill `GameData` with the facts the bots use.

- **Items and map.** Provide item layout, names, flags, weight, equipment
  requirements, weapon types and ranges. Mark quiver use where needed.
  Set `map_id` from the map file. Read protection zones, houses, obstacles,
  doors and passages between floors. Check landing tiles and scripts in
  `knowledge.rs` when movement differs.
- **Hunts.** Match spawn names to displayed names. Read positions, return
  times, health, attacks, elements, experience and loot chances and counts.
  Keep all loot sources. `value.rs` estimates the effort to get equipment
  or ingredients from the easiest source.
- **Spells.** Include vocation, level, cost, range, cooldowns, targeting,
  damage and healing. Distinguish self-heals, heals for a friend,
  single-target and surrounding attacks, and runes.
- **NPCs.** Fill `kind`, `wares`, `sails` and optional `promotion`.
  Include unconditional passages with destination, fare and landing.
  A promotion needs the level, price, request, question and confirmation,
  plus any custom greeting and success text. Match the question to the
  right offer when one NPC teaches several things.
- **Other data.** Supply food, outfit choices by sex and blocked chat
  fragments where available. The [Canary reader](../crates/ot-data/src/canary/mod.rs)
  also reads imbuement and outfit ingredients, separate monster and NPC
  spawns, map layers and shop scripts. It reuses parts of the
  [TFS reader](../crates/ot-data/src/tfs/mod.rs).

## Rules and registration

Build a [`Rules`](../crates/ot-game/src/rules.rs) value in the profile.
Match `sight` to the wire's map layout. Set walking speed and step timing,
fight and disconnect timers, character handover, potion and spell timing,
rune range, damage and respawn rates. Check regeneration, items, coins,
body ownership, vocations and the `fighters` estimates for each fighting style.

| Feature | What to set |
| --- | --- |
| Public chat | `talk.public` is the channel number and first speaking level. Canary uses World Chat (3, level 2). Use `None` without a channel |
| Depot | `depot` specifies locker ids, three successive window item ids and the destination for any free slot. Use `None` without storage |
| NPCs and server messages | `words` and `lines` cover greetings, bank replies, trade cancellation, promotion already granted, combat messages, login refusals and restart warnings |
| Cities and calendar | Set `cities`, optional `beginners` and optional `daily_restart` |

Add the profile name, `wire` and `data` labels, `new_wire` and `new_reader`
constructors, `knows_key` validator and `rules` reference to `PROFILES`.
Add profile and reader tests with small invented maps and messages.

For depot visits check `[pack.loot]` in [hunting.toml](../behavior/hunting.toml).
`effort` sets the threshold for keeping rare finds. `worth` and `sell_share`
help decide when to sell instead. Bots treat 30 entries as full and check
the contents again after a day even when they have nothing to move.

## Towns and travel

[home.toml](../behavior/home.toml) uses the profile's cities. Without profile
cities or explicit names there is no city boundary. Hunting grounds must
still be within 120 tiles of the bot and on the home temple's floor, or
the current floor when there is no home.

To restrict the towns, use one of the following sections. Check that each
enabled bot's configured `home` belongs to the resulting list.

```toml
[home.town]
name = "Thais"
reach = 170
hunt_floors = 5
hunt_reach = 250
```

```toml
[home.cities]
names = ["Thais", "Carlin"]
reach = 170
hunt_floors = 5
hunt_reach = 250
```

Each named town needs a temple. `reach` sets the city radius.
`hunt_floors` and `hunt_reach` limit nearby hunts. A beginners' town with
a temple is added separately. Beginners can leave at the profile's level
with a configured vocation. If their home is unavailable as a direct
destination, they choose among the offered towns by weight. With no
vocation or the island as home they stay. The island passage is one way.

Ordinary crossings need a way back. [travel.toml](../behavior/travel.toml)
controls trips for hunting, friends, exploration and equipment. For promotion
a bot prefers fewer crossings, then less walking. It budgets for supplies,
the fee and travel home. It can visit a local ruler on foot. It remembers
confirmation and can postpone a failed visit.

## Where decisions happen

Start at `Brain::tick` and `live` in [brain/mod.rs](../crates/ot-bot/src/brain/mod.rs).
The files below are in that directory.

| Files | Responsibility |
| --- | --- |
| `data.rs`, `pieces.rs`, `needs.rs`, `goals.rs`, `tree.rs` | Read behaviour, evaluate goals and run plans |
| `events.rs`, `supplies.rs`, `reflexes.rs`, `flight.rs` | Notice changes, check supplies, heal, fight or flee |
| `duel.rs`, `friends.rs`, `skulls.rs`, `quarrel.rs` | Defence, calls for help and encounters with players |
| `hunting.rs`, `band.rs`, `company.rs` | Grounds, group roles, following and turns at loot |
| `pack.rs`, `collect.rs`, `depot.rs`, `gear.rs` | Choose, store, retrieve and equip finds |
| `shopping.rs`, `banking.rs`, `travel.rs` | Shops, bank, voyages and promotion |
| `talk.rs`, `talk/channel.rs` | Conversations, news and public replies |

Keep cross-cutting brain tests in `brain/tests/`. For persistent changes
append a migration in `memory.rs`. Memories include hunting results,
promotion status and the last contents seen in the depot.

## Checking a profile

Use local settings, accounts and a private copy of the data. The following
commands read files without logging in.

- `otbot check` checks settings, data, behaviour, accounts and home towns.
- `otbot knowledge` lists places, spots, passages, spells and hunting prospects.
- `otbot dangers [LEVEL]` estimates which grounds suit each fighting style.
- `otbot hunts` ranks up to five reachable grounds per city and vocation
  at levels 20, 40, 60, 80, 100 and 150. It assumes a solo hunter with
  2,000 gold, middling courage and greed, no past hunts and no competition.

The displayed distance is the larger map-axis difference. Worth includes
the estimated round trip and a penalty for changing floors. Experience
and gold per minute cover time hunting, before costs. Each kill takes at
least one turn plus three seconds to loot and move on. Supply includes
both the starting monsters and expected returns while spawn tiles are
out of sight. A missing return time defaults to a minute before scaling
by `fights.respawn_rate`.

In play, groups use the lowest level, smallest maximum health and least
courage in the group. A ready melee leader and healer can make a harder
ground suitable.
The leader considers companions' recent escapes and places they avoid.
On the mainland, [hunt.memory](../behavior/hunting.toml) adjusts scores
by earnings and recent prey. A death or flight for life can delay a return.
Recent prey fades as other trips replace it and clears on restart. See
[story text](api.md#get-v1events) for how a choice is reported.

Follow the [round rules](../AGENTS.md) on a copy before deployment.
