# Running the bots beside your server

Use Linux with systemd on the game server's machine. Allow 200 MB of disk and
800 MB of free memory. Reading the map takes about 500 MB, then even three bots
take nearly 250 MB. The service has a 640 MB limit and no swap. A bigger map
may need a higher `MemoryMax`.

## Install

**Use only a commit that passed a clean two-hour round with 15 bots.** Get its
full SHA from whoever checked the round. For an existing installation, read
[Update](#update) first.

On GitHub under Actions → Package, find the run for that commit or choose
Run workflow. Use only a run that was started by hand, never one of a pull
request, and that is green as a whole: the packages are there
before their installation is tried. Download `otbots-x86_64.zip` or `otbots-aarch64.zip` to match
the machine (`uname -m`).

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
  The user `otbots` needs read access. The service cannot see `/home`.
- For Canary, `data_dir` holds both `data` and the datapack. With several maps,
  give the path from there, for example `map_file = "data-example/world/world.otbm"`.
- **For three bots**, keep just three `[[bot]]` entries. Under `[bots]` set
  `play = 3` and `max_online = 3`. Check their names and home towns.
- The example turns on the [dashboard API](api.md) on port 7393. It has no
  password and shows where everybody is. Keep it local. Set `enabled = false`
  under `[api]` if unused.

On `canary-860` a beginner in Rookgaard chooses its `vocation` at level 8.
Leave out `home` and it chooses Thais, Carlin or Venore, Thais the most often,
and lives there from then on. With `home = "Rookgaard"` or no vocation it stays
on the island. There is no way back.

`play` sets the number of bot places. Breaks can leave some empty. If fewer
than three quarters play for several minutes, bots come back early one at a
time, longest away first.

With `enabled = true` and a local HTTP `players_page` under `[life_around_players]`,
`play` counts bots and people together. Each person takes one bot place down
to `fewest` under `[bots]` (a third of `play`, rounded up). At startup only
`fewest` may play until the first answer or one minute passes. The first
answer sets the limit at once. After that it moves one place every two
minutes. For departures it uses the current player count. For returns it
uses the highest count in the last ten minutes. If the page fails, the last
count holds for ten minutes, then drops to zero. A bot near a player's level
and city may get the next turn.

High load, low memory or long pauses can cut the limit below `fewest` or a
number set by hand. With `life_around_players` on, three checks in a row
with less than half the minimum free memory or more than twice the pause
limit send half the bots holding places home together. They still finish safely.

To watch the game too, set `server_health` under `[limits]` to an HTTP URL on
`localhost` or `127.0.0.1`. Check the page yourself. It must return HTTP 200
and JSON with a top-level number named by `server_pause_field`, the pause in
milliseconds. A missing or unreadable value goes unnoticed.

## Accounts

If you know the passwords, create `/srv/otbots/accounts.toml` with owner
`otbots` and mode 600. Replace the placeholders for each enabled character.

```toml
[account."Character"]
login = "account"
password = "password"
```

To have the server make the accounts instead, give each `[[bot]]` a `home` and
`vocation` unless it starts in Rookgaard. Even disabled characters go on the list.
On `canary-860`, set `level = 1` to start in Rookgaard. Give the bot a `vocation`
and leave out `home` to move on at level 8, or set `home = "Rookgaard"` to stay.

1. Run `sudo bots accounts`. It writes `/opt/otbots/new-accounts/list.tsv`
   with account, character, sex, vocation, town and level separated by tabs.
2. Use the game server's own tool to make the characters and write a private
   `made.json` beside the list. It must be an array of objects with the string
   fields `account`, `password` and `character`. Keep it outside the repository.
3. Keep other files out of `new-accounts` because import removes that folder.
   Run `sudo bots accounts` again. It needs every enabled character, puts them
   into the accounts file and checks the settings. It never replaces an account.

For more characters later, add their `[[bot]]` entries with `enabled = false`
and run the same steps again. The list then holds only those without an account;
look through it, only the new names should be there. What is in the accounts file
stays as it is. Then take out `enabled = false`, raise `max_online` and `play` if
they are all to play at once, run `sudo bots check` and restart the bots. An
enabled character without an account keeps all of them from starting.

## Every day

```sh
sudo bots check       # read the settings, accounts and game files without logging in
sudo bots start       # log in the number set by play, one at a time
sudo bots status      # how many are in, how many may play and why, then each bot
```

Each `sudo bots start` uses `play` under `[bots]`. Use `sudo bots number 2`
to fix the number of bots until restart, regardless of how many people play.
Awake bots can then come back after five minutes on a break. When stopped,
`sudo bots number` shows the configured number. Use `sudo bots story` to see
what they have lived through.

Run `sudo bots report 12 > bots-report.txt` to make a log you can send to the
bot developers without sharing real players' names or words.
Choose 1 to 168 hours, or leave the number out for the last 12 hours.

At startup and every 15 minutes, the bots write a summary of the last 24 hours
to `report.txt` in the runtime folder. Keep it and its running totals in
`report.json` private. A service that shows `report.txt` reads it as the bots' own
user, with a limit on time and size, and says when it is old: a stopped program
leaves its last report behind. Both files can contain players' names from fights, deaths
and conversations. TALKS WITH PLAYERS counts lines meant for a bot and how many
went unanswered for 15 seconds. Each line counts once here and in the topic and
player lists, even if several bots heard it. The reasons are per listening bot.
Asking what the player meant, or a short word such as "hm", counts as a reply. Players are ranked by lines
meant for a bot. Neither file includes what players said.

`sudo bots start` enables startup at boot. `sudo bots stop` disables it.
Recovery after a real reboot is untested.

Stop the bots before stopping the game server. They have three minutes by
default to reach safety, then try to log out where they stand. Check
`journalctl -u otbots` for unconfirmed logouts. Those characters may still be
in the game. Start the bots again when the server is ready.

If the bots are running, `sudo bots restart` rereads settings and game files.

## Back up and restore

Each `sudo bots backup` keeps only the five newest archives in
`/srv/otbots/backups`, so copy older ones elsewhere first. The command prints
the path. Keep a private copy on another machine. It holds settings, passwords
and memories. The memory file includes one row per bot and hunting ground,
keyed by world, bot and the centre of the ground. It keeps the level and date
of the last death and flight, and the average experience and gold per minute.
Each memory loses half its weight in 60 days.

The bots also keep up to seven daily copies of memories alone
in `/srv/otbots/var/backups`.

For a move, run `sudo bots stop` before the last backup on the old machine
or the newest memories may be missing. Leave those bots stopped.

Keep the archive to restore outside the five that rotate. Use its full path
for `FILE`.

**Save the current installation separately first because restore replaces
settings, accounts and memories, deleting any of those files missing from
the archive.**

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
leaves one last private backup in `/root`. The characters stay on the server.

## When something is wrong

- Read `sudo bots log` for the bots and `journalctl -u otbots` for the service.
- *no account for* means an enabled name is missing from the accounts file.
- *trying again* mostly means a temporary failure. The waits grow with each
  failure, up to a limit.
- If the server permanently refuses every bot before its first successful
  login, the service exits with status 3. Correct the cause and run
  `sudo bots start` yourself.
