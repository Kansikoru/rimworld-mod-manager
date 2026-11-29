#!/bin/sh
# Packs the macOS build for a release: RimWorldModManager.app in a .zip.
#
#   packaging/macos/package.sh <version> <output folder> <binary> [<second binary>]
#
# With two binaries (Apple Silicon and Intel) they become one universal program (lipo).
# Runs on a Mac (GitHub Actions macos-latest): it needs lipo, sips, iconutil, codesign and
# ditto, which come with macOS.
#
# The app is signed ad hoc (`codesign --sign -`): no Apple Developer account, but macOS on
# Apple Silicon refuses to run an arm64 program with no signature at all. Gatekeeper still
# asks on the first start, since the signature isn't Apple's.
set -eu

version=$1
out=$2
shift 2
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
mkdir -p "$out"
out=$(cd "$out" && pwd)

app="$out/RimWorldModManager.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"

# The program: one binary as it is, two glued into a universal one.
if [ $# -ge 2 ]; then
    lipo -create "$1" "$2" -output "$app/Contents/MacOS/RimWorldModManager"
else
    cp "$1" "$app/Contents/MacOS/RimWorldModManager"
fi
chmod 755 "$app/Contents/MacOS/RimWorldModManager"
lipo -info "$app/Contents/MacOS/RimWorldModManager"

sed "s/__VERSION__/$version/g" "$here/Info.plist" > "$app/Contents/Info.plist"

# AppIcon.icns from the 256 px icon: every size macOS asks for, made with sips.
iconset="$out/AppIcon.iconset"
rm -rf "$iconset"
mkdir -p "$iconset"
# The names iconutil takes: icon_<size>x<size>.png and its @2x (twice the pixels).
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" "$repo/assets/icon.png" --out "$iconset/icon_${size}x${size}.png" >/dev/null
    if [ "$size" -lt 512 ]; then
        double=$((size * 2))
        sips -z "$double" "$double" "$repo/assets/icon.png" --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
    fi
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/AppIcon.icns"
rm -rf "$iconset"

cp "$repo/LICENSE" "$app/Contents/Resources/LICENSE"
cp "$repo/assets/fonts/OFL.txt" "$app/Contents/Resources/Montserrat-OFL.txt"

codesign --force --deep --sign - "$app"
codesign --verify --verbose "$app"

# ditto keeps the run permissions, links and metadata of the bundle (zip would not).
zip="$out/RimWorldModManager-$version-macos.zip"
rm -f "$zip"
ditto -c -k --sequesterRsrc --keepParent "$app" "$zip"
rm -rf "$app"
cd "$out"
shasum -a 256 "$(basename "$zip")" > "RimWorldModManager-$version-macos.sha256"
ls -la "$out"
