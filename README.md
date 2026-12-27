# OpenTibia Player AI

Simulated players for Open Tibia servers. They log in like real players, then walk, hunt, trade and chat, so the world feels alive.

**Only for servers whose owner wants them.** The bots connect to the one address in the config file, which is `127.0.0.1` unless you change it. Do not point them at a server you do not run or have no permission to use.

No generative AI is involved: the bots are driven by small rule systems, like the characters of an open-world game.

## Design

A separate Rust program. Each bot logs in over the real 8.60 game protocol, exactly like a player. Nothing changes inside the game server.

Three layers:

1. **Core (Rust)**: connection, protocol, what the bot sees, pathfinding, many bots in one process.
2. **Behavior (Rust pieces, combined in data files)**: every piece of logic (an input to a score, a condition, an action, a place) is a small named piece of Rust. What the bots actually do is written in TOML files under `behavior/` that only name those pieces: goals, plans, lines, and every number. The files are checked completely at startup and can be reloaded while the bots run (`otbot reload`), so tuning needs no rebuild. They are data, not a programming language: when a plan needs real logic, that is a new Rust piece. The catalog of pieces (`crates/ot-bot/src/brain/pieces.rs`) is the one boundary a scripting language would plug into if other people want to write behaviors later.
3. **Chat model (later, optional)**: an AI model for conversation only. Not built; the reactions system is where it would plug in.

Crates:

| Crate | What it is |
|---|---|
| `crates/ot-game` | The game in neutral words, the same for every version: positions, items, creatures, `Report` (what a server reports), `Deed` (what a player does), and the interfaces a version fills in (`Wire`, `Rules`). No number of any wire. |
| `crates/ot-protocol` | The 8.60 wire behind that interface: framing, XTEA, RSA, login and game packets. No I/O, no game logic, so a Rust server can reuse it. |
| `crates/ot-data` | The picture of a server's data (items, map, spawns, monsters, NPCs, spells) and, behind one interface, the reader of The Forgotten Server's files. |
| `crates/ot-bot` | The `otbot` program: the bot engine and the command line. Only its `profile.rs` knows versions and servers by name. |
| `crates/ot-sim` | A tiny 8.60 game server for tests: enough to log in, walk, talk, be teleported and log out. |

A read-only HTTP API tells a dashboard on the same machine what the bots do and see: [docs/api.md](docs/api.md). `otbot fake` serves it with invented bots, without a game.

The bots are not tied to one version of the game or to one server: `profile` in `config.toml` chooses the wire, the reader of the data files and the rules. [docs/adding-a-version.md](docs/adding-a-version.md) says how to add one; `messages/` holds example messages as plain JSON that any program speaking the same version can test against.

How somebody plays can be recorded and turned into habits and routes: [docs/learning-format.md](docs/learning-format.md) describes the format, which holds no names of players, nothing anybody said and no accounts. The bots can record themselves (off by default); nothing they do depends on it.

### How a bot thinks

Small independent systems. They talk only through the bot's memory and events, so each one can be tested, switched off or replaced alone.

