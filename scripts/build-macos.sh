#!/usr/bin/env bash
# kopermail project - Schelstraete Bart
# https://github.com/bschelst/kopermail
# SPDX-License-Identifier: GPL-3.0-only
# Build a macOS binary from a crate, Apple Silicon (arm64) by default. Needs Xcode CLT only.
# MACOS_TARGET=x86_64-apple-darwin builds for Intel Macs instead.
# Wraps it in a .app bundle (icon, Info.plist) and zips that for distribution.
# The published artifact is the `.app` zip. There is no in-app Mach-O swap.
#
# Optional signing / notarization when Apple credentials are present:
#   MACOS_CODESIGN_IDENTITY   e.g. "Developer ID Application: …"
#   MACOS_NOTARY_PROFILE      notarytool keychain profile (from `xcrun notarytool store-credentials`)
# Without those env vars the .app is ad-hoc signed (fine for local / internal RC).
#
# Usage: scripts/build-macos.sh [crate-dir, default crates/app] [binary-or-example-name, default: the crate's only binary]
set -euo pipefail
repoRoot="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
crateDir="$(realpath "${1:-$repoRoot/crates/app}")"
binaryName="${2:-}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$repoRoot/target}"
# Keep in sync with .cargo/config.toml. macOS 14 is the minimum: screen and
# window sharing use SCContentSharingPicker. Info.plist's LSMinimumSystemVersion uses it.
deploymentTarget="${MACOSX_DEPLOYMENT_TARGET:-14.0}"
case "$deploymentTarget" in
  *.*.*) deploymentTarget="${deploymentTarget%.0}" ;;
  *.*) ;;
  *) deploymentTarget="$deploymentTarget.0" ;;
esac
deploymentMajor="${deploymentTarget%%.*}"
if ! [[ "$deploymentMajor" =~ ^[0-9]+$ ]] || [ "$deploymentMajor" -lt 14 ]; then
  echo "error: MACOSX_DEPLOYMENT_TARGET=$deploymentTarget, the app needs macOS 14.0 or later" >&2
  exit 1
fi
export MACOSX_DEPLOYMENT_TARGET="$deploymentTarget"
export PATH="$HOME/.cargo/bin:$PATH"
entitlements="$repoRoot/scripts/macos/Kopermail.entitlements"
target="${MACOS_TARGET:-aarch64-apple-darwin}"
case "$target" in
  aarch64-apple-darwin) machoArch="arm64" ;;
  x86_64-apple-darwin) machoArch="x86_64" ;;
  *) echo "error: MACOS_TARGET=$target, expected aarch64-apple-darwin or x86_64-apple-darwin" >&2; exit 1 ;;
esac

rustup target add "$target" >/dev/null

buildArguments=(build --release)
slicePathInTarget="release"
if [ -n "$binaryName" ] && [ -f "$crateDir/examples/$binaryName.rs" ]; then
  buildArguments+=(--example "$binaryName")
  slicePathInTarget="release/examples"
elif [ -n "$binaryName" ]; then
  buildArguments+=(--bin "$binaryName")
fi

# gpui-pre-macos with our patches (html on the pasteboard), see scripts/gpui-macos-patch.sh
macPatched="$("$repoRoot/scripts/gpui-macos-patch.sh")"
(cd "$crateDir" && cargo "${buildArguments[@]}" --target "$target" \
  --config "patch.crates-io.gpui-pre-macos.path=\"$macPatched\"")

sliceDirectory="$CARGO_TARGET_DIR/$target/$slicePathInTarget"
if [ -n "$binaryName" ]; then
  output="$sliceDirectory/$binaryName"
