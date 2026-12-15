#!/bin/sh
# Shipped inside the app as Contents/Resources/glyphpaper (Homebrew links it onto PATH).
if pgrep -xq Glyphpaper; then
  echo "Glyphpaper is already running: click @ in the menu bar."
  exit 0
fi
# Open the app this script lives in; by bundle ID LaunchServices may pick another copy.
self=$(readlink -f "$0")
case "$self" in
  */Contents/Resources/glyphpaper) exec open "${self%/Contents/Resources/glyphpaper}" ;;
  *) exec open -b dev.glyphpaper.app ;;
esac
