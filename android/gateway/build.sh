#!/bin/sh
# kopermail project - Schelstraete Bart
# https://github.com/bschelst/kopermail
# SPDX-License-Identifier: GPL-3.0-only
#
# Builds the android gateway without gradle: the rust gateway (crates/gateway-jni) with
# cargo-ndk, then aapt2, javac, d8 and apksigner of the android sdk.
# ANDROID_ABIS picks the phones (default arm64 phones and the x86_64 emulator),
# SKIP_RUST=1 keeps the libraries of the last build.
set -eu

sdk="${ANDROID_SDK_ROOT:?set ANDROID_SDK_ROOT}"
build_tools="${ANDROID_BUILD_TOOLS:-36.1.0}"
platform="${ANDROID_PLATFORM:-android-36}"
root=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
repo="$root/../.."
out="$root/build"
abis="${ANDROID_ABIS:-arm64-v8a x86_64}"
# 30: BiometricPrompt with "fingerprint or pin" (the switch on the main screen)
min_sdk=30
libs="$repo/target/android-libs"

if [ "${SKIP_RUST:-0}" != 1 ]; then
  export ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-$(ls -d "$sdk"/ndk/* | sort -V | tail -1)}"
  targets=""
  for abi in $abis; do targets="$targets -t $abi"; done
  # -j 2: the laptop must stay usable while it builds
  (cd "$repo" && CARGO_BUILD_JOBS=2 cargo ndk $targets -P $min_sdk -o "$libs" \
    build --release -j 2 -p gateway-jni)
fi
classes="$out/classes"
res="$out/res"

rm -rf "$out"
mkdir -p "$classes" "$out/gen" "$out/apk" "$out/dex" "$res/drawable"
cp "$root/../../assets/icons/kopermail-gateway-128.png" \
  "$res/drawable/kopermail_gateway.png"
# own resources (res/xml: no backup, no transfer to a other phone)
cp -r "$root/src/main/res/." "$res/"

"$sdk/build-tools/$build_tools/aapt2" compile \
  --dir "$res" -o "$out/resources.zip"

# KOPERMAIL_VERSION (ci, from the tag, like 0.4.33 or 0.5.0-rc.1) overrides the version of
# the manifest. The code is major*1000000 + minor*1000 + patch, so it goes up with every release.
# It was *10000 and *100: 0.4.131 was refused then, and 531 would be over 0.5.0
version_args=""
if [ -n "${KOPERMAIL_VERSION:-}" ]; then
  core="${KOPERMAIL_VERSION%%-*}"
  # no leading zeros (sh reads 08 as octal), no spaces: it goes in unquoted below
  n='(0|[1-9][0-9]{0,2})'
  echo "$core" | grep -Eq "^(0|[1-9][0-9]{0,2})\.$n\.$n\$" &&
    echo "$KOPERMAIL_VERSION" | grep -Eq '^[0-9.]+(-[0-9A-Za-z.]+)?$' || {
    echo "KOPERMAIL_VERSION $KOPERMAIL_VERSION is not like 1.2.3 or 1.2.3-rc.1" >&2; exit 1; }
  IFS=. read -r major minor patch <<EOF
$core
EOF
  code=$((major * 1000000 + minor * 1000 + patch))
  version_args="--version-name $KOPERMAIL_VERSION --version-code $code --replace-version"
fi

# shellcheck disable=SC2086 # version_args are more words on purpose
"$sdk/build-tools/$build_tools/aapt2" link $version_args \
  --manifest "$root/src/main/AndroidManifest.xml" \
  --min-sdk-version $min_sdk \
  --target-sdk-version 36 \
  -I "$sdk/platforms/$platform/android.jar" \
  -R "$out/resources.zip" \
  --java "$out/gen" \
  -o "$out/apk/base.apk"

javac -source 8 -target 8 -Xlint:all -Xlint:-options -Werror \
  -cp "$sdk/platforms/$platform/android.jar" \
  -d "$classes" \
  "$out/gen/org/kopermail/gateway/R.java" \
  "$root"/src/main/java/org/kopermail/gateway/*.java

jar cf "$out/classes.jar" -C "$classes" .

"$sdk/build-tools/$build_tools/d8" \
  --lib "$sdk/platforms/$platform/android.jar" \
  --output "$out/dex" "$out/classes.jar"

cd "$out/apk"
unzip -q -o base.apk
rm -f base.apk
cp "$out/dex/classes.dex" .
for abi in $abis; do
  so="$libs/$abi/libgateway_jni.so"
  [ -f "$so" ] || { echo "missing $so, build without SKIP_RUST" >&2; exit 1; }
  mkdir -p "lib/$abi"
  cp "$so" "lib/$abi/"
done
rm -f "$root/build/kopermail-gateway-unsigned.apk"
# Android 11+ requires resources.arsc to be stored, not deflated, and aligned.
zip -q -r "$root/build/kopermail-gateway-unsigned.apk" . -x resources.arsc
zip -q -0 "$root/build/kopermail-gateway-unsigned.apk" resources.arsc
"$sdk/build-tools/$build_tools/zipalign" -f 4 \
  "$root/build/kopermail-gateway-unsigned.apk" \
  "$root/build/kopermail-gateway-aligned.apk"
apksigner="$sdk/build-tools/$build_tools/apksigner"
[ -x "$apksigner" ] || { echo "no apksigner in build-tools $build_tools" >&2; exit 1; }
# a release: KOPERMAIL_KEYSTORE plus KOPERMAIL_KS_PASS (the password from the
# environment, so it is not in the process list). Else the debug key, only for testing:
# that key is not secret, everybody can sign a apk that android takes as a update of it
if [ -n "${KOPERMAIL_KEYSTORE:-}" ]; then
  [ -f "$KOPERMAIL_KEYSTORE" ] || { echo "KOPERMAIL_KEYSTORE $KOPERMAIL_KEYSTORE not found" >&2; exit 1; }
  [ -n "${KOPERMAIL_KS_PASS:-}" ] || { echo "KOPERMAIL_KS_PASS is not set" >&2; exit 1; }
  "$apksigner" sign --ks "$KOPERMAIL_KEYSTORE" --ks-pass env:KOPERMAIL_KS_PASS \
    --out "$root/build/kopermail-gateway.apk" "$root/build/kopermail-gateway-aligned.apk"
  echo "built $root/build/kopermail-gateway.apk (release key)"
else
  debug_keystore="${ANDROID_DEBUG_KEYSTORE:-$HOME/.android/debug.keystore}"
  [ -f "$debug_keystore" ] || { echo "no keystore: set KOPERMAIL_KEYSTORE or make $debug_keystore" >&2; exit 1; }
  "$apksigner" sign --ks "$debug_keystore" --ks-pass pass:android --key-pass pass:android \
    --out "$root/build/kopermail-gateway.apk" "$root/build/kopermail-gateway-aligned.apk"
  echo "built $root/build/kopermail-gateway.apk"
  echo "WARNING: signed with the debug key, for testing only, not for a release" >&2
fi

