<p align="center">
  <img src="docs/banner.png" alt="glyphpaper, written in ASCII characters by Glyphpaper itself" width="100%">
</p>

<h3 align="center">Your wallpaper, typed out in living characters.</h3>

<p align="center">
  Turn any photo, GIF or video into a live ASCII-art wallpaper on macOS.<br>
  GPU-rendered, per display, and quiet when you're not looking.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/macOS-14%2B-000?style=for-the-badge&logo=apple&logoColor=white" alt="macOS 14+">
  <img src="https://img.shields.io/badge/Rust-wgpu%20%C2%B7%20Metal-b7410e?style=for-the-badge&logo=rust&logoColor=white" alt="Rust, wgpu on Metal">
  <img src="https://img.shields.io/badge/license-GPL--3.0-7b61ff?style=for-the-badge" alt="GPL-3.0">
</p>

<p align="center">
  <a href="#install"><b>Install</b></a> ·
  <a href="#from-the-terminal"><b>Terminal</b></a> ·
  <a href="#what-it-does"><b>What it does</b></a> ·
  <a href="#controls"><b>Controls</b></a> ·
  <a href="#how-it-works"><b>How it works</b></a> ·
  <a href="docs/FAQ.md"><b>FAQ</b></a>
</p>

<p align="center">
  <img src="docs/demo.gif" alt="A macOS desktop whose wallpaper plays GIFs as ASCII art and switches between them with Glyphpaper's transitions" width="100%">
</p>

<p align="center"><sub>Every frame on this page was drawn by Glyphpaper's own renderer. Nothing is mocked up.</sub></p>

## Install

```sh
brew install --cask itzAditya0/tap/glyphpaper
```

Then type `glyphpaper` in Terminal to start it, or open it from Applications. Update with `brew upgrade --cask glyphpaper`. Homebrew closes Glyphpaper before upgrading; start it again with `glyphpaper` if it doesn't come back. If Glyphpaper is your screen saver, that updates too the next time the app starts.

Glyphpaper isn't notarized by Apple, so the cask clears macOS's quarantine flag; if you download the zip by hand, allow it in System Settings → Privacy & Security. If you built Glyphpaper yourself before, quit it and delete the old `/Applications/Glyphpaper.app` first (your settings stay), or add `--force` to `brew install --cask`.

Or build it yourself:

```sh
git clone https://github.com/itzAditya0/Glyphpaper.git && cd Glyphpaper
./bundle.sh && open build/Glyphpaper.app
```

You need:

