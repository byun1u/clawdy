# Contributing

Thanks for your interest in Clawdy! Bug reports and ideas are very welcome: open an
[issue](../../issues/new/choose) or start a [discussion](../../discussions).

## Building
- Windows: [docs/windows.md](docs/windows.md) (Rust stable, MSVC; Inno Setup for the installer).
- macOS: [docs/macos.md](docs/macos.md) (Rust stable, Xcode command line tools; Apple silicon,
  macOS 15+). The app is in testing: it is built from source, there is no release yet.

## Before you send a pull request
- How the pet behaves is specified in [docs/PROTOCOL.md](docs/PROTOCOL.md): change it there first,
  then the code.
- `cargo fmt`, `cargo clippy --all-targets -- -D warnings` and `cargo test` must pass (CI runs them).
- UI text lives in `shared/i18n/en.json` and `uk.json`: add every key to both.
- README.md and README.uk.md describe the same features: update both.
- Pixel art is drawn for this project only (never taken from other apps). New or changed animations
  are shown as GIFs first (`python tools/preview_gifs.py <dir>`) and go in once the maintainer
  approves them. Only `shared/sprites/clawdy.json` is drawn by hand; run
  `python tools/newyear_atlas.py` and `python tools/compact_atlas.py` after changing it.
- The hook helper must stay fast (well under 20 ms), print nothing and always exit 0.

By contributing you agree that your work is released under the [MIT License](LICENSE).
