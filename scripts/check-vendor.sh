#!/usr/bin/env bash
# kopermail project - Schelstraete Bart
# https://github.com/bschelst/kopermail
# SPDX-License-Identifier: GPL-3.0-only
# Every crate in vendor/ must be the one in the build. A line that is lost from
# [patch.crates-io] gives no error, cargo takes the published crate then.
set -euo pipefail
cd "$(dirname "$0")/.."

bad=0
for toml in vendor/*/Cargo.toml; do
  name=$(sed -n '/^\[package\]/,/^\[[^p]/s/^name = "\(.*\)"$/\1/p' "$toml" | head -n1)
  # a package with a path has no source line in the lock file
  if ! awk -v n="$name" 'BEGIN { RS = ""; FS = "\n" }
      index($0, "name = \"" n "\"\n") && !/\nsource = / { ok = 1 }
      END { exit !ok }' Cargo.lock; then
    echo "vendor crate not used by the build: $toml ($name)" >&2
    bad=1
  fi
done
exit "$bad"
