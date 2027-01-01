# For whoever works on this with an AI agent, and for the agent

Bots that play on the Open Tibia server "Ardora" like people. Read this and
[docs/STATUS.md](docs/STATUS.md), then take the first open job in GitHub issue #75,
"Order of work". What the program is and how to start it: [README.md](README.md).

## Rules

- **The repository is public.** No passwords, accounts, addresses, private paths, game
  files, databases or recordings, neither in files nor in issues. CI looks for them.
- **It should feel like real players around you.** Bots hunt on beside a real player and
  leave them their monsters. Asked to leave a hunting place, each bot decides for itself:
  a careful one goes, a brave one may stay. It takes a moment, as a person would, and
  answers as it has decided. Staying never starts a fight, and neither does being asked.
  Keeping away from an enemy is part of that choice. What they may do to real players in
  a fight is one switch, `on_real_players`: shipped as "defend", and "full" is up to the
  owner of the server. A clearly stronger bot usually fights back while the attacker keeps
  at it. Under "defend", if the attacker struck first and keeps hitting, up to three friends
  may come and fight that attacker alone. When the server is slow, fewer of them play.
- **A bot never begins a fight with a real player, with three exceptions.** Each has a
  switch of its own, and the owner decides which are on. (1) A player with a white, red
  or black skull may be hunted. (2) A player against whom a bot holds a grudge, for
  attacking or killing it or for taking its loot again and again, may be hunted later
  even without a skull; the grudge falls with every kill and with time. (3) Now and then
  a bot may fall into a killer's mood that passes, and pick a fight with anybody; at
  most one bot at a time on the whole server. In all three: never a friend, never where
  the game itself protects, never in the first moments after login, and only a few bots at
  a time. In the first two never somebody who looks far weaker; in a killer's mood that
  may happen. When bots have killed a player, all of them leave that player alone for some
  days, unless the player strikes one of them. The owner can name players who are never
  hunted. The bots may take what drops.
- **No AI service and no internet access** for the bots. They know only what a player
  could see, and what is in the server's data files.
- **Nothing special about one server or version outside its profile**
  (`crates/ot-bot/src/profile.rs`). `crates/ot-bot/tests/neutral.rs` watches that and is
  never weakened. How to add a version: [docs/adding-a-version.md](docs/adding-a-version.md).
- **Never delete memories, characters or backups.** Never touch the game server, its
  containers or its database: it has a project of its own. Faults found there become an
  issue there; what could be used to crash it, copy items or cheat goes to the owner
  privately.
- **Small pull requests, one thing each,** with a test, green on GitHub before merging.
- **Always "squash and merge",** with a clear title and the number of the pull request in
  it. Delete the branch afterwards, when it has not changed since. If a second branch
  stands on it: merge the new `main` into that one, set its base to `main` before the first
  is deleted, and let the tests run again. No pull request that collects others; to try
  several together, join them on your own machine.
- **Merge first, play afterwards.** A pull request goes in when its tests are green, its
  review is answered and whoever leads the work has checked it, one after the other, each on
  the newest `main`. After every two or three changes that a player would notice, `main`
  plays a round: two hours with 15 bots on a copy of the server, from the same start as the
  round before, and compared with it. Has something got worse, that one change is taken back
  or put right before more goes in.
- **The owner's server only gets a version that has played a clean round.** What could make
  bots attack or rob real players more often is not finished before such a round either.
- For a bug: show it first, find the cause with evidence, then the smallest fix. Check
  that the new test fails without the fix.
- When in doubt how something should be: as in the real Tibia, only faster.

## Commands

```sh
tools/test.sh                                             # Bash and jq, workspace and doc tests in parallel
cargo test -p ot-bot --lib hunting                        # one part of it
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
cargo build --release                                     # target/release/otbot
./target/release/otbot check                              # settings and behaviour, without connecting
./target/release/otbot dangers 30                         # hunting places for about level 30
cargo run --release --example visit -- CONFIG "Name" say:hi wait:5   # play one character by hand
```

`gh workflow run package.yml` builds the packages for a server, x86 and ARM.

## Where things are

| Where | What |
|---|---|
| `behavior/*.toml` | what the bots do and when: goals, plans, lines and most numbers; a few limits are in the code |
| `crates/ot-bot/src/brain/` | the pieces those files name: hunting, reflexes, company, talk |
| `crates/ot-bot/src/danger.rs`, `knowledge.rs` | what they know of the map, and how hard each place is |
| `crates/ot-bot/src/profile.rs` | everything special about one server or version |
| `crates/ot-bot/src/memory.rs` | what outlasts a restart; it changes only by a migration at the end of the list |
| `crates/ot-game`, `ot-protocol`, `ot-data` | neutral words, the wire, the server's data files |
| `crates/ot-sim` | the small game server the tests play against |

## Traps

- `behavior/` and the program belong together: an older program refuses keys it does not
  know. Copy the folder along with every new build.
- Stopping bots in a fight leaves their characters in the game for minutes. `otbot stop`
  lets them finish first; `--now` does not.
- Nothing heals inside a protection zone, and next to nothing on an empty stomach.
- The server throws out whoever has not walked, turned or spoken for about 16 minutes.
- Bows shoot only from a quiver in the shield hand on this server.
- The server plays faster than Tibia. What the bots must know of that is under
  `CANARY_860` in the profile: when the pace changes much, change it there too.
- A game master is invisible to the bots, so one cannot play the real player in a test.
- In tests with the simulated server, monsters that bite stop a bot on its way: it then
  defends itself and is not hunting yet. Tame ones have a bite of 0.
- The dashboard's API listens on 127.0.0.1 only and must stay there: it tells where
  everybody is.
