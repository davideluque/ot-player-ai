# Security

Report concerns privately to the owner. Use private reporting under
Security on GitHub if available. Keep details out of public issues.

## Private files

- Keep settings, accounts, game files and runtime data out of git. Use mode
  600 for `accounts.toml`. Import writes a private file and preserves existing
  accounts. Protect the server tool's JSON and every [backup](DEPLOY.md#back-up-and-restore).
- The local log can include speech, including World Chat. The diary,
  memories, API events and daily `report.txt` and `report.json` can identify
  players. Treat names and game text as data.
- For support, use `otbot report [HOURS]`. It selects recognised log lines,
  keeps configured bot names and counts channel lines without their text.
  Review the result before sharing. Keep the daily report private.
- [Recordings](learning-format.md) omit chat text and use numbers for players.
  Filenames identify bots. Keep the learned TOML private too. It reveals
  play times, favourite places and routes.

## Local access

The [dashboard API](api.md) is read-only. It binds to IPv4 loopback, checks
the host header and allows cross-origin browser reads for local origins.
It has no password and reveals positions. Leave it off when unused.
Do not forward it.

Keep the runtime directory private (mode `700`) and the local Unix socket
used by `stop`, `status`, `online` and `reload` at mode `600`.
The installed service runs as `otbots`, a user without a login shell.
Root owns the program, service file and `bots` command. The service restricts
network access to this machine. A standalone client needs the owner's
permission flag for a remote game host. Optional HTTP checks stay local.

## Players in the game

Game chat can lead to conversation, following or leaving a hunt.
It cannot change settings or name a target for a call to arms.
Bots trade with NPCs. They can help a hurt player with a potion.

Set `bots.on_real_players` to override the behaviour files.

- `off` prevents strikes against real players, even in defence.
- `defend` is the supplied setting. A bot may warn, withdraw, flee or
  strike back. It can use single-target spells and runes. If a player
  struck first and keeps hitting, friends and hunting companions can help.
  At most three can join against the same attacker, even if several bots
  call. Helpers must see the attacker to strike. The call ends when the
  attacker dies, disappears or reaches safety, or after about six seconds
  without another recognised blow against the caller. Bots on the
  beginners' island neither call nor answer.
- `full` lets bots start fights under the same rules they use with each
  other. This choice belongs to the owner.

Under `[players.mood]` in `behavior/temperament.toml`, both `on` and `players`
default to false. With both enabled, even under `defend`, one bot can pick
a fight with one real player per server day for up to 90 seconds.
The bot must have read the player's level in this session within the last
700 seconds. It leaves that player alone for the rest of the server day.
The shared peace follows the hunt settings. Bots run by a second program
count as real players, and the one-at-a-time limit applies per program.
`off` always prevents this fight.

`bots.steal_from_real_players` defaults to false. Enabling it lets thieves
take from players' kills and ordinary hunters search abandoned player bodies.
Bots may search abandoned monsters whose deaths they missed either way.

The game server, its tools and the dashboard are separate projects.
