#!/usr/bin/env bash
set -euo pipefail

if [[ "${EUID}" -ne 0 ]]; then
  echo "Run this once on devsec with sudo: sudo $0 /path/to/ledger_rust_deploy.pub" >&2
  exit 1
fi

public_key_file="${1:?Pass the public SSH key for GitHub Actions as the first argument.}"
if [[ ! -s "$public_key_file" ]]; then
  echo "Public SSH key file is missing or empty: $public_key_file" >&2
  exit 1
fi

if ! getent passwd ledger_rust >/dev/null; then
  useradd --create-home --user-group --shell /bin/bash ledger_rust
fi
passwd --lock ledger_rust >/dev/null

apt-get update
apt-get install --yes uidmap slirp4netns fuse-overlayfs

uid="$(id -u ledger_rust)"
if ! grep -q '^ledger_rust:' /etc/subuid; then
  usermod --add-subuids 100000-165535 ledger_rust
fi
if ! grep -q '^ledger_rust:' /etc/subgid; then
  usermod --add-subgids 100000-165535 ledger_rust
fi

install -d -o ledger_rust -g ledger_rust -m 0700 /home/ledger_rust/.ssh
authorized_keys=/home/ledger_rust/.ssh/authorized_keys
touch "$authorized_keys"
grep -qxF "$(cat "$public_key_file")" "$authorized_keys" || cat "$public_key_file" >> "$authorized_keys"
chown ledger_rust:ledger_rust "$authorized_keys"
chmod 0600 "$authorized_keys"
loginctl enable-linger ledger_rust
systemctl start "user@${uid}.service"

runuser --user ledger_rust -- env \
  HOME=/home/ledger_rust \
  XDG_RUNTIME_DIR="/run/user/${uid}" \
  DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/${uid}/bus" \
  dockerd-rootless-setuptool.sh install

runuser --user ledger_rust -- env \
  HOME=/home/ledger_rust \
  XDG_RUNTIME_DIR="/run/user/${uid}" \
  DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/${uid}/bus" \
  systemctl --user enable --now docker

echo "Created ledger_rust with its own primary group and no sudo/docker group membership."
echo "Rootless Docker socket: unix:///run/user/${uid}/docker.sock"
runuser --user ledger_rust -- env \
  HOME=/home/ledger_rust \
  DOCKER_HOST="unix:///run/user/${uid}/docker.sock" \
  docker info --format 'Rootless engine ready: {{json .SecurityOptions}}'
