# Contributing

Thanks for helping. Bug reports and ideas go in [issues](https://github.com/itzAditya0/Glyphpaper/issues/new/choose); for a larger change, open one first so we can agree on it before you build it.

## Set up

You need macOS 14 or later, the Xcode Command Line Tools, [rustup](https://rustup.rs) and git 2.42 or later (this repository uses SHA-256 commit IDs).

```sh
git clone https://github.com/itzAditya0/Glyphpaper.git && cd Glyphpaper
cargo run                    # quit your installed Glyphpaper first: both would draw on the desktop
cargo test
cargo clippy --all-targets
./bundle.sh                  # build/Glyphpaper.app
```

## Pull requests

- Keep each one to a single change, with a test for new logic.
- GitHub runs the tests, clippy (warnings count as errors) and the app build on every pull request.
- Say what you tried on a real desktop. Tests can't see the menu bar, several displays or the screen saver.
- Follow the rules in [AGENTS.md](AGENTS.md): no network access, `unsafe` only in the files listed there, and no `cargo fmt` over the whole tree.

Contributions are licensed under GPL-3.0-or-later, like the rest of Glyphpaper.