| System | Job | Where |
|---|---|---|
| Senses | Turn server packets into memory: my state, who and what I see, recent events ("attacked by X"). A bot knows only what a player could see. | Rust |
| Knowledge | Worked out from the server's own files when the program starts: where one can walk, routes across the map, and the places of a town with spots to stand on (temple, depot booths, shops, bank). Later also monsters, loot, spells and prices. Never written by hand, never in git. | Rust, `otbot knowledge` |
| Manners | The things a person does without thinking: step aside for someone walking at you, never loiter in a doorway or a narrow passage, do not stand on a spot another bot has taken. | Rust |
| Needs | Score the possible goals (survive, hunt, sell, restock, rest, socialize, explore) and pick the best, without flip-flopping. | Rust; goals and their numbers in `behavior/*.toml` |
| Plans | Each goal runs as a behavior tree of small, reusable, interruptible steps. | Rust; plans in `behavior/*.toml` |
| Reflexes | Heal, flee, fight back. Fast, separate, and able to interrupt any plan. | Rust; thresholds in `behavior/*.toml` |
| Personality | A few numbers per bot (brave, greedy, social, lazy, patient) that shift the scores, plus its own routine and human delays. | `config.toml` |
| Reactions | Short lines and actions triggered by events (greeting, level up, near death), with cooldowns. | Rust; lines and cooldowns in `behavior/*.toml` |
| Temperament | The good and the bad sides of players. Each bot has one, drawn from its name: most are friendly or mind their own business, some push in on others' hunting, a few steal from others' kills, and a rare one picks fights. A bot remembers who helped it and who hurt it. | Rust; the chances and the switch in `behavior/temperament.toml` |
| Relations | From what somebody did and how often they hunted together follows what the bot calls them: friend, regular hunting partner, rival or enemy. Partners are asked along first, a friend in danger is helped from town as well, friends hand each other food, potions or arrows, and a bot keeps away from a rival (it never attacks one for it). | Rust; the lines and chances in `behavior/relations.toml` |
| Company | Asked in chat (English or Spanish) or with a party invitation, a bot goes along with a player: follows, also on stairs, fights beside them, waits when told to, leaves politely. It may say no. | Rust; words, lines and chances in `behavior/company.toml` |
| Hunting together | Two to four bots that get on with each other meet at the depot, form a party, hunt, take turns with the bodies and walk home together. | Rust; the `gather` step in `behavior/hunting.toml` |
| Looks | Each bot chooses a style and four colours from what the server says its character may wear, keeps them across restarts, and changes them once in some weeks. | Rust; how often in `behavior/town.toml`; the choice in `wardrobe.txt` in the running folder |
| Rhythm | A day is a few long things: a long hunt far from town, a long stand at a depot, the temple or another place people stand at (each bot has its favourites and avoids the crowd), a walk to a shop or the bank only when there is a reason, and after some hours a break offline. The times differ by personality. | Rust; times in `behavior/town.toml` and `behavior/hunting.toml` |
| Finds | Something worth having that lies on the floor (what the bot would take from a body: gold, food, anything a shop pays well for) is picked up when it is a few steps away, out hunting or standing about. Not what the map put there, not from under anybody's feet, and for ten minutes not what was first seen with a real player around: that may be theirs. | Rust; what is worth having under `[pack.loot]` in `behavior/hunting.toml` |

`otbot status` shows, for each bot, its current goal, every goal's score with each factor, the reason it won and the plan step it is on. `otbot status --watch` keeps it on screen.

## Milestones

1. One bot logs in, stays online, walks, says something and logs out cleanly.
2. Five bots with their own names and vocations live in town: they walk between the depot, the shops and the temple, pause, look around and greet players nearby, without spamming, blocking doors or standing in a player's way.
3. Hunting: leave town, fight easy monsters, loot, heal, flee when hurt, come back and sell.
4. A bot joins a player who asks in chat, follows and helps in fights.
5. A long life: bots play for days, grow, earn, die and recover, each with its own hours; everything survives a restart.
6. Relationships: friends, rivals, hunting partners, parties, trades, grudges.
7. Talking without an AI model: short fitting lines in English and Spanish, and simple requests understood.
8. Ready to learn from a player: a recording format and a reader that turns recordings into habits and routes.

Milestones 5 to 8, their limits and the plan for the bots' long-term memory are in [docs/ROADMAP.md](docs/ROADMAP.md).

Each system grows only as far as the current milestone needs. Progress is tracked in [docs/STATUS.md](docs/STATUS.md).

The libraries used, and what follows the game client and server closely, are listed with their licenses in [docs/THIRD_PARTY.md](docs/THIRD_PARTY.md).

## Running

