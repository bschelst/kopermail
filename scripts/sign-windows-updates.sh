#!/usr/bin/env bash
# kopermail project - Schelstraete Bart
# https://github.com/bschelst/kopermail
# SPDX-License-Identifier: GPL-3.0-only
# Signs the windows update packages of a release, after the release build is done:
#   scripts/sign-windows-updates.sh v0.4.160
# The installed copies (app and gateway) take a update only with this signature
# (crates/core/src/update_sig.rs), a changed release feed on github is refused.
# Needs gh (logged in), jq, openssl and the signing key, that is never in the repo.
set -euo pipefail

tag="${1:?usage: $0 vX.Y.Z}"
[[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "not a release tag: $tag" >&2; exit 1; }
ver="${tag#v}"
repo="${KOPERMAIL_REPO:-bschelst/kopermail}"
KEY="${KOPERMAIL_UPDATE_KEY:-$HOME/.config/kopermail-signing/gallery-key.pem}"
[ -r "$KEY" ] || { echo "no signing key at $KEY" >&2; exit 1; }
for tool in gh jq openssl sha256sum base64; do
  command -v "$tool" >/dev/null || { echo "$tool is missing" >&2; exit 1; }
done

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

gh release download "$tag" -R "$repo" -p 'releases.*-win-*.json' -D "$work"
signed=0
for feed in "$work"/releases.*-win-*.json; do
  # the full package of this version, one line: name and sha256
  while IFS=$'\t' read -r file sha; do
    [[ $file =~ ^[A-Za-z0-9._-]+$ && $file != .* ]] || { echo "strange name in $feed: $file" >&2; exit 1; }
    [[ $sha =~ ^[0-9A-Fa-f]{64}$ ]] || { echo "no sha256 for $file in $feed" >&2; exit 1; }
    sha="${sha,,}"
    # the package it self must have that sha256, else the feed was changed
    gh release download "$tag" -R "$repo" -p "$file" -D "$work" --clobber
    got="$(sha256sum "$work/$file" | cut -d' ' -f1)"
    [[ $got == "$sha" ]] || { echo "$file does not match its sha256 in the feed" >&2; exit 1; }
    printf 'kopermail windows update\n%s\n%s\n%s\n' "$file" "$ver" "$sha" > "$work/msg"
    openssl pkeyutl -sign -inkey "$KEY" -rawin -in "$work/msg" | base64 -w0 > "$work/$file.sig"
    echo >> "$work/$file.sig"
    gh release upload "$tag" "$work/$file.sig" -R "$repo" --clobber
    rm -f "$work/$file"
    echo "signed: $file"
    signed=$((signed + 1))
  done < <(jq -r --arg v "$ver" \
    '.Assets[] | select((.Type | ascii_downcase) == "full" and .Version == $v) | [.FileName, .SHA256] | @tsv' \
    "$feed")
done
[[ $signed -gt 0 ]] || { echo "no windows packages for $ver in $tag" >&2; exit 1; }
echo "$signed packages signed for $tag"
