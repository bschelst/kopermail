#!/usr/bin/env bash
# kopermail project - Schelstraete Bart
# https://github.com/bschelst/kopermail
# SPDX-License-Identifier: GPL-3.0-only
# Builds Kopermail on Windows (run it in Git Bash, needs jq).
# gpui-pre-windows needs the patches in scripts/gpui-windows-patches, a plain
# `cargo build -p app` does not compile without them. This makes a patched copy in
# %TEMP% and builds with patch.crates-io pointing at it, the same as CI does.
# Extra arguments go to cargo, default is `build -p app --release`.
set -euo pipefail
cd "$(dirname "$0")/.."

host="$(rustc -vV | sed -n 's/^host: //p')"
case "$host" in
  aarch64-pc-windows-msvc|x86_64-pc-windows-msvc) ;;
  *) echo "this is for windows (msvc), rustc host is: ${host:-<empty>}" >&2; exit 1 ;;
esac
command -v jq >/dev/null || { echo "jq is needed (winget install jqlang.jq)" >&2; exit 1; }

manifestPath="$(cargo metadata --format-version 1 --filter-platform "$host" |
  jq -re '[.packages[] | select(.name == "gpui-pre-windows") | .manifest_path] | first')"
# cygpath before dirname, else the backslashes of the windows path get lost
sourceDir="$(dirname "$(cygpath -u "$manifestPath")")"
[ -f "$sourceDir/Cargo.toml" ] || { echo "not the gpui-pre-windows crate dir: $sourceDir" >&2; exit 1; }

# outside the repo: git apply inside a work tree reads the paths from its top
patchedDir="$(cygpath -u "${TEMP:-/tmp}")/kopermail-gpui-pre-windows"
rm -rf "$patchedDir"
cp -r "$sourceDir" "$patchedDir"
chmod -R u+w "$patchedDir"
for patchFile in scripts/gpui-windows-patches/*.patch; do
  git -C "$patchedDir" apply -p1 "$(cygpath -m "$PWD/$patchFile")"
done

if [ "$#" -eq 0 ]; then
  set -- build -p app --release
fi
cargo "$@" --config "patch.crates-io.gpui-pre-windows.path=\"$(cygpath -m "$patchedDir")\""
