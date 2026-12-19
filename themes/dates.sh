#!/usr/bin/env bash
# kopermail project - Schelstraete Bart
# https://github.com/bschelst/kopermail
# SPDX-License-Identifier: GPL-3.0-only
# Makes themes/dates.json from git: released = first commit of the theme, updated =
# last commit that touched its folder. Run it before sign.sh, after a commit of a
# theme (an uncommitted theme has no date yet and gets today).
set -euo pipefail
cd "$(dirname "$0")"
today=$(date +%Y-%m-%d)
out='{\n  "themes": {'
first=1
for id in $(python3 -c 'import json;print("\n".join(t["id"] for t in json.load(open("index.json"))["themes"]))'); do
  rel=$(git log --follow --format=%as -- "$id/$id.json" | tail -1)
  # a move of the files (rename) is no update, only a real change of the theme
  upd=$(git log --follow --diff-filter=AM --format=%as -- "$id/$id.json" | head -1)
  rel=${rel:-$today}; upd=${upd:-$today}
  [ $first = 1 ] || out+=','
  first=0
  out+="\n    \"$id\": { \"released\": \"$rel\", \"updated\": \"$upd\" }"
done
out+='\n  }\n}\n'
printf "$out" > dates.json
echo "written: dates.json"
