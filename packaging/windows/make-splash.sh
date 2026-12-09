#!/usr/bin/env bash
# kopermail project - Schelstraete Bart
# https://github.com/bschelst/kopermail
# SPDX-License-Identifier: GPL-3.0-only
#
# Makes the two splash images the windows installer shows while it installs: the
# logo with the name, dark like the app. Needs ImageMagick and IBM Plex Sans.
# Run it again after a change of the logo; the pngs are in git, CI does not run it.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
icons="$(cd "$here/../../assets/icons" && pwd)"
font_dir=/usr/share/fonts/truetype/ibm-plex
bold="$font_dir/IBMPlexSans-SemiBold.ttf"
regular="$font_dir/IBMPlexSans-Regular.ttf"
for f in "$bold" "$regular"; do
  [[ -f "$f" ]] || { echo "font missing: $f" >&2; exit 1; }
done

bg='#161616'
line='#2b2b2b'
accent='#e07b53'
muted='#8a8a8a'

# $1 logo png, $2 title, $3 out
splash() {
  local logo="$1" title="$2" out="$3"
  magick -size 660x300 "xc:$bg" \
    -fill none -stroke "$line" -strokewidth 1 -draw "rectangle 0,0 659,299" \
    -stroke none -fill "$accent" -draw "rectangle 0,0 5,299" \
    \( "$logo" -resize 128x128 \) -geometry +56+70 -composite \
    -font "$bold" -pointsize 40 -fill '#f2f2f2' -annotate +212+132 "$title" \
    -font "$regular" -pointsize 17 -fill "$muted" -annotate +214+170 "Installing, one moment..." \
    -strip "$out"
  echo "made $out"
}

splash "$icons/kopermail-256.png" "Kopermail" "$here/splash-kopermail.png"
splash "$icons/kopermail-gateway-256.png" "Kopermail Gateway" "$here/splash-gateway.png"
