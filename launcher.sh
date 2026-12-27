#!/bin/sh
# Shipped inside the app as Contents/Resources/glyphpaper (Homebrew links it onto PATH).
# The app this script lives in; by bundle ID LaunchServices may pick another copy.
self=$(readlink -f "$0")
app=${self%/Contents/Resources/glyphpaper}
# Commands (`glyphpaper set cat.gif`) are handled by the app's own binary: src/control.rs.
if [ $# -gt 0 ]; then
  exec "$app/Contents/MacOS/Glyphpaper" "$@"
fi
if pgrep -xqU "$(id -u)" Glyphpaper; then
  echo "Glyphpaper is already running: click @ in the menu bar, or see glyphpaper --help."
  exit 0
fi
exec open "$app"
