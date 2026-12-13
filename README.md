# Glyphpaper

Turn any photo, video or GIF into a live ASCII-art wallpaper on macOS. When you set one, it plays a terminal-style transition, picked at random: a decode/scramble or a typed `$ glyphpaper set <file>` that prints the image row by row.

- Original colors on black, with a 70-character ramp sorted by each glyph's real ink coverage in your chosen font
- Photos, videos (mp4/mov/m4v, muted, looping) and GIFs
- A different file and different settings for each display: font, character size, contrast, brightness, transition speed, fill or fit
- Lives in the menu bar (no Dock icon) with a frosted-glass terminal panel that follows your accent color
- Also sets a still ASCII frame as the real wallpaper, so the lock screen and Mission Control match
- Pauses when the desktop is covered; a still photo uses no GPU once its transition ends
- Restores at login (optional); **stop** puts your original wallpaper back

## How it works

macOS has no public API for animated wallpapers. Like other live-wallpaper apps, Glyphpaper puts a borderless, click-through window at the desktop level of each screen, behind the icons. Rendering is wgpu on Metal:

1. A compute pass averages each character cell of the source frame.
2. A fragment pass picks a glyph by brightness and tints it with the cell's color.

The transitions run in the same shader.

Code layout:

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

## Build

Needs macOS 14+ and [rustup](https://rustup.rs). The pinned toolchain in `rust-toolchain.toml` installs itself. Xcode is not required.

```sh
./bundle.sh                     # builds build/Glyphpaper.app (ad-hoc signed)
open build/Glyphpaper.app
```

`cargo test` runs the unit tests, including a GPU render of a test image.

## Known limits

- The lock screen and login window show the still, not the animation; macOS doesn't allow more.
- The real-wallpaper still applies to the current Space; the live window covers every Space.
- Two identical monitors without serial numbers share settings.
- Launch at login works only when running `Glyphpaper.app`, not `cargo run`.

## License

GPL-3.0. See [LICENSE](LICENSE).
