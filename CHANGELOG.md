# Changelog

What changed for people using Glyphpaper. Full notes and downloads are on the [releases page](https://github.com/itzAditya0/Glyphpaper/releases).

## 1.0.2 (2026-12-31)

- A video no longer freezes for good when macOS briefly can't read it, and a wallpaper that won't open when a display comes back is tried again instead of being turned off.
- **[ stop ]** gives your original wallpaper back on your other Spaces too, when you next visit them.
- Setting or adding a file that's already in the list no longer adds a second copy.

## 1.0.1 (2026-12-27)

- Click **settings** in the panel to fold that section away. It stays that way until you open it again.
- **saver** shows your choice as soon as you click. It used to keep the old one lit for the few seconds macOS takes to switch.
- The panel no longer runs off the bottom of the screen when the wallpaper list is long: the settings scroll instead.

## 1.0.0 (2026-12-27)

- Terminal commands: `glyphpaper set`, `add`, `next`, `pause`, `resume`, `stop` and `status`.
- Color themes: green phosphor, amber, white, or your macOS accent color.
- Right-click **@** to pause, show the next wallpaper, pause on battery, or quit.

## 0.9.2 (2026-12-27)

- Settings that can't be read are kept aside, with a message, instead of being overwritten.
- If Glyphpaper is your screen saver, it updates along with the app.
- Two identical monitors keep separate settings.
- Changing the text size on a video no longer makes the app wait.

## 0.9.1 (2026-12-27)

- Videos no longer play 3-4x too fast after the display sleeps or drawing stalls.

## 0.9.0 (2026-12-19)

- FAQ, `llms.txt` and `AGENTS.md`. The app is the same as 0.8.0.

## 0.8.0 (2026-12-16)

- Your wallpapers as the macOS screen saver (Apple silicon only).
- A lighter CRT glow, and video decoded only as large as it needs to be.

## 0.7.0 (2026-12-16)

- Install and update with Homebrew, and start the app by typing `glyphpaper`.
- One download for Apple silicon and Intel Macs.

## 0.6.0 (2026-12-15)

- Smart framing keeps a picture's subject whole on any screen shape.
- Auto tone picks levels for each picture.
- Several wallpapers per display, changing on a timer, in order or shuffled.
- CRT glow.

## 0.5.0 (2026-12-15)

- First version: photos, GIFs and videos as live ASCII wallpapers, with Decode and Terminal print transitions and separate settings per display.
