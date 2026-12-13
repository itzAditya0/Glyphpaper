# Glyphpaper

Turn any photo, video or GIF into a live ASCII-art wallpaper on macOS.

![macOS 14+](https://img.shields.io/badge/macOS-14%2B-black) ![Rust](https://img.shields.io/badge/Rust-wgpu%20on%20Metal-b7410e) ![Media](https://img.shields.io/badge/media-photo%20%C2%B7%20GIF%20%C2%B7%20video-555) ![License](https://img.shields.io/badge/license-GPL--3.0-blue)

![Glyphpaper playing two GIFs and switching between them with both set transitions](docs/demo.gif)

<sub>Rendered by Glyphpaper's own shader: a clip from *The Phantom of the Opera* (1925), the Mr. Fresh cat, and Muybridge's galloping cat, switching with the decode and the terminal-print transitions.</sub>

> [!TIP]
> **Glyphpaper lives in your menu bar.** It has no window and no Dock icon. After you open it, click its icon at the top right of the screen to pick a file.

## Install

Glyphpaper is built from source for now. It needs macOS 14 or later and [rustup](https://rustup.rs). The pinned toolchain in `rust-toolchain.toml` installs itself, and Xcode isn't required.

```sh
git clone https://github.com/itzAditya0/Glyphpaper.git
cd Glyphpaper
./bundle.sh                     # builds build/Glyphpaper.app (ad-hoc signed)
open build/Glyphpaper.app
```

Move `Glyphpaper.app` to `/Applications` if you want it to start at login.

## Use it

1. Click the Glyphpaper icon in the menu bar.
2. Choose the display, then pick a photo, GIF or video. The panel previews it as ASCII.
3. Adjust the settings, then press **[ set ]** (or Enter). The desktop switches with a transition.
4. Press **[ stop ]** to put your original wallpaper back.

| Control | What it does | Range |
|---|---|---|
| display | Each screen has its own file and its own settings. | one per screen |
| font | Any installed monospace font. The ramp is re-sorted by each glyph's real ink in that font. | installed fonts |
| size | Glyph size in points, times the display's scale. Smaller means more detail. | 6 – 24 pt |
| contrast | Applied to each cell's color before a glyph is chosen. | 0.5 – 2.5 |
| bright | Shifts each cell's brightness. | −0.5 – +0.5 |
| speed | How long the set transition runs. | 0.5 – 6 s |
| shape | **fill** crops to cover the screen. **fit** letterboxes, and the bars stay black. | fill / fit |
| launch at login | Restores your wallpapers when you log in. Works when running `Glyphpaper.app`. | on / off |

## Features

- Original colors on black, with a 70-character ramp sorted by each glyph's real ink coverage in your chosen font.
- Photos, GIFs, and videos (mp4, mov, m4v), muted and looping.
- Two set transitions, picked at random: a decode/scramble, and a typed `$ glyphpaper set <file>` that prints the image row by row.
- A different file and different settings for each display.
- A frosted-glass panel in the menu bar that follows your accent color.
- Sets a still ASCII frame as the real wallpaper too, so the lock screen and Mission Control match.
- Pauses when the desktop is covered. A still photo uses no GPU once its transition ends.
- **Stop** puts your original wallpaper back.

## Gallery

Source on the left, Glyphpaper's render on the right (PT Mono, 8 pt, 1280 × 720).

![The Phantom of the Opera frame and its ASCII render](docs/gallery-phantom.jpg)
![Mr. Fresh cat frame and its ASCII render](docs/gallery-fresh.jpg)
![Muybridge galloping cat frame and its ASCII render](docs/gallery-muycat.jpg)

## How it works

macOS has no public API for animated wallpapers. Like other live-wallpaper apps, Glyphpaper puts a borderless, click-through window at the desktop level of each screen, behind the icons. Rendering is wgpu on Metal:

```mermaid
flowchart LR
  A[Photo / GIF / video] -->|ImageIO / AVFoundation| B[Source texture]
  B -->|compute pass: average 4 × 4 samples per cell| C[Cell colors]
  C -->|fragment pass: brightness picks a glyph, cell color tints it| D[Desktop window]
  E[Glyph atlas, ink-sorted ramp] --> D
```

1. A compute pass averages each character cell of the source frame.
2. A fragment pass picks a glyph by brightness and tints it with the cell's color.

The transitions run in the same shader.

| Path | What |
|---|---|
| `src/main.rs` | app loop, tray icon, Set/Stop flow |
| `src/screens.rs` | one wallpaper window per display |
| `src/gpu.rs`, `src/ascii.wgsl` | ASCII renderer and transitions |
| `src/atlas.rs` | glyph atlas + ink-sorted ramp |
| `src/media.rs` | still/GIF/video playback clock |
| `src/panel.rs` | the egui menu-bar panel |
| `src/store.rs` | config + media copies in `~/Library/Application Support/Glyphpaper` |
| `src/platform/` | all OS-specific code (macOS today) |

`unsafe` is denied crate-wide and allowed only in `src/platform/macos*.rs`, which wrap AppKit, ImageIO, AVFoundation and ServiceManagement through [objc2](https://github.com/madsmtm/objc2). A Linux or Windows port would add a sibling module there.

## Develop

```sh
cargo test       # unit tests, including a GPU render of a test image
cargo run        # run without bundling (launch at login is unavailable this way)
```

## Known limits

- The lock screen and login window show the still, not the animation. macOS doesn't allow more.
- The real-wallpaper still applies to the current Space. The live window covers every Space.
- Two identical monitors without serial numbers share settings.
- Launch at login works only when running `Glyphpaper.app`, not `cargo run`.

## Uninstall

1. Press **[ stop ]** for each display to restore your wallpaper, and turn off **launch at login**.
2. Quit from the panel.
3. Delete `Glyphpaper.app` and `~/Library/Application Support/Glyphpaper`.

## Credits

The demo and gallery use public-domain works from Wikimedia Commons: [The Phantom of the Opera (1925)](https://commons.wikimedia.org/wiki/File:GIF_from_%22The_Phantom_of_the_Opera_(1925)%22.gif), [Mr. Fresh cat](https://commons.wikimedia.org/wiki/File:Mr._Fresh_cat.gif) by Hello Street Cat, and [Cat trotting, changing to a gallop](https://commons.wikimedia.org/wiki/File:Cat_trotting,_changing_to_a_gallop.gif) by Eadweard Muybridge.

## License

GPL-3.0. See [LICENSE](LICENSE).
