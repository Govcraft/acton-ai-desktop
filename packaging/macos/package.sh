#!/usr/bin/env bash
# Packs the macOS app: a .dmg that holds the app bundle.
#
# Usage: packaging/macos/package.sh BINARY VERSION NOTICES OUT_DIR
#
#   VERSION  as the tag has it, without the v: 0.1.0 or 0.1.0-rc.1
#   NOTICES  the licenses of the crates in the app, from cargo-about
#
# The bundle has an ad hoc signature, which names nobody. Without one that
# covers the whole bundle, macOS calls a downloaded app damaged and offers no
# way to open it. With one, the person can allow it under Privacy & Security.
# A Developer ID and notarization would end that question.
set -euo pipefail

binary=$1
version=$2
notices=$3
out=$4
root=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$out"

name=acton-ai-desktop
case $(uname -m) in
  arm64) chip=apple-silicon ;;
  x86_64) chip=intel ;;
  *) echo "no package for $(uname -m)" >&2; exit 1 ;;
esac

# Whoever reports a fault goes by what the app says of itself.
if [ "$("$binary" --version)" != "$name $version" ]; then
  echo "error: this is not $version: $("$binary" --version)" >&2
  exit 1
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

app="$work/dmg/Acton AI.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m755 "$binary" "$app/Contents/MacOS/$name"
sed "s/<string>VERSION</<string>${version%%-*}</" \
  "$root/packaging/macos/Info.plist" >"$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"

icons=$work/$name.iconset
mkdir "$icons"
for size in 16 32 128 256 512; do
  cp "$root/packaging/icons/icon-$size.png" "$icons/icon_${size}x$size.png"
  cp "$root/packaging/icons/icon-$((size * 2)).png" "$icons/icon_${size}x$size@2x.png"
done
iconutil --convert icns --output "$app/Contents/Resources/$name.icns" "$icons"

cp "$root/LICENSE" "$app/Contents/Resources/LICENSE"
cp "$root/assets/fonts/OFL.txt" "$app/Contents/Resources/IBM-Plex-OFL.txt"
cp "$notices" "$app/Contents/Resources/THIRD-PARTY-LICENSES.txt"

codesign --force --sign - "$app"
codesign --verify --strict --verbose=2 "$app"

ln -s /Applications "$work/dmg/Applications"
image=$out/$name-$version-macos-$chip.dmg
# hdiutil says "Resource busy" now and then on a busy machine.
for try in 1 2 3; do
  if hdiutil create -volname "Acton AI" -srcfolder "$work/dmg" -fs HFS+ \
    -format UDZO -ov "$image"; then
    break
  fi
  [ "$try" -lt 3 ]
  sleep 5
done
ls -l "$image"
