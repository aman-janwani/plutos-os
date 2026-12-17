#!/usr/bin/env bash
# Makes every app icon and launch picture from the brand's drawing (the
# "Heart p", brand/plutos-app-icon.svg). Run it again after a brand change and
# commit what it writes. Needs rsvg-convert (librsvg).
#   mobile/scripts/icons.sh
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

RUST="#8E3B22"; ICE="#F4E6D2"; HAZE="#8CCBEA"
HEART='<path transform="translate(60 45) rotate(-8) scale(1.12)" d="M0 10C-14 0-14-12-6-12-2-12 0-9 0-7 0-9 2-12 6-12 14-12 14 0 0 10Z" fill="#000"/>'

# svg FILE CANVAS BACKGROUND SCALE P-COLOUR MOON-COLOUR: the mark (a 100 unit box) centred on a square.
svg() {
  local off
  off="$(awk -v c="$2" -v s="$4" 'BEGIN { print (c - 100 * s) / 2 }')"
  {
    echo "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 $2 $2\">"
    [ "$3" = none ] || echo "<rect width=\"$2\" height=\"$2\" fill=\"$3\"/>"
    echo "<mask id=\"k\"><rect width=\"100\" height=\"100\" fill=\"#fff\"/>$HEART</mask>"
    echo "<g transform=\"translate($off $off) scale($4)\">"
    echo "<g fill=\"$5\" mask=\"url(#k)\"><rect x=\"16\" y=\"13\" width=\"24\" height=\"84\" rx=\"12\"/><circle cx=\"60\" cy=\"45\" r=\"32\"/></g>"
    echo "<circle cx=\"92\" cy=\"9\" r=\"7.5\" fill=\"$6\"/></g></svg>"
  } >"$1"
}
png() { rsvg-convert -w "$2" -h "$2" "$1" -o "$3"; }

# iPhone and iPad: one full square; the phone rounds it. The store refuses an
# alpha channel, and rsvg-convert writes none for a picture that is all opaque.
ios="$here/ios/Plutos/Images.xcassets"
svg "$tmp/full.svg" 1024 "$RUST" 6 "$ICE" "$HAZE"
png "$tmp/full.svg" 1024 "$ios/AppIcon.appiconset/AppIcon.png"

# The launch screen: the mark alone, on boot black.
svg "$tmp/launch.svg" 100 none 1 "$ICE" "$HAZE"
mkdir -p "$ios/LaunchMark.imageset"
for n in 1 2 3; do png "$tmp/launch.svg" $((96 * n)) "$ios/LaunchMark.imageset/LaunchMark@${n}x.png"; done

# Android: an adaptive icon (108 units, the inner 66 always visible), with the
# one-colour layer themed icons use. The background is a colour.
svg "$tmp/fore.svg" 108 none 0.5 "$ICE" "$HAZE"
svg "$tmp/mono.svg" 108 none 0.5 "#000" "#000"
res="$here/android/app/src/main/res"
for d in mdpi:108 hdpi:162 xhdpi:216 xxhdpi:324 xxxhdpi:432; do
  png "$tmp/fore.svg" "${d#*:}" "$res/mipmap-${d%%:*}/ic_launcher_foreground.png"
  png "$tmp/mono.svg" "${d#*:}" "$res/mipmap-${d%%:*}/ic_launcher_monochrome.png"
done

# Google Play's own icon: 512, a full square (Play rounds it). Play asks for a
# PNG with an alpha channel, so one corner pixel is a hair short of opaque.
sed "s|^<rect .*|<path d=\"M2 0H1024V1024H0V2H2Z\" fill=\"$RUST\"/><rect width=\"2\" height=\"2\" fill=\"$RUST\" fill-opacity=\".99\"/>|" "$tmp/full.svg" >"$tmp/play.svg"
png "$tmp/play.svg" 512 "$here/store/play-icon-512.png"

# Google Play's feature graphic: 1024 x 500, the brand's lockup on boot black.
# (rsvg-convert only loads pictures beside the drawing; x makes up for the empty
# space at the right of the lockup.)
cp "$here/../brand/png/plutos-lockup-on-dark.png" "$tmp/lockup.png"
cat >"$tmp/feature.svg" <<SVG
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 500"><rect width="1024" height="500" fill="#16141A"/>
<image href="lockup.png" x="196" y="162" width="760" height="176"/></svg>
SVG
rsvg-convert -w 1024 -h 500 "$tmp/feature.svg" -o "$here/store/play-feature-1024x500.png"
