# AGENTS.md

Notes for coding agents (Claude Code, Codex, Copilot, Cursor, Gemini) and human contributors working on Glyphpaper. For what the app does, read [README.md](README.md); for user questions, [docs/FAQ.md](docs/FAQ.md).

## What this is

A macOS menu-bar app (Rust, edition 2024) that draws photos, GIFs and videos as live ASCII art on the desktop, rendered with wgpu on Metal. The crate is both a binary (the app) and a library (`rlib` + `staticlib`), so the screen saver in `saver/` reuses the same renderer.

## Build and test

```sh
cargo test                    # unit tests, including real GPU renders (needs a Mac with Metal)
cargo clippy --all-targets    # GitHub runs both on every pull request, with warnings as errors
cargo run                     # run unbundled; launch at login is unavailable this way
./bundle.sh                   # build/Glyphpaper.app, ad-hoc signed for this Mac
./bundle.sh release           # universal app + build/Glyphpaper-<version>.zip
```

The toolchain is pinned in `rust-toolchain.toml` and installs itself through rustup. The repository uses SHA-256 commit IDs, so git 2.42 or later is required.

## Rules

- `unsafe` is denied crate-wide. It is allowed only in `src/platform/macos*.rs` (AppKit, ImageIO, AVFoundation, ServiceManagement via objc2) and `src/saver.rs` (the saver's C API).
- Keep macOS-specific code in `src/platform/`. A port to another OS adds a sibling module there.
- The code has its own formatting style. Don't run `cargo fmt` over the whole tree.
- Glyphpaper must stay offline: no network access, no telemetry.
- When behaviour, controls or install steps change, update `README.md`, `docs/FAQ.md` and `llms.txt` together, and add a line to `CHANGELOG.md`.

## Layout

| Path | What |
|---|---|
| `src/main.rs` | app loop, menu-bar icon, set and stop |
| `src/screens.rs` | one wallpaper window per display |
| `src/gpu.rs`, `src/ascii.wgsl` | ASCII renderer and transitions |
| `src/atlas.rs` | glyph atlas and ink-sorted ramp |
| `src/media.rs` | playback timing for stills, GIFs and video |
| `src/look.rs` | reads a picture: background, subject, levels; framing per screen shape |
| `src/panel.rs` | the menu-bar panel (egui) |
| `src/store.rs` | settings, wallpaper lists, the app's own files |
| `src/saver.rs`, `saver/` | screen saver: C API over the renderer + Swift `ScreenSaverView` (`saver/build.sh`) |
| `src/control.rs` | the `glyphpaper` Terminal command (a Unix socket to the running app), and pausing |
| `src/install.rs` | installs the saver and switches macOS's screen saver to it and back |
| `src/platform/` | all macOS-specific code |

User data lives in `~/Library/Application Support/Glyphpaper`; preferences in `dev.glyphpaper.app`.
