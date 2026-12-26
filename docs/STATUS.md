# Status

**What comes next is in the GitHub issues.** Issue #75, "Order of work", is pinned: it
lists the jobs in order. Take the first open one, close it with a short result, read the
list again. Ideas for later are in #74.

## Where things stand (26 December 2026)

- **The bots may play again** (the owner, 26 December); the session that leads this project
  decides when, how many and how long. #75 says what it tells the others first. All were
  offline since 02:39 UTC that day. After the clean-up, 3 bots are to stay online.
- **Under way: braver hunts (#94).** The plan and its steps are in the issue. Done so far:
  the danger map (`crates/ot-bot/src/danger.rs`, `otbot dangers`), and that bots choose
  by it: level and courage (`[hunt.courage]`), up to 250 tiles and five floors away. Its
  levels are estimates until they are compared with real fights. Bots spread out
  over the places, and hunt on where a real player is, but leave that player's monsters and
  loot alone.
- Everything before that is merged. What is owed besides is the
  eight-hour proof with 15 bots (#72), which has not been done in full, one restart of the
  server with bots online (#68), and then the clean-up (#73).
- The bots live on the owner's Canary server, 20 of them, under real names, in nine cities,
  and take boats between them. The older shared 8.60 server is parked; its profile
  (`tfs-860`) and its tests stay.
- One settings file, `config.toml`; accounts in the private `accounts.toml`; see
  [DEPLOY.md](DEPLOY.md) for running them as a service, and the [README](../README.md)
  for trying things out.
- While nobody plays, only as many bots are online as the work needs.

| Milestone | State |
|---|---|
| 1 to 4: log in, live in town, hunt, go along with a player | done |
| 5: a long life | built; closed by the eight-hour proof (#72, #16) |
| 6: relationships | done: friends, partners, rivals, help and gifts |
| 7: talking without an AI model | done: short answers and small talk about what really happened, in English and Spanish (`behavior/talk.toml`) |
| 8: ready to learn from a player | the format, a recorder for the bots and `otbot learn` are done ([learning-format.md](learning-format.md)); nothing acts on them yet |

To be decided with the owner: an alert when the bots are in trouble (#95).

## The long runs so far

| Run | How long with 15 bots | What came of it |
|---|---|---|
| 1 | about 3 hours at the end; before that the load brake let only a few play | found #90: a bot that is hurt, hungry and penniless never recovers. Fixed |
| 2 | about 40 minutes | ended to put in the fix for #92: a bot that stands idle is thrown out by the server. Fixed |
| 3 | 3 hours, then stopped by the owner's wish | no fault: no deaths, no kicks, nobody stuck |

In all three the program's memory stayed flat (at most 383 MB). In the third the server
answered in 2.5 ms (median) and 5.1 ms at worst.

## What is not perfect

- Eight hours in one go are not proven, nor 15 bots coming back from a server restart.
  Three bots did come back from one, after 79 to 108 seconds.
- Nobody is told when the bots are in trouble: somebody has to look at `otbot status`.
- As a service: the protections of the systemd unit and the start after a reboot are untested.
- Seen only in tests, not in the game: a potion for a hurt friend, and a stop in the middle
  of a fight that does not end.
- The load brake is careful, and also reacts to other programs on the machine: then few bots play.
- Bots can stay on monsters far below their level (#94).
- Somebody idle in the only doorway can shut a bot in for half an hour (#74).
- A hurt, penniless bot without mana potions needs another bot to come by with food.

## Good to know

- Everything special about one server or version is in its profile
  (`crates/ot-bot/src/profile.rs`); `crates/ot-bot/tests/neutral.rs` watches that and is
  never weakened. [adding-a-version.md](adding-a-version.md) says how to add one.
- The owner's server plays faster than Tibia (attacks, walking, damage to monsters; its own
  `pace.lua`). What the bots must know of that is under `CANARY_860` in the profile: when the
  pace changes much, change it there too.
- What bots do and when is in `behavior/*.toml`; the pieces they name are Rust.
- `memory.sqlite` changes only by adding a migration at the end of the list.
- Stopping bots in the middle of a fight leaves their characters in the game for
  minutes. `otbot stop` therefore lets them finish first.
- The server throws out whoever has not walked, turned or spoken for about 16 minutes. The
  bots look another way after ten.
- New keys in `behavior/*.toml` and the program belong together: an older program refuses
  keys it does not know. Copy `behavior/` along with every new build.
- Against real players the bots only defend themselves (`on_real_players = "defend"`).
  "full" needs the owner's word.
- The repository is public: no passwords, private paths, game files, recordings or
  databases. CI looks for them.
- Why things are the way they are: [NOTES.md](NOTES.md).
