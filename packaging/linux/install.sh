#!/bin/sh
# kopermail project - Schelstraete Bart
# https://github.com/bschelst/kopermail
# SPDX-License-Identifier: GPL-3.0-only
# Installs Kopermail for the current user: binary, desktop entry and icons.
# Run from the repo root after `cargo build --release -p app`.
set -eu
bin="${1:-target/release/kopermail}"
[ -x "$bin" ] || bin="target/debug/kopermail"
[ -x "$bin" ] || { echo "build first: cargo build --release -p app" >&2; exit 1; }
share="${XDG_DATA_HOME:-$HOME/.local/share}"
mkdir -p "$HOME/.local/bin" "$share/applications"
install -m 0755 "$bin" "$HOME/.local/bin/kopermail"
for s in 16 24 32 48 64 128 256 512; do
  d="$share/icons/hicolor/${s}x${s}/apps"
  mkdir -p "$d"
  install -m 0644 "assets/icons/kopermail-$s.png" "$d/kopermail.png"
done
mkdir -p "$share/icons/hicolor/scalable/apps"
install -m 0644 assets/icons/kopermail.svg "$share/icons/hicolor/scalable/apps/kopermail.svg"
sed "s|^Exec=kopermail|Exec=$HOME/.local/bin/kopermail|" packaging/linux/kopermail.desktop \
  > "$share/applications/kopermail.desktop"
# the earlier name, its entry and icons would show a second app
rm -f "$HOME/.local/bin/rust-outlook" "$share/applications/rust-outlook.desktop"
find "$share/icons/hicolor" -name 'rust-outlook.*' -delete 2>/dev/null || true
if command -v update-desktop-database >/dev/null; then update-desktop-database "$share/applications" || true; fi
if command -v gtk-update-icon-cache >/dev/null; then gtk-update-icon-cache -q "$share/icons/hicolor" || true; fi
echo "installed: $HOME/.local/bin/kopermail"
