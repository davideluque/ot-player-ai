#!/bin/sh
# Installs the bots on this machine, or updates them: run it again after a new
# build. Run it as root from the folder with the program's source:
#   cargo build --release && sudo deploy/install.sh
# or from the unpacked package, which has the program in it.
#
# It makes one user (otbots), two folders (/opt/otbots with the program,
# /srv/otbots with the settings and the bots' memories), one service (otbots)
# and one command (bots). It changes nothing else, and never the settings,
# accounts or memories that are there. It starts nothing for the first time.
set -eu
umask 022

here=$(cd "$(dirname "$0")/.." && pwd)
app=/opt/otbots
home=/srv/otbots
unit=/etc/systemd/system/otbots.service
command=/usr/local/bin/bots

say() { echo "install: $*"; }
fail() { echo "install: $*" >&2; exit 1; }

[ "$(id -u)" = 0 ] || fail "run this as root: sudo deploy/install.sh"
[ -x "$here/target/release/otbot" ] || fail "no program yet: run 'cargo build --release' first, as yourself"
if [ -e "$command" ] && ! grep -q "The bots' command" "$command"; then
    fail "$command is already something else; nothing was changed"
fi

if ! getent passwd otbots >/dev/null; then
    useradd --system --user-group --home-dir "$home" --no-create-home --shell /usr/sbin/nologin otbots
    say "made the user otbots, who cannot log in"
fi

# The program: a folder for each version, and a link to the one in use.
version=$(date -u +%Y%m%d-%H%M%S)
new="$app/$version"
install -d -m 755 "$app" "$new"
install -m 755 "$here/target/release/otbot" "$new/otbot"
cp -R "$here/behavior" "$new/behavior"
install -m 644 "$here/config.example.toml" "$new/config.example.toml"
chmod -R u=rwX,go=rX "$new"

# The settings and the memories: private to the bots' user.
install -d -m 750 -o otbots -g otbots "$home"
# In there only that user makes anything, never root.
runuser -u otbots -- install -d -m 700 "$home/var" "$home/backups" || {
    rm -rf "$new"
    fail "something is wrong with the folders in $home; the old version stays in use"
}
first=no
if [ ! -e "$home/config.toml" ]; then
    first=yes
    # Written by the bots' user itself: root writes nothing into its folder.
    settings=$(sed 's|^# \[paths\]$|[paths]|; s|^# behavior = "behavior" .*|behavior = "/opt/otbots/current/behavior"|' \
        "$here/config.example.toml")
    printf '%s\n' "$settings" | runuser -u otbots -- sh -c 'umask 077; cat >"$1"' sh "$home/config.toml"
    say "wrote $home/config.toml from the example: look at [server] in it"
fi

# A version whose files or settings are wrong never comes into use.
if [ "$first" = no ]; then
    (cd "$home" && runuser -u otbots -- "$new/otbot" --config "$home/config.toml" --behavior "$new/behavior" check) || {
        rm -rf "$new"
        fail "the new version does not accept the settings; the old one stays in use"
    }
fi

# Whatever goes wrong from here on: bots that were playing play again.
running=no
trap '[ "$running" = no ] || systemctl start otbots' EXIT
if systemctl is-active --quiet otbots; then
    running=yes
    say "the bots log out; that takes some minutes"
    systemctl stop otbots
    /usr/local/bin/bots backup
fi
ln -sfn "$version" "$app/next"
mv -T "$app/next" "$app/current"
install -m 755 "$here/deploy/bots" "$command"
install -m 644 "$here/deploy/otbots.service" "$unit"
systemctl daemon-reload

# The version before stays, to go back to.
ls -1 "$app" | grep -E '^[0-9]{8}-[0-9]{6}$' | sort -r | tail -n +3 | while read -r old; do
    rm -rf "${app:?}/$old"
done

if [ "$running" = yes ]; then
    systemctl start otbots
    running=no
    say "updated to $version; the bots come back one by one"
elif [ "$first" = yes ]; then
    say "installed. Next: the settings and the accounts, see docs/DEPLOY.md"
else
    say "updated to $version. Start them with: sudo bots start"
fi
