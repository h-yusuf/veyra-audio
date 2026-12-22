#!/bin/sh
# Build "Veyra Audio.app" (Apple Silicon, release) and a DMG into dist/.
# Usage: ./scripts/package.sh
set -eu
cd "$(dirname "$0")/.."

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
APP="dist/Veyra Audio.app"
STAGE=dist/dmg
DMG="dist/VeyraAudio-$VERSION-arm64.dmg"

cargo build --release --locked --target aarch64-apple-darwin

rm -rf "$APP" "$STAGE" dist/VeyraAudio.iconset "$DMG"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$STAGE"

cp target/aarch64-apple-darwin/release/veyra-audio "$APP/Contents/MacOS/veyra-audio"
cp Info.plist "$APP/Contents/Info.plist"
cp LICENSE "$APP/Contents/Resources/LICENSE.txt"
printf 'APPL????' > "$APP/Contents/PkgInfo"

# Original icon, drawn by the app itself.
"$APP/Contents/MacOS/veyra-audio" --write-iconset dist/VeyraAudio.iconset
iconutil -c icns dist/VeyraAudio.iconset -o "$APP/Contents/Resources/VeyraAudio.icns"
rm -rf dist/VeyraAudio.iconset

# Ad-hoc signature (required on Apple Silicon). For distribution to other Macs
# without Gatekeeper prompts, sign with a Developer ID identity and notarize.
codesign --force --sign - --timestamp=none "$APP"
codesign --verify --deep --strict "$APP"

cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
hdiutil create -quiet -volname "Veyra Audio" -srcfolder "$STAGE" -ov -format UDZO "$DMG"
rm -rf "$STAGE"

echo "App: $APP ($(lipo -archs "$APP/Contents/MacOS/veyra-audio"), $(du -sh "$APP" | cut -f1))"
echo "DMG: $DMG ($(du -h "$DMG" | cut -f1))"
