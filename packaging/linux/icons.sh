#!/usr/bin/env bash
# kopermail project - Schelstraete Bart
# https://github.com/bschelst/kopermail
# SPDX-License-Identifier: GPL-3.0-only
# Fill the Linux hicolor theme icons in packaging/linux/hicolor from the app icons in
# assets/icons (kopermail-<size>.png, made from assets/icons/kopermail.svg). The outputs
# are committed, so packaging never needs this script.
#
#   packaging/linux/icons.sh
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SRC="$ROOT/assets/icons"
OUT="$ROOT/packaging/linux/hicolor"
NAME=kopermail

rm -rf "$OUT"
for s in 16 24 32 48 64 128 256; do
  [[ -f "$SRC/$NAME-$s.png" ]] || { echo "error: $SRC/$NAME-$s.png is missing" >&2; exit 1; }
  install -Dm644 "$SRC/$NAME-$s.png" "$OUT/${s}x${s}/apps/$NAME.png"
done
mkdir -p "$OUT/scalable/apps"
install -Dm644 "$SRC/$NAME.svg" "$OUT/scalable/apps/$NAME.svg"
echo "icons written to $OUT"
