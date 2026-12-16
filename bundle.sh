#!/bin/sh
# Build build/Glyphpaper.app (release, ad-hoc signed).
# `./bundle.sh release` builds a universal app and build/Glyphpaper-<version>.zip.
set -e
cd "$(dirname "$0")"
case "$1" in
  ""|release) ;;
  *) echo "usage: $0 [release]" >&2; exit 1 ;;
esac
APP=build/Glyphpaper.app
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
mkdir -p build
if [ "$1" = release ]; then
  cargo build --release --target aarch64-apple-darwin
  # The x86_64 link autolinks @rpath/libswiftCoreMedia.dylib with no LC_RPATH; point it at the system Swift libs.
  RUSTFLAGS="-C link-arg=-Wl,-rpath,/usr/lib/swift" cargo build --release --target x86_64-apple-darwin
  lipo -create target/aarch64-apple-darwin/release/glyphpaper \
    target/x86_64-apple-darwin/release/glyphpaper -output build/Glyphpaper.bin
else
  cargo build --release
  cp target/release/glyphpaper build/Glyphpaper.bin
fi
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
mv build/Glyphpaper.bin "$APP/Contents/MacOS/Glyphpaper"
install -m 755 launcher.sh "$APP/Contents/Resources/glyphpaper"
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
if [ "$1" = release ]; then
  ZIP=build/Glyphpaper-$VERSION.zip
  rm -f "$ZIP"
  ditto -c -k --norsrc --keepParent "$APP" "$ZIP"
  echo "sha256 $(shasum -a 256 "$ZIP" | cut -d' ' -f1)  $ZIP"
fi
