#!/bin/sh
# kopermail project - Schelstraete Bart
# https://github.com/bschelst/kopermail
# SPDX-License-Identifier: GPL-3.0-only
#
# Builds kopermail-tui for FreeBSD amd64 on a linux machine, with clang and lld against a
# sysroot of the FreeBSD base (only lib, usr/lib and usr/include are needed).
# Only the tui for now, the gui is not tested on freebsd.
#
# FREEBSD_SYSROOT  the unpacked base, default ~/.local/share/freebsd-sysroot/14.4
#                  make it with: scripts/build-freebsd.sh --sysroot
# FREEBSD_VERSION  the release of the sysroot, default 14.4. A binary of 14.4 runs on
#                  later releases too, not the other way around.
set -eu
repo="$(cd "$(dirname "$0")/.." && pwd)"
version="${FREEBSD_VERSION:-14.4}"
case "$version" in
  [0-9][0-9].[0-9]) ;;
  *) echo "FREEBSD_VERSION must look like 14.4, not $version" >&2; exit 1 ;;
esac
sysroot="${FREEBSD_SYSROOT:-$HOME/.local/share/freebsd-sysroot/$version}"
target=x86_64-unknown-freebsd

if [ "${1:-}" = "--sysroot" ]; then
  mkdir -p "$sysroot"
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' EXIT
  curl -sSfL "https://download.freebsd.org/releases/amd64/$version-RELEASE/base.txz" -o "$tmp/base.txz"
  # the fflags of the archive are unknown to gnu tar, the warning about it is harmless
  tar -xJf "$tmp/base.txz" -C "$sysroot" ./lib ./usr/include ./usr/lib 2>/dev/null
  echo "sysroot in $sysroot"
  exit 0
fi

[ -f "$sysroot/usr/lib/libc.so" ] || {
  echo "no freebsd sysroot in $sysroot, make it with: $0 --sysroot" >&2
  exit 1
}
command -v clang >/dev/null && command -v ld.lld >/dev/null || {
  echo "needs clang and lld" >&2
  exit 1
}
rustup target list --installed | grep -qx "$target" || rustup target add "$target"

ar=ar
for a in llvm-ar llvm-ar-21 llvm-ar-20; do
  command -v "$a" >/dev/null && { ar="$a"; break; }
done

# the c parts (aws-lc, sqlcipher, openssl) through the cc crate. A wrapper and not
# "clang --target ..." in CC, the openssl build takes only the first word of CC
wrap="$sysroot/../bin-$version"
mkdir -p "$wrap"
for c in clang clang++; do
  printf '#!/bin/sh\nexec %s --target=%s --sysroot=%s "$@"\n' "$c" "$target$version" "$sysroot" > "$wrap/$target-$c"
  chmod +x "$wrap/$target-$c"
done
export CC_x86_64_unknown_freebsd="$wrap/$target-clang"
export CXX_x86_64_unknown_freebsd="$wrap/$target-clang++"
export AR_x86_64_unknown_freebsd="$ar"
# linking: clang as driver, lld as linker, the libs of the sysroot
export CARGO_TARGET_X86_64_UNKNOWN_FREEBSD_LINKER=clang
export CARGO_TARGET_X86_64_UNKNOWN_FREEBSD_RUSTFLAGS="-C link-arg=--target=$target$version -C link-arg=--sysroot=$sysroot -C link-arg=-fuse-ld=lld"
export CARGO_INCREMENTAL=0

cd "$repo"
cargo build --release -j 2 --target "$target" -p tui
out="$repo/target/$target/release/kopermail-tui"
file "$out" 2>/dev/null || true
echo "built $out"
