#!/bin/sh
# Installs or upgrades dcbot on a Debian 13 host (the bot container). Safe to run again:
# it never overwrites the env file or existing secrets.
# Usage (as root, from a directory containing the binary and this deploy folder):
#   PROXY_IP=192.0.2.5 SSH_NETS=192.0.2.0/24 sh install.sh ./dcbot
# Before the first start, put the Discord secrets in /etc/dcbot/ (root, 0600):
#   discord-bot-token, discord-oauth-client-secret   (see apps/discord-bot/README.md)
set -eu
bin=${1:?path to the dcbot binary}
here=$(dirname "$0")
: "${PROXY_IP:?set PROXY_IP (the reverse proxy that terminates TLS)}"
: "${SSH_NETS:?set SSH_NETS (comma-separated networks allowed to use ssh)}"
etc=/etc/dcbot
env=$etc/dcbot.env

# Users, groups and directories.
getent group dcbot-ipc >/dev/null || groupadd --system dcbot-ipc
id dcbot >/dev/null 2>&1 ||
  useradd --system --home-dir /var/lib/dcbot --no-create-home --shell /usr/sbin/nologin dcbot
usermod -aG dcbot-ipc dcbot
install -d -m 700 -o dcbot -g dcbot /var/lib/dcbot
install -d -m 700 -o dcbot -g dcbot /var/lib/dcbot/library /var/lib/dcbot/tmp
install -d -m 750 -o root -g dcbot "$etc"

if [ ! -f "$env" ]; then
  install -m 640 -o root -g dcbot "$here/dcbot.env.example" "$env"
  sed -i "s|^DCBOT_TRUSTED_PROXIES=.*|DCBOT_TRUSTED_PROXIES=$PROXY_IP|" "$env"
  echo "Created $env from the example: replace the placeholder ids and URL." >&2
fi
chown root:dcbot "$env"
chmod 640 "$env"

# Binary: copy next to the target under a fresh name, then rename, so a running service never
# sees a torn file. The fresh name also works when "$bin" is /usr/local/bin/dcbot.new (plan §8).
tmp=$(mktemp /usr/local/bin/.dcbot.XXXXXX)
trap 'rm -f "$tmp"' EXIT
install -m 755 "$bin" "$tmp"
mv -f "$tmp" /usr/local/bin/dcbot

# secret.key: generated once. Losing it makes sealed tokens unreadable; back it up.
# An empty file is a leftover from an interrupted older run (no key was ever in it); a
# non-empty key is never touched.
if [ ! -s "$etc/secret.key" ]; then
  rm -f "$etc/secret.key"
  /usr/local/bin/dcbot gen-key --out "$etc/secret.key"
fi
for name in secret.key discord-bot-token discord-oauth-client-secret; do
  [ -e "$etc/$name" ] || continue
  chown root:root "$etc/$name"
  chmod 600 "$etc/$name"
done

# Database: create or upgrade as the service user so the files belong to it.
db=$(sed -n 's/^DCBOT_DB=//p' "$env" | tail -n 1)
runuser -u dcbot -- /usr/local/bin/dcbot migrate --db "${db:-/var/lib/dcbot/dcbot.db}"

# Firewall: only the reverse proxy (and localhost) reach the web port; ssh from SSH_NETS.
bind=$(sed -n 's/^DCBOT_BIND=//p' "$env" | tail -n 1)
port=${bind##*:}
port=${port:-8080}
if command -v nft >/dev/null 2>&1; then
  sed -e "s|@PORT@|$port|g" -e "s|@PROXY@|$PROXY_IP|g" -e "s|@SSH_NETS@|$SSH_NETS|g" \
    "$here/nftables.conf" > /etc/nftables.d-dcbot.nft
  # The file creates, deletes and re-adds the table in one transaction: no open window.
  nft -c -f /etc/nftables.d-dcbot.nft
  nft -f /etc/nftables.d-dcbot.nft
  grep -q nftables.d-dcbot /etc/nftables.conf 2>/dev/null ||
    echo 'include "/etc/nftables.d-dcbot.nft"' >> /etc/nftables.conf
  systemctl enable nftables >/dev/null 2>&1 || true
else
  echo "nft not found: install nftables and run this script again." >&2
fi

install -m 644 "$here/dcbot.service" /etc/systemd/system/dcbot.service
systemctl daemon-reload

missing=
for name in discord-bot-token discord-oauth-client-secret; do
  [ -s "$etc/$name" ] || missing="$missing $name"
done
if [ -n "$missing" ]; then
  echo "Not starting dcbot: missing$missing in $etc (root, 0600). Add them and run again." >&2
  exit 2
fi
# Enabled only now: without its credentials the unit would fail and restart forever at boot.
systemctl enable dcbot >/dev/null
systemctl restart dcbot
systemctl --no-pager --lines=5 status dcbot
