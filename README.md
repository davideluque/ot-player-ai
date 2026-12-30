# OpenTibia Player AI

Bots that play on an Open Tibia server like people. They hunt, trade, chat,
make friends and go home to sleep.

**Use them only with the server owner's permission.** They use one game
address and can ask local HTTP pages about server health and player activity.
They need no internet or AI service.

To run them beside your server, follow the [installation guide](docs/DEPLOY.md).

## What they do

- Hunt alone or in groups of two to four, in places that fit their level and
  courage. They heal, run from danger and sometimes die.
- On the mainland each bot remembers where it earned good experience and gold.
  After dying or running for its life it waits a few levels before going back.
  With no other choice it tries the place where that happened longest ago.
  The log and [story](docs/api.md) say when a bot changes prey because it
  has tired of a monster or picks the ground that pays best for the walk.
- Live in towns, visit shops, the bank and the depot, and take boats to other cities.
- Remember who helped, attacked or hunted with them, even after a restart.
- Talk a little English and Spanish. Ask one to come hunting and it may say yes.
- Hunt beside you. Ask "can you leave please?" and each one decides for itself:
  careful ones go, brave ones may stay. Asking never starts a fight.

By default bots only defend themselves against real players
(`on_real_players = "defend"`). They leave your kills alone when they recognise
them, but may loot an abandoned monster they never saw die. Turning on
`steal_from_real_players` lets thieves take from your kills. It also lets
ordinary hunters search the abandoned bodies of fallen players.

## Try it

You need [Rust](https://rustup.rs), the server's data files and characters
with accounts on that server. Start in a fresh checkout.

```sh
cargo build --release
cp -n config.example.toml config.toml
```

Set `profile`, `game_port`, `world` and `data_dir` in `config.toml`.
Keep one `[[bot]]` per character. [The example](config.example.toml)
enables the [dashboard API](docs/api.md) on port 7393 without a password.
Set `enabled = false` under `[api]` if you don't need it.

Keep `accounts.toml` beside `config.toml`, mode 600. Give each character a
section `[account."Character"]` with its name in the heading and quoted
`login` and `password` values.

For bulk setup, `otbot accounts list` writes a list for your
[server's tool](docs/DEPLOY.md#accounts). All characters except beginners need
a `home` and `vocation`, even disabled ones. Keep the password JSON outside the
repository. `otbot accounts take FILE` needs every enabled character and
refuses an existing accounts file.

```sh
./target/release/otbot check       # read settings and game files without connecting
./target/release/otbot start       # log in one by one, or use start --detach
./target/release/otbot status      # in another terminal
./target/release/otbot online 3    # change the number while they run
./target/release/otbot story       # what they have lived through
./target/release/otbot dangers 20  # hunting places for about level 20
./target/release/otbot hunts       # best five from each city by level and vocation, exp and gold per minute
./target/release/otbot stop
```

`stop` gives the bots three minutes by default to reach safety and reports
unconfirmed logouts. `stop --now`, Ctrl-C and SIGTERM skip the walk to safety.
Characters may stay in the game after the program exits.

Each `otbot start` uses `bots.play` from the config file. `otbot start N`
chooses a number for one run, including with `--detach`. When the program
is stopped, `otbot online` shows the configured number.

Add later characters and their accounts by hand. While the program runs,
`otbot online N` picks up only new names and changes the number for this run,
up to `max_online`. `otbot reload` rereads behaviour files.
Restart for changes to `[home]`, general settings or existing characters.
After changing `pack.loot.worth`, restart to update the expected loot from
each hunting ground.

## Working on the bots

`behavior/*.toml` defines goals, plans, dialogue and many settings. Rust
supplies the actions and further limits. With Bash and `jq`, `tools/test.sh`
runs the workspace tests and doc tests in parallel, without a game server.

- [Working rules and code layout](AGENTS.md)
- [What has been tried and what still goes wrong](docs/STATUS.md)
- [Adding a version or server](docs/adding-a-version.md)
- [Security](docs/SECURITY.md)
- [Recordings](docs/learning-format.md)
- [Libraries and licences](docs/THIRD_PARTY.md)
