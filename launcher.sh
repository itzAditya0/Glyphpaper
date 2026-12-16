#!/bin/sh
# Shipped inside the app as Contents/Resources/glyphpaper (Homebrew links it onto PATH).
if [ $# -gt 0 ]; then
  echo "glyphpaper takes no arguments: it starts Glyphpaper" >&2
  exit 2
fi
if pgrep -xqU "$(id -u)" Glyphpaper; then
  echo "Glyphpaper is already running: click @ in the menu bar."
  exit 0
fi
# Open the app this script lives in; by bundle ID LaunchServices may pick another copy.
self=$(readlink -f "$0")
case "$self" in
  */Contents/Resources/glyphpaper) exec open "${self%/Contents/Resources/glyphpaper}" ;;
  *) exec open -b dev.glyphpaper.app ;;
esac
