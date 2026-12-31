# OpenTibia Player AI

Bots that hunt, trade, talk and make friends on an Open Tibia server.
Use them only with the owner's permission. They use the game connection,
the server's data files and optional local pages for load and player activity.
They need no internet access or AI service.

For the installed service, see [Running the bots](docs/DEPLOY.md).

## What players see

- Bots hunt alone or in groups of up to four. A knight can lead and draw
  monsters off a mage. Ranged fighters step back. A druid can heal a companion
  while saving mana for itself. Between fights, followers within four tiles
  of their bot leader on the same floor can stop for their share of the loot.
  During combat or farther behind, they take only what they can reach.
- On the mainland, bots remember good earnings and places where they died or
  fled for their lives. The leader considers places companions want to avoid.
  A bot can also change grounds when it tires of the same prey.
- Bots eat, buy supplies and use spells and runes. In danger they can drink
  while a healing spell is cooling down. They may flee or die.
- They bank gold and sail for better gear. Where the server offers promotion,
  they save for it and visit a ruler. On Canary they can store hard-to-find
  items in the depot and fetch equipment when they can use it.
- Bots speak some English and Spanish. On Canary they can answer questions
  in World Chat from level 2 and share news of their hunts, finds and mishaps.
  Ask one nearby to hunt with you and it may come along.
- Bots leave you the monsters they recognise as yours. Ask them to leave a
  hunting place and each takes a moment to decide. A brave bot may stay.
  On the beginners' island they give way even without being asked if you
  stay nearby. Asking never starts a fight.

The example uses `on_real_players = "defend"`. A clearly stronger bot warns
an attacker and usually fights back if the blows continue. A bot in trouble
can call for help. Up to three friends or hunting companions may join
against that attacker alone. See
[player settings](docs/SECURITY.md#players-in-the-game) for the other choices.
Theft is a separate switch. A bot can still search an abandoned monster
it never saw die.

## Try it from a checkout

Use Rust on Linux. Keep `behavior/` with the matching program.

```sh
cargo build --release --locked
cp -n config.example.toml config.toml
```

In this checkout, use `./target/release/otbot` wherever the guides say `otbot`.
Set `profile`, `game_port`, `world` and `data_dir` in `config.toml`.
[The example](config.example.toml) uses `canary-860` and enables the
[local dashboard API](docs/api.md) on port 7393. Set `enabled = false` under
`[api]` if unused. Keep one `[[bot]]` per character and set `bots.play`.

Keep `accounts.toml` beside the settings, mode 600. Use a section like
`[account."Character"]` with quoted `login` and `password` values. One missing
account for an enabled character prevents the whole group from starting.

For [bulk setup](docs/DEPLOY.md#accounts), run `./target/release/otbot accounts list`.
It lists characters missing from the local accounts file. Each mainland
character on the list needs a `home` and `vocation`, even if disabled.
Check the server for existing characters first. Keep the server tool's JSON
private and outside the checkout. `./target/release/otbot accounts take FILE`
adds missing accounts without replacing existing ones. Use `-` for standard input.

```sh
./target/release/otbot check       # read settings, accounts and game files offline
./target/release/otbot start       # or start --detach for the background
./target/release/otbot status      # in another terminal
./target/release/otbot online 3    # change the target for this run
./target/release/otbot story       # recent diary entries
./target/release/otbot dangers 20  # hunting grounds around level 20
./target/release/otbot hunts       # estimates by city, level and vocation
./target/release/otbot stop
```

Each start uses `bots.play` unless you give `start N`. While running,
`online N` also picks up new enabled names within the running `max_online`.
When stopped, `online` shows the configured number. Use `reload` for behaviour
files. Restart for settings, changes to existing bots, the home region or
updated ground prices after changing `pack.loot.worth`.

`stop` allows three minutes by default to reach safety. `stop --now`, Ctrl-C
and SIGTERM skip that walk. Check for unconfirmed logouts. Characters may
still be in the game. Keep the [daily report](docs/DEPLOY.md#reports) private.

## Working on the bots

`behavior/*.toml` defines goals, plans, dialogue and many settings.
[The brain](crates/ot-bot/src/brain/) implements the decisions and actions.
GitHub runs `tools/test.sh` with Bash and jq for workspace and doc tests.

- [Working rules](AGENTS.md) and [current status](docs/STATUS.md)
- [Adding a version or server](docs/adding-a-version.md)
- [Security](docs/SECURITY.md)
- [Recordings](docs/learning-format.md)
- [Libraries and licences](docs/THIRD_PARTY.md)