else
  candidates=("$sliceDirectory"/*)
  [ "${#candidates[@]}" -eq 1 ] && [ -f "${candidates[0]}" ] ||
    { echo "more than one binary in $sliceDirectory, pass the name" >&2; exit 1; }
  output="${candidates[0]}"
fi

minos="$(vtool -arch "$machoArch" -show-build "$output" | awk '$1 == "minos" { print $2 }')"
if [ "$minos" != "$MACOSX_DEPLOYMENT_TARGET" ]; then
  echo "error: $machoArch binary targets macOS ${minos:-unknown}, expected $MACOSX_DEPLOYMENT_TARGET" >&2
  exit 1
fi

outputDirectory="$CARGO_TARGET_DIR/$target/release"
mkdir -p "$outputDirectory"

# Wrap the binary in a .app so Finder and the Dock treat it as an application:
# double-clickable and with the icon.
app="$outputDirectory/Kopermail.app"
binary="$(basename "$output")"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$repoRoot/Cargo.toml" | head -1)"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$output" "$app/Contents/MacOS/$binary"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>Kopermail</string>
    <key>CFBundleDisplayName</key>
    <string>Kopermail</string>
    <key>CFBundleIdentifier</key>
    <string>io.github.bschelst.Kopermail</string>
    <key>CFBundleExecutable</key>
    <string>$binary</string>
    <key>CFBundleIconFile</key>
    <string>icon</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>$version</string>
    <key>CFBundleVersion</key>
    <string>$version</string>
    <key>LSMinimumSystemVersion</key>
    <string>$MACOSX_DEPLOYMENT_TARGET</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <!-- without this line macOS ends the app when Dictate opens the microphone -->
    <key>NSMicrophoneUsageDescription</key>
    <string>Dictate types what you say in your mail. The sound stays on this Mac.</string>
    <!-- Finder lists Kopermail under Open With for saved mails (.eml) -->
    <key>CFBundleDocumentTypes</key>
    <array>
        <dict>
            <key>CFBundleTypeName</key>
            <string>E-mail message</string>
            <key>CFBundleTypeRole</key>
            <string>Viewer</string>
            <key>LSHandlerRank</key>
            <string>Alternate</string>
            <key>LSItemContentTypes</key>
            <array>
                <string>com.apple.mail.email</string>
            </array>
        </dict>
    </array>
    <!-- mail links (mailto:) can go to Kopermail, Mail > Settings > Default email reader -->
    <key>CFBundleURLTypes</key>
    <array>
        <dict>
            <key>CFBundleURLName</key>
            <string>Email address</string>
            <key>CFBundleURLSchemes</key>
            <array>
                <string>mailto</string>
            </array>
        </dict>
    </array>
</dict>
</plist>
PLIST

# The app icon from assets/icons, the full set macOS asks for: 16 to 512 and each
# one at @2x, all downscaled from the 1024px one (512@2x is the 1024 itself).
iconset="$(mktemp -d)/kopermail.iconset"
mkdir -p "$iconset"
png="$repoRoot/assets/icons/kopermail-1024.png"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" "$png" --out "$iconset/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  sips -z "$double" "$double" "$png" --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/icon.icns"

# Developer ID signing when a certificate is configured in the build environment;
# otherwise ad-hoc sign the bundle so the CodeDirectory is bound to Info.plist
# (CFBundleIdentifier) instead of leaving the binary linker-signed (which
# breaks TCC matching on Apple Silicon).
if [ -n "${MACOS_CODESIGN_IDENTITY:-}" ]; then
  echo "codesign with $MACOS_CODESIGN_IDENTITY"
  codesign --force --options runtime --timestamp \
    --entitlements "$entitlements" \
    --sign "$MACOS_CODESIGN_IDENTITY" \
    "$app/Contents/MacOS/$binary"
  codesign --force --options runtime --timestamp \
    --entitlements "$entitlements" \
    --sign "$MACOS_CODESIGN_IDENTITY" \
    "$app"
  codesign --verify --deep --strict --verbose=2 "$app"
else
  echo "codesign ad-hoc (-)"
  codesign --force --sign - "$app"
  codesign --verify --deep --strict --verbose=2 "$app"
fi

# ditto keeps the bundle intact (plain zip would not); the result is the .app release asset.
ditto -c -k --keepParent "$app" "$outputDirectory/kopermail-macos.zip"

if [ -n "${MACOS_CODESIGN_IDENTITY:-}" ] && [ -n "${MACOS_NOTARY_PROFILE:-}" ]; then
  echo "notarize with profile $MACOS_NOTARY_PROFILE"
  xcrun notarytool submit "$outputDirectory/kopermail-macos.zip" \
    --keychain-profile "$MACOS_NOTARY_PROFILE" \
    --wait
  xcrun stapler staple "$app"
  # Re-zip after staple so the published .app zip carries the ticket.
  ditto -c -k --keepParent "$app" "$outputDirectory/kopermail-macos.zip"
fi

file "$output"
ls -la "$output" "$app/Contents/MacOS/$binary" \
  "$outputDirectory/kopermail-macos.zip"
