#!/bin/sh
# Build Glyphpaper.saver into the given folder (default: build/), from the same renderer
# as the app (cargo's static library) plus GlyphpaperView.swift. Needs Xcode's command line
# tools for swiftc.
set -e
cd "$(dirname "$0")/.."
OUT="${1:-build}/Glyphpaper.saver"
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cargo build --release --lib
rm -rf "$OUT"
mkdir -p "$OUT/Contents/MacOS" "$OUT/Contents/Resources"
# Frameworks from `cargo rustc --lib --crate-type staticlib -- --print native-static-libs`.
swiftc -swift-version 5 -O -wmo \
  -target "$(uname -m)-apple-macos14.0" \
  -module-name Glyphpaper \
  -emit-executable -Xlinker -bundle -Xlinker -dead_strip \
  -import-objc-header saver/glyphpaper.h \
  saver/GlyphpaperView.swift target/release/libglyphpaper.a \
  -framework ScreenSaver -framework AppKit -framework QuartzCore -framework Metal \
  -framework AVFoundation -framework AVFAudio -framework MediaToolbox -framework CoreMedia \
  -framework CoreAudio -framework CoreVideo -framework ImageIO -framework CoreImage \
  -framework CoreText -framework CoreGraphics -framework CoreData -framework CloudKit \
  -framework UniformTypeIdentifiers -framework ApplicationServices -framework Carbon \
  -framework ServiceManagement -framework Security -framework Foundation -framework CoreFoundation -framework IOKit \
  -lobjc -liconv -lc -lm \
  -o "$OUT/Contents/MacOS/Glyphpaper"
cp saver/thumbnail.png saver/thumbnail@2x.png "$OUT/Contents/Resources/"
strip -x "$OUT/Contents/MacOS/Glyphpaper"   # local symbols: ~half the size
sed "s/VERSION/$VERSION/g" saver/Info.plist > "$OUT/Contents/Info.plist"
codesign --force --sign - "$OUT"
echo "built $OUT"
