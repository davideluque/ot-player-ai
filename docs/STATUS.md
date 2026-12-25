# Status

**What comes next is in the GitHub issues.** Issue #75, "Order of work", is pinned: it
lists the jobs in order. Take the first open one, close it with a short result, read the
list again. Ideas for later are in #74.

## Where things stand

- The bots live on the owner's Canary server, under real names, in nine cities, and take
  boats between them. The older shared 8.60 server is parked; its profile (`tfs-860`) and
  its tests stay.
- One settings file, `config.toml`; accounts in the private `accounts.toml`; see
  [DEPLOY.md](DEPLOY.md) for running them as a service, and the [README](../README.md)
  for trying things out.
- While nobody plays, only as many bots are online as the work needs.

| Milestone | State |
|---|---|
| 1 to 4: log in, live in town, hunt, go along with a player | done |
| 5: a long life | memory, diary, own hours, saving, travel are done; #16 |
| 6: relationships | friends, partners, rivals, help and gifts are built; #17 says what is still to be seen live |
| 7: talking without an AI model | short answers and small talk about what really happened, in English and Spanish (`behavior/talk.toml`) |
| 8: ready to learn from a player | the format, a recorder for the bots and `otbot learn` are done ([learning-format.md](learning-format.md)); nothing acts on them yet |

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
- The repository is public: no passwords, private paths, game files, recordings or
  databases. CI looks for them.
- Why things are the way they are: [NOTES.md](NOTES.md).
