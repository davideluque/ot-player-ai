# Security

How the bots are protected: their secrets, the doors of the program, and what
players in the game can make them do.

Found something? Please don't open an issue. Use "Report a vulnerability" under
"Security" on GitHub if it is offered there, or ask the owner of this repository
for a private way to tell.

## Secrets

- Accounts and passwords are in one file, `accounts.toml`, which git ignores. The
  program creates it for its owner alone, and the backups, which hold it too, are
  as private. On an installed service so are settings, memories, log and
  recordings.
- Passwords are not written to the log, errors, recordings, the diary, the API or
  `otbot report`, and are never arguments of a program.
- `otbot report` writes a log to send away, without the names and words of real
  players.

## Doors

- The API listens on 127.0.0.1 only; no setting changes that. It can be read, not
  written to. It answers only under this machine's own names, and browsers don't
  let foreign web pages read the answers. It has no password and tells where every
  bot is: never make it reachable from elsewhere, by a proxy for example.
- `otbot stop`, `status` and `online` go through a socket that only the bots' own
  user can open.
- Bots connect to this machine only, unless the settings say that the owner of
  another server has agreed.

## Players in the game

- Nothing said in the game can steer the program or its settings. A bot understands some everyday requests,
  such as to come along or to leave a place, and does no more than a player would.
- What an NPC says counts only when it comes from an NPC.
- Bots do not transfer gold to players and do not trade with them.
- Small talk is limited for each person, and between any two sentences of a bot
  there is a pause, so that nobody can start a storm of answers.
- With `on_real_players = "defend"`, as the example settings have it, a bot strikes
  only at somebody who attacks it, and lets go seconds after they stop.
- What comes over the wire is read with its bounds checked. Names and words of
  players reach the database as values only, and never the name of a file. Log,
  events and recordings are limited.

## Installing

- The service runs as a user of its own that cannot log in. The program, the
  command `bots` and the service file belong to root.
- All libraries come from crates.io in the versions `Cargo.lock` names.

## Not covered

The game server, its tools and the dashboard are projects of their own.
