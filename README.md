# Glyphpaper

Live ASCII-art wallpapers for macOS. Drop in a photo, video or GIF and it becomes colored ASCII art behind your desktop icons, set with a terminal-style transition.

## Features

- **Photos, videos and GIFs.** jpg, png, heic, webp, tiff and bmp photos; mp4, mov and m4v videos (muted, looping, upright even when shot on a phone); animated GIFs.
- **Two transitions**, picked at random each time, both starting from your current wallpaper:
  - *decode*: every character scrambles, then locks onto the new picture
  - *terminal print*: the screen clears, `$ glyphpaper set <file>` is typed out, and the picture prints row by row
- **Real colors on black.** Each character takes its color from the picture, and the 70 characters are ranked by how much ink they actually have in your chosen font.
- **Each display gets its own file and settings**: font (any installed monospace font), size, contrast, brightness, transition speed, and fill or fit.
- **Lives in the menu bar** (no Dock icon), with a frosted-glass panel that follows your macOS accent color.
- **Lock screen and Mission Control match.** A still ASCII frame is also set as your real macOS wallpaper.
- **Light on resources.** A photo stops using the GPU once its transition ends, video is shrunk by the hardware decoder, and playback pauses while the desktop is covered.
- **Easy to undo.** Stop puts your original wallpaper back, even if you have moved that file since.
- **Offline.** No network access and no tracking.

## Using it

1. Click **@** in the menu bar. The panel also opens by itself the first time.
2. If you have more than one display, pick its tab at the top.
3. Drop a file on the preview, or click the preview to choose one.
4. Adjust the settings. The preview updates as you go.
5. Press **[ set ]** or Enter.

Once a wallpaper is live, changing its settings updates it straight away, without a transition. **[ stop ]** brings your original wallpaper back. Esc, ×, or a click anywhere else closes the panel. **quit** exits the app: your desktop keeps the still frame, and the animation comes back next time Glyphpaper starts.

## Install

There's no download yet; you build it yourself. You need:

- macOS 14 (Sonoma) or later
- the Xcode Command Line Tools (`xcode-select --install`). Full Xcode isn't needed.
- [rustup](https://rustup.rs). The Rust version pinned in `rust-toolchain.toml` installs itself on the first build.
- git 2.42 or later, because this repository uses SHA-256 commit IDs

```sh
git clone https://github.com/itzAditya0/Glyphpaper.git
cd Glyphpaper
./bundle.sh
open build/Glyphpaper.app
```

`bundle.sh` builds `build/Glyphpaper.app` and signs it for your own Mac only; it isn't notarized for sharing. Move it to `/Applications` before turning on **launch at login**, because macOS remembers where the app was when you turned it on.

### Uninstall

1. Press **[ stop ]** on each display to get your wallpapers back.
2. Turn off **launch at login**, then **quit**.
3. Delete `Glyphpaper.app` and `~/Library/Application Support/Glyphpaper`.

## How it works

macOS has no public API for animated wallpapers. Like other live-wallpaper apps, Glyphpaper places a borderless, click-through window at desktop level on each screen, behind the icons. Rendering uses [wgpu](https://wgpu.rs) on Metal:

1. A compute pass averages the part of the picture under each character cell.
2. A fragment pass picks a character by brightness and draws it in that cell's color.

The transitions run in the same shader. Photos and GIFs are decoded with ImageIO, and video with AVFoundation, which also shrinks each frame in the hardware decoder. Settings, copies of your files, the exported stills and a backup of your original wallpaper live in `~/Library/Application Support/Glyphpaper`.

| Path | What |
|---|---|
| `src/main.rs` | app loop, menu-bar icon, set and stop |
| `src/screens.rs` | one wallpaper window per display |
| `src/gpu.rs`, `src/ascii.wgsl` | ASCII renderer and transitions |
| `src/atlas.rs` | character atlas and ink-ranked ramp |
| `src/media.rs` | playback timing for stills, GIFs and video |
| `src/panel.rs` | the menu-bar panel ([egui](https://github.com/emilk/egui)) |
| `src/store.rs` | settings and the app's own files |
| `src/platform/` | all macOS-specific code |

`unsafe` code is denied across the crate and allowed only in `src/platform/macos*.rs`, which call AppKit, ImageIO, AVFoundation and ServiceManagement through [objc2](https://github.com/madsmtm/objc2). A Linux or Windows port would add a sibling module there.

## Development

```sh
cargo test     # unit tests, including real GPU renders
cargo clippy --all-targets
```

## Known limits

- The lock screen and login window show the still frame, not the animation. macOS doesn't allow more.
- The still frame is set on the current Space only. The live window itself shows on every Space.
- Two identical monitors that report no serial number share one set of settings.
- If your current wallpaper is an aerial (moving) one, or anything else Glyphpaper can't read, the first transition starts from black.
- Launch at login works only for `Glyphpaper.app`, not `cargo run`.

## License

GPL-3.0. See [LICENSE](LICENSE).
