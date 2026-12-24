#!/bin/bash
# Packages the Intel and Apple silicon builds into one app, in dist/release/*.dmg.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
out=dist/release
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$out"

app="$work/dmg/HexaNotes.app/Contents"
mkdir -p "$app/MacOS" "$app/Resources" "$work/icon.iconset"
lipo -create -output "$app/MacOS/hexanotes" \
  target/aarch64-apple-darwin/release/hexanotes target/x86_64-apple-darwin/release/hexanotes
for size in 16 32 128 256; do
  sips -z $size $size web/icon-512.png --out "$work/icon.iconset/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  sips -z $double $double web/icon-512.png --out "$work/icon.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$work/icon.iconset" -o "$app/Resources/icon.icns"
cp assets/fonts/Inter-LICENSE.txt "$app/Resources"
cat > "$app/Info.plist" <<END
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>HexaNotes</string>
  <key>CFBundleDisplayName</key><string>HexaNotes</string>
  <key>CFBundleIdentifier</key><string>app.hexanotes</string>
  <key>CFBundleExecutable</key><string>hexanotes</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
END
plutil -lint "$app/Info.plist"
# An ad-hoc signature: required to run on Apple silicon, but not a verified developer.
codesign --force --sign - "$work/dmg/HexaNotes.app"
codesign --verify --strict "$work/dmg/HexaNotes.app"
ln -s /Applications "$work/dmg/Applications"
hdiutil create -quiet -volname HexaNotes -srcfolder "$work/dmg" -format UDZO "$out/HexaNotes-$version-macos-universal.dmg"
