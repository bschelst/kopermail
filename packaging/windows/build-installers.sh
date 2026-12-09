#!/usr/bin/env bash
# kopermail project - Schelstraete Bart
# https://github.com/bschelst/kopermail
# SPDX-License-Identifier: GPL-3.0-only
#
# Builds the two one-click Windows installers (mail program and gateway) with Velopack,
# on a Windows runner in Git Bash. Usage: build-installers.sh x64|arm64
# Out in packaging/windows/output, all for the GitHub release:
#   kopermail{,-gateway}-<version>-windows-<arch>-setup.exe   the installers
#   releases.<channel>.json and <id>-<version>-<channel>-full.nupkg   the update feed:
#   a installed copy finds its updates there (channel app-win-x64, gateway-win-arm64..)
#
# A install goes to %LOCALAPPDATA%\<pack id> without admin rights, the uninstall
# deletes that whole folder. So the pack ids must never be the name of a data folder
# (kopermail, kopermail-gateway are, windows does not look at the case).
set -euo pipefail

# the same version as the velopack crate in crates/app and crates/gateway, and the
# sha256 of its package on nuget.org: it wraps our exe, so a other package than this
# one may never come in
VPK_VERSION="1.3.39-g8d2844f"
VPK_SHA256="1a7e031f285768b6418cae43baf98d3bc295510c140a7dc5757bf99af9b78ecf"

arch="${1:-}"
case "$arch" in
  x64) arch_name=amd64 ;;
  arm64) arch_name=arm64 ;;
  *) echo "usage: $0 x64|arm64" >&2; exit 2 ;;
esac

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
version="$(sed -n 's/^version = "\([0-9][0-9.]*[^"]*\)"$/\1/p' "$root/Cargo.toml" | head -1)"
# a tag build: the version of the tag, so the names match what the release step takes
# (a -rc tag has a other version than Cargo.toml)
if [[ "${GITHUB_REF_TYPE:-}" == tag && "${GITHUB_REF_NAME:-}" == v* ]]; then
  version="${GITHUB_REF_NAME#v}"
fi
# also keeps odd signs out of the command lines below
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+[0-9A-Za-z.-]*$ ]]; then
  echo "no usable version: '$version'" >&2
  exit 1
fi

# the crates must have the same velopack as the tool
for toml in "$root/crates/app/Cargo.toml" "$root/crates/gateway/Cargo.toml"; do
  grep -q "^velopack = \"=$VPK_VERSION\"" "$toml" || {
    echo "velopack in $toml is not =$VPK_VERSION" >&2
    exit 1
  }
done

winpath() { cygpath -w "$1"; }
# every temp folder under one root that goes at the end, also after a error
# (newtemp runs in a subshell, so it can not keep a list self)
tmp_root="$(mktemp -d)"
trap 'rm -rf "$tmp_root"' EXIT
newtemp() { mktemp -d -p "$tmp_root"; }

# vpk from a checked package and only from there (a nuget.config without nuget.org)
feed="$(newtemp)"
tools="$(newtemp)"
nupkg="$feed/vpk.$VPK_VERSION.nupkg"
curl -sSfL --retry 3 -o "$nupkg" \
  "https://api.nuget.org/v3-flatcontainer/vpk/$VPK_VERSION/vpk.$VPK_VERSION.nupkg"
echo "$VPK_SHA256  $nupkg" | sha256sum -c - >/dev/null || {
  echo "vpk package does not have the expected sha256" >&2
  exit 1
}
cat >"$feed/nuget.config" <<EOF
<?xml version="1.0" encoding="utf-8"?>
<configuration>
  <packageSources>
    <clear />
    <add key="checked" value="$(winpath "$feed")" />
  </packageSources>
</configuration>
EOF
dotnet tool install vpk --version "$VPK_VERSION" --tool-path "$(winpath "$tools")" \
  --configfile "$(winpath "$feed/nuget.config")" >/dev/null
vpk="$tools/vpk.exe"
echo "vpk $("$vpk" --version 2>/dev/null || echo '?') for $version ($arch)"

out="$here/output"
rm -rf "$out"
mkdir -p "$out"

# $1 pack id, $2 title, $3 exe name, $4 icon, $5 splash, $6 file name start, $7 channel
pack() {
  local id="$1" title="$2" exe="$3" icon="$4" splash="$5" name="$6" channel="$7"
  # the uninstall deletes %LOCALAPPDATA%\<id>: never the name of a data folder
  case "${id,,}" in
    kopermail | kopermail-gateway | kopermail-tui)
      echo "pack id $id is a data folder name" >&2
      exit 1
      ;;
  esac
  local src="$root/target/release/$exe"
  [[ -f "$src" ]] || { echo "missing $src, build it first" >&2; exit 1; }
  # only the exe goes in the package, not the rest of target/release
  local dir work
  dir="$(newtemp)"
  work="$(newtemp)"
  cp "$src" "$dir/"
  "$vpk" pack \
    --packId "$id" \
    --packVersion "$version" \
    --packDir "$(winpath "$dir")" \
    --mainExe "$exe" \
    --packTitle "$title" \
    --packAuthors "Schelstraete Bart" \
    --icon "$(winpath "$icon")" \
    --splashImage "$(winpath "$splash")" \
    --runtime "win10-$arch" \
    --channel "$channel" \
    --noPortable \
    --outputDir "$(winpath "$work")"
  local setup
  setup="$(find "$work" -maxdepth 1 -iname '*Setup.exe' | head -1)"
  [[ -n "$setup" ]] || { echo "vpk made no Setup.exe for $id" >&2; ls -l "$work" >&2; exit 1; }
  cp "$setup" "$out/$name-$version-windows-$arch_name-setup.exe"

  # the update feed. Both programs and both cpus go in one GitHub release, so every
  # package name gets its channel (the feed refers to it by name, the sha in the feed
  # is about the content and stays right)
  local feed_json="$work/releases.$channel.json" full want
  [[ -f "$feed_json" ]] || { echo "vpk made no releases.$channel.json" >&2; ls -l "$work" >&2; exit 1; }
  full="$(find "$work" -maxdepth 1 -iname '*-full.nupkg' | head -1)"
  [[ -n "$full" ]] || { echo "vpk made no full package for $id" >&2; exit 1; }
  want="$id-$version-$channel-full.nupkg"
  if [[ "$(basename "$full")" != "$want" ]]; then
    local old_name
    old_name="$(basename "$full")"
    grep -qF "\"$old_name\"" "$feed_json" || { echo "$old_name not in the feed" >&2; exit 1; }
    sed -i "s/\"${old_name//./\\.}\"/\"$want\"/" "$feed_json"
  fi
  cp "$full" "$out/$want"
  cp "$feed_json" "$out/releases.$channel.json"
  grep -qF "\"$want\"" "$out/releases.$channel.json" || { echo "feed does not name $want" >&2; exit 1; }
}

pack Kopermail.App "Kopermail" kopermail.exe \
  "$root/assets/icons/kopermail.ico" "$here/splash-kopermail.png" kopermail "app-win-$arch"
pack Kopermail.Gateway "Kopermail Gateway" kopermail-gateway.exe \
  "$root/assets/icons/kopermail-gateway.ico" "$here/splash-gateway.png" kopermail-gateway "gateway-win-$arch"
ls -l "$out"
