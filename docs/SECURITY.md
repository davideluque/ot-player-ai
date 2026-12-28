# Security

What a stranger, in the game or on the machine, can and cannot do to the bots.
Last looked through as a whole on 2026-12-28, at commit 61756cd, by reading the
code. No way was found to read a password, take over an account, read or change
files, or run anything. What such a look finds is fixed first and described here
afterwards.

Found something? Please don't open an issue. Use "Report a vulnerability" under
"Security" on GitHub if it is offered there, or ask the owner of this repository
for a private way to tell.

## Secrets

- Accounts and passwords are in one file, `accounts.toml`, which git ignores. The
  program creates it for its owner alone. Settings, memories, log and recordings
  are private to the bots' user as well.
- Passwords are not written to the log, errors, recordings, the diary, the API or
  `otbot report`, and are never arguments of a program.
- `otbot report` writes a log to send away, without the names and words of real
  players.

## Doors

- The API listens on 127.0.0.1 only; no setting changes that. It can be read, not
  written to, and it refuses requests that come through a foreign web page. It
  has no password and tells where every bot is: never make it reachable from
  elsewhere, by a proxy for example.
- `otbot stop`, `status` and `online` go through a socket that only the bots' own
  user can open.
- Bots connect to this machine only, unless the settings say that the owner of
  another server has agreed.

## Players in the game

- Nothing said in the game is a command. A bot understands some everyday requests,
  such as to come along or to leave a place, and does no more than a player would.
- What an NPC says counts only when it comes from an NPC.
- Bots do not transfer gold to players and do not trade with them.
- Answers are limited for each person, so that nobody can start a storm of them.
- With `on_real_players = "defend"`, the setting for any server with real players,
  a bot strikes only at somebody who attacks it, and only while they do.
- What comes over the wire is read with its bounds checked. Names and words of
  players reach the database as values only, and never a file's name uncleaned.
  Log, events and recordings have a largest size.

## Installing

- The service runs as a user of its own without a login. Program, installer and
  service file belong to root.
- Take a package only from a run of the workflow "Package" that was started by
  hand on `main`, and whose jobs are all green.
- All libraries come from crates.io in the versions `Cargo.lock` names.

## Not covered

This is one look by reading, not a proof, and nobody tried to break in. The game
server, its tools and the dashboard are projects of their own.
