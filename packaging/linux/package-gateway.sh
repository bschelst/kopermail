#!/usr/bin/env bash
# kopermail project - Schelstraete Bart
# https://github.com/bschelst/kopermail
# SPDX-License-Identifier: GPL-3.0-only
# Package kopermail-gateway for Linux (<arch> is x86_64 or aarch64):
#
#   $DIST/kopermail-gateway-<version>-linux-<arch>.deb          Debian, Ubuntu, Mint, ...
#   $DIST/kopermail-gateway-<version>-linux-<arch>.rpm          Fedora, openSUSE, RHEL, ...
#   $DIST/kopermail-gateway-<version>-linux-<arch>.pkg.tar.zst  Arch Linux
#
# Usage: packaging/linux/package-gateway.sh [--skip-build] [--formats "deb rpm archlinux"]
#
# Needs: cargo, nfpm (https://nfpm.goreleaser.com), objdump (binutils). --skip-build packages
# $CARGO_TARGET_DIR/release/kopermail-gateway as it is.
set -euo pipefail
umask 022
# shellcheck source=../env.sh
. "$(dirname "${BASH_SOURCE[0]}")/../env.sh"
HERE="$ROOT/packaging/linux"

SKIP_BUILD=0
FORMATS="deb rpm archlinux"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --skip-build) SKIP_BUILD=1; shift ;;
    --formats) FORMATS="$2"; shift 2 ;;
    -h | --help) sed -n '2,14p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

ARCH="$(uname -m)"
case "$ARCH" in
  x86_64) DEB_ARCH=amd64 ;;
  aarch64 | arm64) ARCH=aarch64; DEB_ARCH=arm64 ;;
  *) echo "unsupported architecture $ARCH" >&2; exit 2 ;;
esac
export KOPERMAIL_MAINTAINER="${KOPERMAIL_MAINTAINER:-Bart Schelstraete <bschelst@users.noreply.github.com>}"
BASENAME="kopermail-gateway-$VERSION-linux-$ARCH"

echo "==> kopermail-gateway $VERSION for Linux $ARCH ($FORMATS)"

if [[ "$SKIP_BUILD" = 0 ]]; then
  (cd "$ROOT" && cargo build --release --locked -p gateway)
fi
BIN="$CARGO_TARGET_DIR/release/kopermail-gateway"
[[ -x "$BIN" ]] || { echo "error: $BIN not found (build it or drop --skip-build)" >&2; exit 1; }
command -v nfpm >/dev/null || { echo "error: nfpm not found (https://nfpm.goreleaser.com/install/)" >&2; exit 1; }

# its own work dir: package.sh wipes linux-package, the two may run one after the other
WORK="$CARGO_TARGET_DIR/linux-package-gateway"
STAGE="$WORK/root"
rm -rf "$WORK"
install -Dm755 "$BIN" "$STAGE/usr/bin/kopermail-gateway"
strip "$STAGE/usr/bin/kopermail-gateway" 2>/dev/null || true
mkdir -p "$STAGE/usr/share/doc/kopermail-gateway"
copy_docs "$STAGE/usr/share/doc/kopermail-gateway"

GLIBC_MIN="$(objdump -T "$STAGE/usr/bin/kopermail-gateway" | grep -o 'GLIBC_[0-9][0-9.]*' | sed 's/^GLIBC_//' | sort -uV | tail -n 1)"
[[ -n "$GLIBC_MIN" ]] || { echo "error: could not read the glibc version from the gateway" >&2; exit 1; }
echo "needs glibc >= $GLIBC_MIN"

export VERSION
export NFPM_ARCH="$DEB_ARCH"
# nfpm does not expand env vars in `contents[].src` or the dependency lists
sed -e "s|\${STAGE}|$STAGE|g" -e "s|\${GLIBC_MIN}|$GLIBC_MIN|g" "$HERE/nfpm-gateway.yaml" >"$WORK/nfpm.yaml"

has() { case " $FORMATS " in *" $1 "*) return 0 ;; *) return 1 ;; esac; }
for fmt in deb rpm; do
  if has "$fmt"; then (cd "$ROOT" && nfpm package -f "$WORK/nfpm.yaml" -p "$fmt" -t "$DIST/$BASENAME.$fmt"); fi
done
if has archlinux; then
  (cd "$ROOT" && nfpm package -f "$WORK/nfpm.yaml" -p archlinux -t "$DIST/$BASENAME.pkg.tar.zst")
fi

echo "==> done"
ls -lh "$DIST"/kopermail-gateway-* 2>/dev/null || true
