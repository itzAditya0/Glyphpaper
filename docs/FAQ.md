# Glyphpaper FAQ

Glyphpaper is a free, open-source macOS app that turns any photo, GIF or video into a live ASCII-art wallpaper. See the [README](../README.md) for the full tour.

## Getting started

### How do I make an ASCII-art wallpaper on my Mac?

Install Glyphpaper with Homebrew:

```sh
brew install --cask itzAditya0/tap/glyphpaper
```

Type `glyphpaper` in Terminal (or open it from Applications), click the **@** in the menu bar, drop a photo, GIF or video on the preview, and press **[ set ]**. Your desktop becomes that picture drawn in characters, and it keeps moving if it's a GIF or video.

### How do I set a video or GIF as my wallpaper on macOS?

macOS only plays Apple's own moving wallpapers. Glyphpaper plays your mp4, mov, m4v and animated GIF files on the desktop, as ASCII art, muted and looping. Pick the file in the menu-bar panel and press **[ set ]**.

### Is Glyphpaper free? Is it safe?

Yes, it's free and open source under GPL-3.0. It makes no network connections and has no tracking or account. The code is all in this repository.

### Which Macs does it run on?

macOS 14 (Sonoma) or later, on Apple silicon and Intel Macs. The screen saver works on Apple silicon only, for now.

### I installed it. Where is it?

In the menu bar, as **@**. Glyphpaper has no Dock icon and no window until you click it. The panel also opens by itself the first time.

### macOS says the app can't be opened.

Glyphpaper isn't notarized by Apple. The Homebrew cask clears the quarantine flag for you. If you downloaded the zip from Releases by hand, open System Settings → Privacy & Security and allow Glyphpaper there.

## Using it

### Can each monitor have its own wallpaper?

Yes. Each display gets a tab in the panel with its own files and settings, even two identical monitors.

### Can it change wallpapers on a timer?

Yes. Every file you set joins that display's **wallpapers** list. With two or more, **change** picks how often the next one comes up (every 5, 15 or 30 minutes, hourly, every 6 hours, daily, or any number of minutes), and **shuffle** randomises the order.

### Can I control it from the Terminal?

Yes. `glyphpaper set cat.gif` shows a file, and `add`, `next`, `pause`, `resume`, `stop` and `status` do the rest. They act on every display unless you add `--display <n>`. `glyphpaper --help` lists them all.

### Can the text be one color, like an old terminal?

Yes. Set **color** in the panel to green phosphor, amber, white or your macOS accent color. Turn on **glow** for the full CRT look. Pictures with clear light and dark areas work best: a single color can't show two colors that are equally bright.

### How do I pause it?

Right-click the **@** and choose **Pause**, or type `glyphpaper pause`. **Pause on Battery** in the same menu does it for you whenever the Mac is unplugged.

### Which fonts can I use?

Any monospace font installed on your Mac. Glyphpaper measures how much ink each character really has in that font and re-sorts its 70-character ramp to match.

### Does a phone photo or square album cover work on a wide screen?

Yes. With **shape** on **auto**, Glyphpaper finds the subject and crops only empty background. Where bars can't be avoided, they match the picture's background colour.

### Can Glyphpaper be my screen saver?

Yes, on Apple silicon. Set **saver** to **on** in the panel and each display shows its own wallpaper as the screen saver. **off** puts back the screen saver you had.

### Does the lock screen show it?

The lock screen and Mission Control show a still ASCII frame of your wallpaper. macOS doesn't allow animation there.

### How do I get my old wallpaper back?

Press **[ stop ]** on each display. Glyphpaper keeps a backup of your original wallpaper, so this works even if you've moved that file since. If you use several Spaces, the others change back when you next visit them while Glyphpaper is running.

## Performance

### Does it drain the battery or heat up the Mac?

It's built to cost little. It renders on the GPU with Metal, decodes video only as large as the glyph grid needs, pauses playback while the desktop is covered, and uses no GPU for a still photo once its transition ends. To save more, right-click **@** and turn on **Pause on Battery**. The CRT glow costs a little more, so leave **glow** off if you want the lightest setting.

## Comparisons

### Is it like Wallpaper Engine for Mac?

It's a live-wallpaper app for macOS, but with one look: everything is drawn as coloured ASCII characters. It's free and open source, needs no Steam account, and plays your own files.

### How is it different from an ASCII-art converter?

Converters turn an image into a text file or a picture. Glyphpaper renders live on your desktop at your display's resolution, re-draws when you change the font or size, plays video and GIFs, and changes wallpapers on a schedule.

## Updating and removing

### How do I update?

```sh
brew upgrade --cask glyphpaper
```

Homebrew closes Glyphpaper before upgrading; type `glyphpaper` to start it again if it doesn't come back. If Glyphpaper is your screen saver, that updates too the next time the app starts.

### How do I uninstall?

Press **[ stop ]** on each display (with several Spaces, then visit each for a few seconds), set **saver** to **off** if you used it, turn off **launch at login**, then **quit**. Then:

```sh
brew uninstall --cask --zap glyphpaper
```

`--zap` also removes the settings, the copies of your media, the exported stills, the backup of your original wallpaper and the installed screen saver.

## Building from source

### How do I build it myself?

You need macOS 14+, the Xcode Command Line Tools, [rustup](https://rustup.rs) and git 2.42 or later (the repository uses SHA-256 commit IDs).

```sh
git clone https://github.com/itzAditya0/Glyphpaper.git && cd Glyphpaper
./bundle.sh && open build/Glyphpaper.app
```

### Will it run on Linux or Windows?

Not today. All macOS-specific code lives in `src/platform/`, so a port would add a sibling module there. Contributions are welcome.
