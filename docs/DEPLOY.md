# Running the bots beside your server

Use Linux with systemd on the game server's machine. The service uses
local connections only. Its limits are one CPU's worth of time, 640 MB
of memory and no swap. Allow room for loading the map, logs and backups.
A large map may need a higher `MemoryMax`.

## Install

**Use only a commit that passed a clean two-hour round with 15 bots.** Get its
full commit id (SHA) from the owner. For an existing installation, read
[Update](#update) first.

In GitHub Actions, open Package and find a manual run for that commit.
Wait for the whole run to pass, including installation. Skip pull request
packages marked `-trial-do-not-install`. Download `otbots-x86_64.zip` or
`otbots-aarch64.zip` to match the machine (`uname -m`).

Unpacking over an old `otbots` can overwrite files, so use a new empty folder
each time.

```sh
kind=$(uname -m)
work=$(mktemp -d ./install.XXXXXXXX) &&
  unzip "otbots-$kind.zip" -d "$work" &&
  cd "$work" &&
  sha256sum -c "otbots-$kind.tar.gz.sha256" &&
  tar -xzf "otbots-$kind.tar.gz" &&
  cat otbots/VERSION
```

Only if the checksum passes and `otbots/VERSION` matches the approved SHA, run
`sudo otbots/deploy/install.sh` there.

To build from source with Rust, use a clean checkout of that commit. Check
`git rev-parse HEAD` against the same SHA. As yourself run
`cargo build --release --locked`, then `sudo deploy/install.sh`.
Avoid building beside a running game on a small machine.

The installer keeps two versions in `/opt/otbots`. It creates the user and
service `otbots`, the command `bots` and the settings in `/srv/otbots`.
On first install nothing starts. Moving from another machine?
[Restore your backup](#back-up-and-restore) before starting.

## Settings

Open the settings with `sudo -u otbots nano /srv/otbots/config.toml`.

- Under `[server]` set `profile`, `game_port`, `world` and `data_dir`. Keep
  `world` unchanged when moving or the bots won't find their memories.
  Keep the game host local. The user `otbots` needs read access to the data.
  The service cannot see user home folders.
- For Canary, `data_dir` holds both `data` and the datapack. With several maps,
  give the path from there, for example `map_file = "data-example/world/world.otbm"`.
- **For three bots**, keep just three `[[bot]]` entries. Under `[bots]` set
  `play = 3` and `max_online = 3`. Check names, vocations and home towns.
  Review [the rules for real players](SECURITY.md#players-in-the-game).
- The example enables the [local dashboard API](api.md) on port 7393.
  It has no password. Set `enabled = false` under `[api]` if unused.

### How many play

`play` is the target at startup. Bots take breaks. If too few are playing
or waiting to join, the longest resting awake bots can return early, one
at a time. A request with `sudo bots number N` can shorten a break after
five minutes. Zero asks everyone to leave.

With `[life_around_players]` enabled, the program checks `players_page`
once a minute. It looks for a JSON `players` list with `name`, numeric
`level` and a known city in `position.near`. A waiting or resting bot near
that level and city may join where it logged out. Up to `places` extra bots
can join, subject to `max_online` and load limits. None join at zero.

The program checks load and available memory every 30 seconds. Under
`[limits]`, optional `server_health` adds a check on game pauses. Set
`server_pause_field` to the top-level JSON number in milliseconds.
Both pages must use local HTTP and return status 200. Unreadable values
are skipped.

Five consecutive bad checks can reduce the target. The defaults are
five-minute load above 4 per processor, available memory below 500 MB
or a reported pause above 300 ms. After 20 clear checks the limit can
rise again. The settings stay unchanged.

## Accounts

Each enabled character needs an entry in `/srv/otbots/accounts.toml`.
If you know the passwords, create it as `otbots`, mode 600. Use a section
like `[account."Character"]` with quoted `login` and `password` values.

### Import from the server's tool

Give each mainland character a `home` and `vocation`. The default starting
level is 8. On `canary-860`, a level below 8 lists a level 1
beginner in Rookgaard without a vocation. Set the intended vocation in
the settings for the move at level 8. Without a home the bot chooses
Thais, Carlin or Venore, favouring Thais. With `home = "Rookgaard"` or
no vocation it stays. The trip off the island is one way.

1. Run `sudo bots accounts`. It writes `/opt/otbots/new-accounts/list.tsv`
   for characters without accounts, including disabled ones. Check the
   tab-separated login, character, sex, vocation, town and level. The login
   keeps the first 20 ASCII letters and digits of the name in lowercase.
   Check for clashes before creating characters.
2. Have the owner use the server's tool to make only those accounts and put
   a private `made.json` beside the list. It must contain an array of objects
   with string fields `account`, `password` and `character`. Keep other files
   out of this folder.
3. Run `sudo bots accounts` again. It adds entries, removes the exchange
   folder after import and runs `check`. The import refuses an existing
   character or login. The combined accounts must cover all enabled bots.

### Add more later

Add new `[[bot]]` entries with `enabled = false`. Repeat the import above.
Check that only the new names are on the list. Remove `enabled = false`
and run `sudo bots check`. While running, `sudo bots number N` picks up
new enabled names within the existing limit. Change `play` for future
starts. Restart to apply a new `max_online` or changes to existing bots.

## Every day

```sh
sudo bots check       # read the settings, accounts and game files without logging in
sudo bots start       # log in the number set by play, one at a time
sudo bots status      # what each is doing and why
```

Each `sudo bots start` uses `play` under `[bots]`. Use `sudo bots number 2`
to change it for the current run. When stopped, `sudo bots number` shows
the configured number. Use `sudo bots story` to see what they have lived through.

`sudo bots start` enables startup at boot. `sudo bots stop` disables it.
`sudo bots restart` stops and starts the service without changing that
boot setting. It starts even a stopped service.

Stop the bots before stopping the game server. They have three minutes by
default to reach safety, then try to log out where they stand. Check
`journalctl -u otbots` for unconfirmed logouts. Those characters may still be
in the game. Start the bots again when the server is ready.

## Reports

For support, `sudo bots report 12 > bots-report.txt` filters the available
logs. It leaves out real players' names and words and counts World Chat
lines sent by bots. Choose 1 to 168 hours, default 12. Review before sharing.

**Keep the daily report private.** Read it with
`sudo -u otbots cat /srv/otbots/var/report.txt`. It covers the last 24 hours.
The program writes at startup, every 15 minutes and on a normal stop.
Check the time at the top. The file stays after shutdown. The program
keeps totals in `report.json` across starts, even with the API off.
Both files can contain player names. Neither includes chat text.

- Look for login refusals, deaths, lost connections, failed errands and
  fights. A fight between two bots can count on both sides.
- TALKS WITH PLAYERS counts lines meant for a bot and how many got no reply
  within 15 seconds. A question back or a short acknowledgement counts.
  Several listeners can hear one line. Reasons for silence count per bot.
- The hourly rows show numbers online and load in UTC. With the health
  page enabled they also show the longest reported pause. The bot rows
  show level, time, gold, bank balance, deaths, weapon and backpack space.
  A question mark means unknown.

## Back up and restore

Each `sudo bots backup` keeps only the five newest archives in
`/srv/otbots/backups`, so copy older ones elsewhere first. The command prints
the path. Keep a private copy on another machine. It contains the settings
and, where present, `accounts.toml`, `bots.toml`, `memory.sqlite` and
`wardrobe.txt`. The archive excludes logs, reports, API events, behaviour
files and recordings.

Memories include relationships, journeys, hunting grounds, promotion
and the last known depot contents. They belong to a world and character.
The program also keeps up to seven daily copies of memories alone in
`/srv/otbots/var/backups`.

For a move, run `sudo bots stop` before the last backup on the old machine
or the newest memories may be missing. Leave those bots stopped.

Keep the archive to restore outside the five that rotate. Use its full path
for `FILE`.

**Save the current installation separately first.** Restore replaces the
settings and uses their paths. It removes any of the four companion files
missing from the archive at those paths.

```sh
sudo bots stop && sudo bots backup
```

Copy the archive at the printed path elsewhere before restoring.

```sh
sudo bots restore FILE
```

Check the restored paths, `world` and passwords. Run
`sudo bots check && sudo bots start`.

Only have the old folder? Stop the old bots before copying or you may miss
their latest memories. On a fresh installation, before first start, copy
`memory.sqlite` and `wardrobe.txt` from the old runtime folder
to `/srv/otbots/var` (owner `otbots`, mode 600). Keep the same `world` and
character names.

## Update

**Starting a new version can change the memory file, so run `sudo bots backup`
and copy the archive elsewhere before switching.** Note which version it
belongs to (`readlink /opt/otbots/current`).

Repeat [Install](#install) with the approved commit. The installer checks the
new program against your settings. If the service was running, the installer
stops it, makes a final backup and starts it again. Save that last archive
too. If stopped, it skips the backup and leaves the bots stopped.

### Go back

The older program may refuse newer memories. Use its matching backup.
**Restoring it loses everything learned since, so run
`sudo bots stop && sudo bots backup` and copy that archive elsewhere first.**

Use the previous version's folder name from
`ls /opt/otbots` for `FOLDER` and the full path to its matching pre-update
archive for `FILE`.

```sh
test -x /opt/otbots/FOLDER/otbot && sudo test -f FILE &&
  sudo ln -sfn /opt/otbots/FOLDER /opt/otbots/current &&
  sudo bots restore FILE &&
  sudo bots check && sudo bots start
```

## Remove

**Removal deletes both installation folders, including all earlier backups,
so copy the backups elsewhere first.** `sudo bots remove` asks first and
leaves one last private backup in the administrator's home folder. The characters stay on the server.

## When something is wrong

- Read `sudo bots log` for the bots and `journalctl -u otbots` for the service.
- `was slow: … ms, …` marks a bot decision or processing incoming game
  data that took at least 100 ms. It measures elapsed time on this machine,
  including time other programs used. Look in the local log for these
  lines and the hourly timing summary. Compare server pauses separately.
- *no account for* means an enabled name is missing from the accounts file.
- Temporary failures lead to retries. After a successful login even a
  permanent refusal gets another try about an hour later.
- If the server permanently refuses every bot before its first successful
  login, the service exits with status 3. Correct the cause and run
  `sudo bots start`. Other failures normally trigger a restart after a minute.
