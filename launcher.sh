#!/bin/sh
# Shipped inside the app as Contents/Resources/glyphpaper (Homebrew links it onto PATH).
if pgrep -xq Glyphpaper; then
  echo "Glyphpaper is already running: click @ in the menu bar."
  exit 0
fi
exec open -b dev.glyphpaper.app