Requirements: Rust (via [rustup](https://rustup.rs)).

```sh
cargo build --release
cp config.example.toml config.toml     # the one settings file: the server, how many play, who they are
```

**To run them beside your server for good, as a service of their own user, follow [docs/DEPLOY.md](docs/DEPLOY.md).** What follows is for trying things out.

Accounts and passwords are in `accounts.toml`, a private file beside it: `[account."Name"]` with `login` and `password`. Git ignores both files. Create the accounts and characters on your server first, with whatever tool your server offers: `otbot accounts list` writes the list of them, and `otbot accounts take FILE` reads what such a tool made (JSON).

```sh
./target/release/otbot start     # log the bots in, one at a time, and keep running
./target/release/otbot start 15  # fifteen of them at once
./target/release/otbot status    # what each bot is doing and why
./target/release/otbot online    # how many bots may be online, and how many are
./target/release/otbot online 8  # change that number: no restart needed
./target/release/otbot stop      # everybody goes somewhere safe and logs out, then it exits
./target/release/otbot reload    # re-read behavior/*.toml without stopping
./target/release/otbot check     # check config and behavior files without connecting
./target/release/otbot knowledge # the places the bots know on this server's map
./target/release/otbot dangers 20 # hunting places for about level 20: monsters, level needed, way there
./target/release/otbot story     # what the bots have lived through lately; with a name, that one's life
./target/release/otbot learn var/recordings/*.jsonl  # habits and routes, from recordings of how somebody plays
```

`otbot status` also shows, for each bot, how its time since the start was divided between hunting, standing idle, shops and bank, walking and being offline, and how many plans it carried through, ran away from, or dropped for something else.

`start` stays in the foreground; add `--detach` to run it in the background. `otbot stop` gives everybody a few minutes to finish (`stop_minutes`); `otbot stop --now`, Ctrl-C and a `kill` log them out where they are. `otbot stop` names any bot whose logout the server did not confirm.

### How many bots are online

`otbot online` shows how many bots may be in the game at once and how many are. `otbot online 8` changes the number:

- It works while the bots are running, and it is remembered for the next start (in `online.txt` in the runtime folder). It also works while the program is stopped.
- Bots come and go one at a time, the way players do. A bot that has to leave finishes what it is doing first: a hunter walks home and sells its loot, a bot in town logs off after a moment. Nobody logs off in the middle of a fight. Lowering the number therefore takes a few minutes.
- With more bots in the settings than may be online, they take turns: when one logs off for a break or goes to bed, another that was waiting comes in. With nobody waiting they stay up, and those who are away come back, so that you get the number you asked for. Only the hours you give a bot yourself (`plays`) are always kept.
- `max_online` in `config.toml` is the ceiling. A higher number is refused; to allow more, raise `max_online` and restart.
- If you ask for more than there are bots, the command says so. For each new bot, create an account with a character on your server, add a `[[bot]]` entry to `config.toml` and its account to `accounts.toml`, and run `otbot online N` again. New entries are picked up without a restart.

## Rules the program keeps

- It connects only to the `host` in `config.toml`, default `127.0.0.1`.
- It logs bots in slowly, one at a time, and never more than `max_online` in `config.toml` (default 20; 10 play unless you say otherwise).
- People come first: when the machine or the server is slow for some minutes, fewer bots play, until it is quiet again (`[limits]`).
- When the server announces a restart they log out, and come back one at a time.
- One switch, off as shipped, is about where people play (`[life_around_players]`): near their city, a bot of about their level that is resting there comes back a little sooner. For that the program reads the server's page of who is online, on the same machine. Nothing of that page goes into a log or a file, and the bots themselves are not told.
- It never writes to the server's files or database. It only reads the data folder you point it at.
- Bots do not begin a fight with a real player unless you say so. What they may do is one switch, `on_real_players` in `config.toml`: `"off"` (never strike at one), `"defend"` (strike back at one who attacks, only while they do) or `"full"` (treat them as bots treat each other, which does let them begin). Among themselves they do fight now and then. The server's own PvP rules apply to them as to anybody.
- Bots do not take from what a real player killed, unless you say so with `steal_from_real_players = true`. Then the few thieves among them do, one body and seldom.
- Game files, maps, account names and passwords stay out of git.

## Development

```sh
cargo test          # everything runs against a simulated server; no game server needed
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```