- macOS 14 (Sonoma) or later
- the Xcode Command Line Tools (`xcode-select --install`). Full Xcode isn't needed.
- [rustup](https://rustup.rs). The Rust version pinned in `rust-toolchain.toml` installs itself on the first build.
- git 2.42 or later, because this repository uses SHA-256 commit IDs

`bundle.sh` builds `build/Glyphpaper.app` and signs it for your own Mac only. Move it to `/Applications` to keep it, and do that before turning on **launch at login**, because macOS remembers where the app was when you turned it on.

> [!TIP]
> **Look up.** Glyphpaper lives in your menu bar as **@**. It has no window and no Dock icon. Click the @, pick a file, press **[ set ]**.

## From the Terminal

```sh
glyphpaper set cat.gif       # show it now, starting the app if needed
glyphpaper add *.jpg         # more for the list
glyphpaper next              # the next one in the list
glyphpaper pause             # hold still; `resume` plays again
glyphpaper stop              # your original wallpaper back
glyphpaper status            # your displays and what they show
```

These act on every display. Add `--display 2` to `set`, `add`, `next` or `stop` for just one, numbered as in `status`. See `glyphpaper --help`.

<p align="center">
  <img src="docs/themes.gif" alt="glyphpaper set typed out three times, printing a wallpaper in green, then amber, then the picture's own colors" width="80%">
</p>

## What it does

<table>
  <tr>
    <td width="33%"><img src="docs/card-decode.gif" alt="Decode transition: glyphs scramble and lock onto the next picture"></td>
    <td width="33%"><img src="docs/card-print.gif" alt="Terminal print transition: a command is typed and the picture prints row by row"></td>
    <td width="33%"><img src="docs/card-fonts.gif" alt="The same picture in Menlo, PT Mono, Courier New and Andale Mono"></td>
  </tr>
  <tr>
    <td valign="top"><b>Decode.</b> Every cell scrambles through random glyphs, then locks onto the new picture.</td>
    <td valign="top"><b>Terminal print.</b> Types <code>$ glyphpaper set &lt;file&gt;</code>, then prints your wallpaper row by row.</td>
    <td valign="top"><b>Any monospace font.</b> The glyph ramp is re-sorted by how much ink each character really has in that font.</td>
  </tr>
</table>

Each time you press set, one of the two transitions is picked at random, and both start from the wallpaper you have now.

### Every pixel becomes a glyph

<p align="center">
  <img src="docs/wipe.gif" alt="A slider wipes between a cat video and the same video drawn in glyphs" width="80%">
</p>

The screen is cut into character cells. Each cell's average brightness picks a glyph from Paul Bourke's 70-character ramp, re-sorted for your font, and the cell's own color tints it:

```text
 .'`^",:;Il!i><~+_-?][}{1)(|\/tfjrxnuvczXYUJCLQ0OZmwqpdbkhao*#MW&8%B@$
 dark ─────────────────────────────────────────────────────────── bright
```

### And it behaves like a wallpaper

- **Photos, GIFs and videos.** jpg, png, heic, webp, tiff and bmp photos; animated GIFs; mp4, mov and m4v videos, muted, looping, and upright even when shot on a phone.
- **One wallpaper per display**, each with its own files and settings.
- **Any picture fits.** A phone wallpaper or album cover on a wide screen keeps its subject whole: Glyphpaper finds the subject and crops only empty background, and where bars can't be avoided they match the picture's background and its edges fade into them. Videos and GIFs are read across their whole length, so a subject that moves stays in frame.
- **Tuned per picture.** Auto tone reads each picture's levels, so dark film stills, neon album art and busy illustrations all use the full glyph ramp.
- **Several wallpapers, changing on their own.** Keep a list per display and change every 5 minutes to every day, or any number of minutes, in order or shuffled.
- **Costs almost nothing.** Video is decoded only as large as the glyph grid needs (the hardware decoder does the shrinking), the CRT glow is lit at half resolution, playback pauses while the desktop is covered, and a still photo uses no GPU once its transition ends.
- **Screen saver too.** One switch makes your wallpapers the macOS screen saver, each display showing its own, and turning it off puts your old screen saver back. Apple silicon Macs only, for now.
- **Color themes.** Glyphs take the picture's own colors, or all one: green phosphor, amber, white, or your macOS accent color.
- **Pause anytime.** Right-click **@** to pause, or to pause by itself on battery.
- **Lock screen matches.** It also sets a still ASCII frame as your real wallpaper, for the lock screen and Mission Control.
- **Undo anytime.** **[ stop ]** puts your original wallpaper back, even if you've moved that file since.
- **Launch at login** restores everything when you sign in.
- **Offline.** No network access and no tracking.

## Controls

Everything lives in the menu-bar panel, which follows your macOS accent color.

1. Click **@** in the menu bar. The panel also opens by itself the first time.
2. If you have more than one display, pick its tab at the top.
3. Drop a file on the preview, or click the preview to choose one.
4. Adjust the settings below. The preview updates as you go. Click **settings** to fold them away or bring them back.
5. Press **[ set ]** or Enter.

Every file you set joins that display's **wallpapers** list. **+ add** (or dropping several files at once) adds more without changing what's on screen. Click a name to show it, **×** to remove it. With two or more, **change** picks how often the next one comes up: never, every 5 / 15 / 30 minutes, hourly, every 6 hours, daily, or a custom number of minutes, with **shuffle** for a random order.

| Control | What it does | Range |
|---|---|---|
| **font** | Any installed monospace font | installed fonts |
| **size** | Glyph size in points, times the display's scale. Smaller means more detail. | 6 – 24 pt |
| **contrast** | Applied to each cell before its glyph is chosen (on top of auto tone) | 0.5 – 2.5 |
| **bright** | Shifts each cell's brightness (on top of auto tone) | −0.5 – +0.5 |
| **speed** | Length of the set transition | 0.5 – 6 s |
| **shape** | **auto** keeps the subject whole: the whole picture if it fits, else crops empty background, else bars in the picture's background color. **fill** covers the screen, cropping around the subject. **fit** shows the whole picture. | auto / fill / fit |
| **tone** | **auto** sets black and white points, midtones and local contrast from the picture, with a faint tint behind dense glyphs. **manual** leaves the picture as it is. | auto / manual |
| **saver** | **on** makes Glyphpaper the macOS screen saver (installed for you; Apple silicon only, for now); **off** puts back the one you had | off / on |
| **color** | **from the picture**, or every glyph in one color: green phosphor, amber, white or your macOS accent color | |
| **glow** | **crt** makes glyphs glow like a phosphor screen, with faint scanlines and darker corners | off / crt |
| **launch at login** | Restores your wallpapers at login (when running `Glyphpaper.app`) | on / off |

Right-click **@** for a short menu: **Pause** / **Resume** holds the picture (and timed changes) on every display, **Next Wallpaper** moves on, **Pause on Battery** pauses whenever the Mac is unplugged and resumes when it's plugged in, and **Quit Glyphpaper**.

Once a wallpaper is live, changing its settings updates it straight away, without a transition. **[ stop ]** brings your original wallpaper back. Esc, ×, or a click anywhere else closes the panel. **quit** exits the app: your desktop keeps the still frame, and the animation comes back the next time Glyphpaper starts.

<details>
<summary><b>More before &amp; after</b></summary>
<br>

<p align="center"><img src="docs/gallery-phantom.jpg" alt="The Phantom of the Opera frame and its ASCII render"></p>
<p align="center"><img src="docs/gallery-fresh.jpg" alt="Mr. Fresh cat frame and its ASCII render"></p>
<p align="center"><img src="docs/gallery-muycat.jpg" alt="Muybridge galloping cat frame and its ASCII render"></p>
<p align="center"><sub>Source left, Glyphpaper right. PT Mono 8 pt at 1280 × 720.</sub></p>
</details>

## How it works

macOS has no public API for animated wallpapers. Like other live-wallpaper apps, Glyphpaper puts a borderless, click-through window at the desktop level of each screen, behind your icons. Each picture is read once on the CPU to find its background, its subject and its levels; those set the framing and the tone. Rendering is [wgpu](https://wgpu.rs) on Metal:

```mermaid
flowchart LR
  A[Photo / GIF / video] -->|ImageIO · AVFoundation| B[Source texture]
  B -->|compute pass: average 4 × 4 samples per cell| C[Cell colors]
  C -->|tone pass: levels, midtones, local contrast| T[Glyph density]
  T -->|fragment pass: density picks a glyph, color tints it| D[Desktop window]
  E[Glyph atlas · ink-sorted ramp] --> D
```

The transitions run in the same fragment shader. Settings, copies of your files, the exported stills and a backup of your original wallpaper live in `~/Library/Application Support/Glyphpaper`.

<details>
<summary><b>Code layout</b></summary>
<br>

| Path | What |
|---|---|
| `src/main.rs` | app loop, menu-bar icon, set and stop |
| `src/screens.rs` | one wallpaper window per display |
| `src/gpu.rs`, `src/ascii.wgsl` | ASCII renderer and transitions |
| `src/atlas.rs` | glyph atlas and ink-sorted ramp |
| `src/media.rs` | playback timing for stills, GIFs and video |
| `src/look.rs` | reads a picture: background, subject, levels; framing for each screen shape |
| `src/panel.rs` | the menu-bar panel ([egui](https://github.com/emilk/egui)) |
| `src/store.rs` | settings, wallpaper lists and the app's own files |
| `src/saver.rs`, `saver/` | the screen saver: a C API over the renderer, and the Swift `ScreenSaverView` that drives it |
| `src/control.rs` | the `glyphpaper` Terminal command, and pausing |
| `src/install.rs` | installs the saver and switches macOS's screen saver to it and back |
| `src/platform/` | all macOS-specific code |

`unsafe` is denied crate-wide and allowed only in `src/platform/macos*.rs`, which wrap AppKit, ImageIO, AVFoundation and ServiceManagement through [objc2](https://github.com/madsmtm/objc2), and in `src/saver.rs`, the screen saver's C API. A Linux or Windows port would add a sibling module in `src/platform/`.
</details>

<details>
<summary><b>Develop</b></summary>
<br>

```sh
cargo test                   # unit tests, including real GPU renders
cargo clippy --all-targets
cargo run                    # run without bundling (launch at login is unavailable this way)
```
</details>

<details>
<summary><b>Known limits</b></summary>
<br>

- The lock screen and login window show the still frame, not the animation. macOS doesn't allow more.
- The still frame is set on the Space you're on. The live window itself shows on every Space. **[ stop ]** restores that Space at once, and any other that shows a Glyphpaper still when you next visit it with the app running.
- If your current wallpaper is an aerial (moving) one, or anything else Glyphpaper can't read, the first transition starts from black.
- Launch at login works only for `Glyphpaper.app`, not `cargo run`.
</details>

<details>
<summary><b>Uninstall</b></summary>
<br>

1. Press **[ stop ]** on each display to get your wallpapers back. If you use several Spaces, visit each for a few seconds before you quit.
2. If you made Glyphpaper the screen saver, set **saver** to **off** to get your old one back.
3. Turn off **launch at login**, then **quit**.
4. Installed with Homebrew: `brew uninstall --cask glyphpaper`. Add `--zap` to also remove everything Glyphpaper stored (settings, its copies of your media, the exported stills, the backup of your original wallpaper and the installed screen saver) and its preferences.
5. Built from source: delete `Glyphpaper.app`, `~/Library/Application Support/Glyphpaper`, `~/Library/Preferences/dev.glyphpaper.app.plist` and `~/Library/Screen Savers/Glyphpaper.saver`.
</details>

## FAQ

Where the app went after installing, video and GIF wallpapers, multiple monitors, battery use, how it compares to other live-wallpaper apps and more: see [docs/FAQ.md](docs/FAQ.md).

## Contributing

Bug reports and ideas are welcome: [open an issue](https://github.com/itzAditya0/Glyphpaper/issues/new/choose). To change the code, see [CONTRIBUTING.md](CONTRIBUTING.md). What changed in each version is in the [changelog](CHANGELOG.md).

## Credits

The demos use public-domain works from Wikimedia Commons: [The Phantom of the Opera (1925)](https://commons.wikimedia.org/wiki/File:GIF_from_%22The_Phantom_of_the_Opera_(1925)%22.gif), [Mr. Fresh cat](https://commons.wikimedia.org/wiki/File:Mr._Fresh_cat.gif) by Hello Street Cat, and [Cat trotting, changing to a gallop](https://commons.wikimedia.org/wiki/File:Cat_trotting,_changing_to_a_gallop.gif) by Eadweard Muybridge.

## License

GPL-3.0. See [LICENSE](LICENSE).
