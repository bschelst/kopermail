#!/usr/bin/env bash
# kopermail project - Schelstraete Bart
# https://github.com/bschelst/kopermail
# SPDX-License-Identifier: GPL-3.0-only
# Signs themes/index.json, after every change of the gallery. The app takes the
# list only with a good signature of this key, so a changed list on github (stolen
# token, a bad merge) is refused. The private key never goes in the repo.
set -euo pipefail
cd "$(dirname "$0")"
KEY="${KOPERMAIL_GALLERY_KEY:-$HOME/.config/kopermail-signing/gallery-key.pem}"
[ -r "$KEY" ] || { echo "no signing key at $KEY" >&2; exit 1; }
openssl pkeyutl -sign -inkey "$KEY" -rawin -in index.json | base64 -w0 > index.json.sig
echo >> index.json.sig
echo "signed: index.json.sig"
# the dates for sorting (dates.sh), signed the same way: a changed file on github
# could else put any theme on top
if [ -f dates.json ]; then
  openssl pkeyutl -sign -inkey "$KEY" -rawin -in dates.json | base64 -w0 > dates.json.sig
  echo >> dates.json.sig
  echo "signed: dates.json.sig"
fi
