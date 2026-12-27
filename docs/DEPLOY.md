# Running the bots beside your server

For the machine the game server runs on. The bots get a user of their own that
cannot log in, one service and one command. They need no root, no Docker and no
database; they read the server's data files and log in as players do.

You need: Linux with systemd, about 700 MB of free memory and 200 MB of disk, and
Rust ([rustup.rs](https://rustup.rs)) for your own user, to build the program.

## Install

```sh
git clone https://github.com/davideluque/ot-player-ai && cd ot-player-ai
cargo build --release          # as yourself; some minutes
sudo deploy/install.sh         # makes the user, the folders, the service, the command
```

On a small x86 machine beside a running game, take the finished package: on GitHub
under "Actions", "Package", "Run workflow", then download `otbots-x86_64` from that
run and copy it over.

```sh
rm -rf otbots && unzip -o otbots-x86_64.zip &&
  sha256sum -c otbots-x86_64.tar.gz.sha256 &&
  tar -xzf otbots-x86_64.tar.gz && sudo otbots/deploy/install.sh
```

An update goes the same way, with a newer package.

`install.sh` starts nothing yet. What it makes:

| Where | What |
|---|---|
| `/opt/otbots` | the program, one folder for each version; the two newest stay |
| `/srv/otbots/config.toml` | the one settings file |
| `/srv/otbots/accounts.toml` | the bots' accounts and passwords, private |
| `/srv/otbots/var` | memories, log, control socket |
| `/srv/otbots/backups` | copies made by `sudo bots backup`, the five newest |
| `otbots` | the service, and the user it runs as |
| `/usr/local/bin/bots` | the command |

## Settings

`sudo nano /srv/otbots/config.toml`. Look at `[server]`: the profile, the ports,
`world` (what the bots call it) and `data_dir`, the server's data files. The
bots' user must be able to read those, and the service sees nothing under `/home`;
nothing is ever written there. The rest
has good defaults: twenty bots with names, homes and characters, ten of them
playing at once, who only defend themselves against real players.

`play` is how many play at once. Each `[[bot]]` can have its own hours
(`plays = "15:00-01:30"`; then it never plays outside them, however many you ask for), `temperament` and `personality`; the file says how.

## Accounts, on a new server

The game server makes the characters, and the passwords with them, on this
machine. Nobody has to see them.

```sh
sudo bots accounts     # writes the list of characters, and shows the server's command
sudo ardora new-bots /opt/otbots/new-accounts/list.tsv /opt/otbots/new-accounts/made.json
sudo bots accounts     # takes the accounts in, deletes the list, checks everything
```

The middle line is the command of the Ardora server. Another server needs a tool
of its own that reads the list (account, character, sex, vocation, town, level,
with tabs between them) and writes JSON: `[{"account", "password", "character"}]`.

If the characters came along from another machine, the middle line is another one:
new passwords for them, by the names of their accounts on that server. Keep `world`
in the settings as it was, or the bots do not find their memories.

```sh
sudo ardora bot-passwords /opt/otbots/new-accounts/made.json ACCOUNT...
```

If you know the passwords, write the accounts file yourself, mode 600 and owned by
`otbots`:

```toml
[account."Old Brannoc"]
login = "account name"
password = "password"
```

## Every day

```sh
sudo bots start          # as many as last time, at first `play` in the settings
sudo bots start 15       # fifteen
sudo bots number 8       # change it while they run; they come and go one by one
sudo bots status         # what each is doing, and why
sudo bots story          # what they have lived through
sudo bots stop           # they finish, go somewhere safe and log out: some minutes
```

Once started they come back by themselves after a restart of the machine.

- **The server restarts**, daily or for an update: they log out when it is
  announced, or lose the connection, and come back one at a time, never all at once.
- **It gets slow**: when the machine or the server is slow for some minutes, about a
  third of them log off, and they come back when it is quiet again. The limits are
  under `[limits]`. Set `server_health` there, so that they know how the server does.
  Once an hour the log says how long one thought takes, usually and at worst, how late
  the bots' turns came, and what the time went on. It is time on the clock: a machine
  that is busy with something else makes these numbers larger too.
- **Disk**: the log is at most 60 MB, the memories fade, and seven daily copies of
  them are kept in `var/backups`.

A dashboard on this machine reads `http://127.0.0.1:7393/v1` ([api.md](api.md)). It
can only read, and it must not be made reachable from outside: it tells where
everybody is.

## Update

```sh
git pull && cargo build --release && sudo deploy/install.sh
```

The running bots log out first, a backup is made, and they start again. A version
that does not accept your settings is not put in use. To go back to the one before:

```sh
ls /opt/otbots                                      # choose the older folder
sudo bots stop && sudo ln -sfn FOLDER /opt/otbots/current && sudo bots start
```

After an update of the **game server**, its data files are new: `sudo bots restart`.
Better still, stop them before it and start them after.

## Back up and restore

```sh
sudo bots backup                 # settings, accounts and memories in one private file
sudo bots stop && sudo bots restore /srv/otbots/backups/FILE && sudo bots start
```

The file holds the passwords. Keep a copy on another machine, and keep it private.

## Remove

```sh
sudo bots remove      # asks first; leaves one last backup in /root
```

Nothing of the bots stays behind but that backup, and their characters on the server.

## When something is wrong

- `sudo bots check` says what is wrong with the settings.
- `sudo bots log` shows the log; `journalctl -u otbots` what the service said.
- *no account for "…"*: that bot is in the settings and not in the accounts file.
- *trying again*: the server refuses or does not answer; they ask less and less often.
