#!/usr/bin/env bash
# kopermail project - Schelstraete Bart
# https://github.com/bschelst/kopermail
# SPDX-License-Identifier: GPL-3.0-only
# Makes a copy of the gpui-pre-macos crate with the patches of scripts/gpui-macos-patches
# on it and prints its dir. Builds use it with
#   --config "patch.crates-io.gpui-pre-macos.path=\"<that dir>\""
# (html on the pasteboard next to the text, for rich copy and paste with other programs)
set -euo pipefail
cd "$(dirname "$0")/.."
command -v jq >/dev/null || { echo "jq is needed (brew install jq)" >&2; exit 1; }

manifestPath="$(cargo metadata --format-version 1 --filter-platform "${MACOS_TARGET:-aarch64-apple-darwin}" |
  jq -re '[.packages[] | select(.name == "gpui-pre-macos") | .manifest_path] | first')"
sourceDir="$(dirname "$manifestPath")"
[ -f "$sourceDir/Cargo.toml" ] || { echo "not the gpui-pre-macos crate dir: $sourceDir" >&2; exit 1; }

# outside the repo: git apply inside a work tree reads the paths from its top
patchedDir="${TMPDIR:-/tmp}"
patchedDir="${patchedDir%/}/kopermail-gpui-pre-macos"
rm -rf "$patchedDir"
cp -R "$sourceDir" "$patchedDir"
chmod -R u+w "$patchedDir"
for patchFile in scripts/gpui-macos-patches/*.patch; do
  git -C "$patchedDir" apply -p1 "$PWD/$patchFile" >&2
done
echo "$patchedDir"
