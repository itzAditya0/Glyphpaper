#!/bin/sh
# Build build/Glyphpaper.app (release, ad-hoc signed).
set -e
cd "$(dirname "$0")"
cargo build --release
APP=build/Glyphpaper.app
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS"
cp target/release/glyphpaper "$APP/Contents/MacOS/Glyphpaper"
cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Glyphpaper</string>
  <key>CFBundleIdentifier</key><string>dev.glyphpaper.app</string>
  <key>CFBundleExecutable</key><string>Glyphpaper</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF
# The screen saver travels inside the app; the panel installs it.
./saver/build.sh "$APP/Contents/Resources"
codesign --force --sign - "$APP"
echo "built $APP"
