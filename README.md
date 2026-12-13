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
  <a href="#what-it-does"><b>What it does</b></a> ·
  <a href="#controls"><b>Controls</b></a> ·
  <a href="#how-it-works"><b>How it works</b></a>
</p>

<p align="center">
  <img src="docs/demo.gif" alt="A macOS desktop whose wallpaper plays GIFs as ASCII art and switches between them with Glyphpaper's transitions" width="100%">
</p>

<p align="center"><sub>Every frame on this page was drawn by Glyphpaper's own renderer. Nothing is mocked up.</sub></p>

## Install

```sh
git clone https://github.com/itzAditya0/Glyphpaper.git && cd Glyphpaper
./bundle.sh && open build/Glyphpaper.app
```

You need macOS 14+ and [rustup](https://rustup.rs). The pinned toolchain installs itself, and Xcode isn't needed. Move `Glyphpaper.app` to `/Applications` to keep it.

> [!TIP]
> **Look up.** Glyphpaper lives in your menu bar as **@**. It has no window and no Dock icon. Click the @, pick a file, press **[ set ]**.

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

Each time you press set, one of the two transitions is picked at random.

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

- **Photos, GIFs and videos** (mp4, mov, m4v), muted and looping.
- **One wallpaper per display**, each with its own file and settings.
- **Costs nothing when hidden.** It pauses when the desktop is covered, and a still photo uses no GPU once its transition ends.
- **Lock screen matches.** It also sets a still ASCII frame as your real wallpaper, for the lock screen and Mission Control.
- **Undo anytime.** **[ stop ]** puts your original wallpaper back.
- **Launch at login** restores everything when you sign in.

## Controls

Everything lives in the menu-bar panel, per display.

| Control | What it does | Range |
|---|---|---|
| **font** | Any installed monospace font | installed fonts |
| **size** | Glyph size in points, times the display's scale. Smaller means more detail. | 6 – 24 pt |
| **contrast** | Applied to each cell before its glyph is chosen | 0.5 – 2.5 |
| **bright** | Shifts each cell's brightness | −0.5 – +0.5 |
| **speed** | Length of the set transition | 0.5 – 6 s |
| **shape** | **fill** crops to cover the screen. **fit** letterboxes, with bars that stay black. | fill / fit |
| **launch at login** | Restores your wallpapers at login (when running `Glyphpaper.app`) | on / off |

<details>
<summary><b>More before &amp; after</b></summary>
<br>

<p align="center"><img src="docs/gallery-phantom.jpg" alt="The Phantom of the Opera frame and its ASCII render"></p>
<p align="center"><img src="docs/gallery-fresh.jpg" alt="Mr. Fresh cat frame and its ASCII render"></p>
<p align="center"><img src="docs/gallery-muycat.jpg" alt="Muybridge galloping cat frame and its ASCII render"></p>
<p align="center"><sub>Source left, Glyphpaper right. PT Mono 8 pt at 1280 × 720.</sub></p>
</details>

## How it works

macOS has no public API for animated wallpapers. Like other live-wallpaper apps, Glyphpaper puts a borderless, click-through window at the desktop level of each screen, behind your icons. Rendering is wgpu on Metal, in two passes:

```mermaid
flowchart LR
  A[Photo / GIF / video] -->|ImageIO · AVFoundation| B[Source texture]
  B -->|compute pass: average 4 × 4 samples per cell| C[Cell colors]
  C -->|fragment pass: brightness picks a glyph, color tints it| D[Desktop window]
  E[Glyph atlas · ink-sorted ramp] --> D
```

The transitions run in the same fragment shader.

<details>
<summary><b>Code layout</b></summary>
<br>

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
</details>

<details>
<summary><b>Develop</b></summary>
<br>

```sh
cargo test       # unit tests, including a GPU render of a test image
cargo run        # run without bundling (launch at login is unavailable this way)
```
</details>

<details>
<summary><b>Known limits</b></summary>
<br>

- The lock screen and login window show the still, not the animation. macOS doesn't allow more.
- The real-wallpaper still applies to the current Space. The live window covers every Space.
- Two identical monitors without serial numbers share settings.
- Launch at login works only when running `Glyphpaper.app`, not `cargo run`.
</details>

<details>
<summary><b>Uninstall</b></summary>
<br>

1. Press **[ stop ]** on each display to restore your wallpaper, and turn off **launch at login**.
2. Quit from the panel.
3. Delete `Glyphpaper.app` and `~/Library/Application Support/Glyphpaper`.
</details>

## Credits

The demos use public-domain works from Wikimedia Commons: [The Phantom of the Opera (1925)](https://commons.wikimedia.org/wiki/File:GIF_from_%22The_Phantom_of_the_Opera_(1925)%22.gif), [Mr. Fresh cat](https://commons.wikimedia.org/wiki/File:Mr._Fresh_cat.gif) by Hello Street Cat, and [Cat trotting, changing to a gallop](https://commons.wikimedia.org/wiki/File:Cat_trotting,_changing_to_a_gallop.gif) by Eadweard Muybridge.

## License

GPL-3.0. See [LICENSE](LICENSE).
