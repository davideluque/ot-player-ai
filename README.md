# OpenTibia Player AI

Bots that play on an Open Tibia server like people. They log in as players do, hunt, trade, chat, make friends and go home to sleep, so that the world feels alive.

**Only for servers whose owner wants them.** The bots connect to the one address in the settings file, which is `127.0.0.1` unless you change it. Do not point them at a server you do not run or have no permission to use.

There is no AI model in them. Small rule systems drive them, like the characters of an open-world game, and they need no internet.

## What they do

- **Hunt** in places that fit their level and courage, alone or in groups of two to four. They heal, run when it gets dangerous, take the loot, and sometimes die.
- **Live in a town:** shops, the bank, the depot, a place to stand about, their own hours for sleep, and boats to other cities.
- **Know each other and you:** who helped, who attacked, who hunted along. It lasts over a restart.
- **Talk** a little, in English and Spanish. Ask one to come hunting and it may say yes.
- **Hunt beside you.** They stay when you come, leave you your monsters and your loot, and go when you ask: "can you leave please?" In a fight with real players they only defend themselves, and the few thieves among them take nothing from what a real player killed, unless the owner of the server sets it otherwise (`on_real_players` and `steal_from_real_players` in `config.toml`).

## Try it

You need [Rust](https://rustup.rs), a server of your own with its data files, and accounts with characters on it.

```sh
cargo build --release
cp config.example.toml config.toml     # the one settings file: the server, how many play, who they are
```

Open `config.toml` and set at least `profile`, `game_port` and `data_dir`, the folder with your server's data files: even `check` reads them. Give the `[[bot]]` entries the names of characters you have, and delete the others.

The accounts go into `accounts.toml` beside it: `[account."Name"]` with `login` and `password`. Git ignores both files. For many characters at once, `otbot accounts list` writes the list of them for a tool of your server, and `otbot accounts take FILE` reads what that tool made (JSON).

```sh
./target/release/otbot check     # are the settings right? connects to nothing
./target/release/otbot start     # log the bots in, one at a time, and keep running
./target/release/otbot status    # what each bot is doing and why (in another window)
./target/release/otbot online 8  # so many may play from now on, no restart needed
./target/release/otbot reload    # read behavior/*.toml again
./target/release/otbot story     # what they have lived through; with a name, that one's life
./target/release/otbot dangers 20 # hunting places for about level 20, and the level each needs
./target/release/otbot stop      # everybody goes somewhere safe and logs out, some minutes
```

`start --detach` runs in the background. `stop --now` logs them out where they stand; one in a fight stays in the game until the fight is over. Ctrl-C and `kill` do the same as `stop --now`, so better use `stop`.

More bots than are in the settings? For each new one make an account with a character on your server, add a `[[bot]]` entry and its account, and run `otbot online N` again, no restart needed. Only for more than `max_online` raise that number and restart.

**To run them for good beside your server, as a service: [docs/DEPLOY.md](docs/DEPLOY.md).**

## How it is built

What the bots do is written in `behavior/*.toml`: goals, plans, lines and every number. The pieces these files name are Rust.

| Crate | What it is |
|---|---|
| `crates/ot-game` | the game in neutral words, the same for every version |
| `crates/ot-protocol` | the 8.60 wire: login and packets |
| `crates/ot-data` | reads a server's data files: map, items, monsters, shops |
| `crates/ot-bot` | the `otbot` program |
| `crates/ot-sim` | a tiny game server for the tests |

`cargo test --workspace` runs everything against that tiny server; no game server is needed.

| To know more | |
|---|---|
| [AGENTS.md](AGENTS.md) | working on the code: rules, commands, traps |
| [docs/STATUS.md](docs/STATUS.md) | where things stand and what comes next |
| [docs/adding-a-version.md](docs/adding-a-version.md) | another version of the game, or another server |
| [docs/api.md](docs/api.md) | the read-only HTTP API for a dashboard on the same machine |
| [docs/learning-format.md](docs/learning-format.md) | recordings of how somebody plays |
| [docs/THIRD_PARTY.md](docs/THIRD_PARTY.md) | libraries, licenses, and what the code follows closely |
