# Clawdy: agent guide

Clawdy is a tiny pixel pet that shows the state of the user's Claude sessions:
on the **Windows 11 taskbar** (Rust) and in the **macOS top bar or next to the Dock** (Rust too:
AppKit through `objc2`; the logic both apps share lives in the `core/` crate).
Public, open source (MIT), unofficial fan project. Read before working:

| Doc | What |
|---|---|
| `docs/PROTOCOL.md` | **The contract** both apps follow: hook events, helper → app message, transport, session model, mascot states, reminder timings |
| `docs/windows.md` | Windows architecture, build, PoC notes |
| `docs/macos.md` | macOS plan and everything needed to build it **on a Mac** |
| `docs/ANALYSIS.md` | Original research, options considered, decisions and their reasons |

## Decisions (do not re-open without the user)
- Name **Clawdy**. Never put "Claude" in the product name; README says "unofficial fan project".
- Pixel art is **our own** (`shared/sprites/`). Never extract frames from Anthropic apps or videos.
- **New or changed animations need the user's approval as GIFs first**: render them with
  `python tools/preview_gifs.py _local/preview [ffmpeg]` and wait for a yes before changing the app.
- Behaviour (states, reminder ladder 5/10/20/35 min → idle → sleep at 50 min, done/error one-shots,
  away/snooze/Do-Not-Disturb rules, transitions) is specified in `docs/PROTOCOL.md` §5. No sound.
- Sprites live in `shared/sprites/clawdy.json` (approved by the user, frame by frame). Canvas 52×38 at
  1 px per cell; the needs-permission scene is 112×38. Extra colours allowed only for confetti
  (`#E5484D #F5C04A #46A758 #3E8BE6 #8E4EC6 #E5649B`).
- Pet themes: Default and New Year (`shared/sprites/clawdy-newyear.json`: knitted beanie, red-green
  scarf on the body only, `hat_fall` clip, runtime snow). Extra colours only for it:
  `#D63B3B #A82A2A #F2F2F2 #2E8B57`, and on a light taskbar only (snow and stand-ins for pale colours, PROTOCOL §5.5) `#6F87A8 #4F6A8F #DCE2E8 #9AA3AD #7A7A7A #D9A21B`. Automatic = New Year from 15 Dec to 15 Jan.
- Only `clawdy.json` is drawn by hand. The others are generated from it, never edited:
  `python tools/newyear_atlas.py` (New Year) then `python tools/compact_atlas.py` (the compact 39×28
  pet for small and side taskbars, `*-compact.json`; fails on a check problem). Run both after any
  change to `clawdy.json`.
- The menu's names are the same on Windows and macOS, except for what one system alone has; "Start with the system" is on
  by default on both (PROTOCOL §5.7, decided 2026-12-22).
- Menu, list and bubble are our own windows in the system light/dark theme (no Win32 menus).
- README and website GIFs are rendered from the atlases: `python tools/readme_media.py` (Pillow, on Windows: its fonts);
  `mac-*.gif` are the same scenes beside the Dock and in the menu bar, shown by the site's Windows/Mac switch. The list and
  menu screenshots in `docs/media` are taken from the running app with demo sessions only.
- Click → popup list of waiting sessions with "waiting N min"; click a row → focus the **existing**
  window/tab, never open a new one.
- Windows: pet lives in the taskbar's free area, left or right of the icons (user setting), shifts
  around Widgets/search/tray; "left" only when icons are centered (`TaskbarAl`); when the chosen side has no room for the
  widest scene it takes the other one, when neither has it stays where it is, with no room at all it is not shown
  (PROTOCOL §5.4 "Side", decided 2026-12-22). Main monitor only.
- macOS: two places, picked in Settings (docs/macos.md §1): next to the Dock (default, right of its
  icons; decided 2026-12-22; left can be picked), top bar. No place beside the notch (tried on the M4 and dropped by the user,
  docs/macos.md §3); on a notched Mac the pet never goes under the camera (the notch is read from
  the system at run time, never hard-coded). Apple silicon only
  (`arm64`), macOS 15 Sequoia and newer (docs/macos.md §0.1).
- Languages: uk if the system UI language is Ukrainian, else en. Strings live in `shared/i18n/*.json`;
  add every key to both files.
- Must be very light: native code only (no Electron/WebView), redraw only on frame change.
- Hooks are merged into the user's `~/.claude/settings.json`, never overwrite it; ours are
  identified by `clawdy-hook` in the command.
- macOS app in **Rust + `objc2`**, not Swift (measured 2026-12-17: same memory, CPU and energy, faster
  hook helper, one shared logic; docs/ANALYSIS.md §4.1).
- Code signing (2026-12-22): nothing paid. Windows is unsigned (SignPath Foundation refused: the project must be
  popular first). macOS is signed with one self-signed certificate, "Clawdy Release", the same for every version
  (GitHub secrets; never replace it: users would have to allow Accessibility again), not notarized: no Apple
  Developer ID. Both READMEs and the site tell users how to allow the first start.

## Layout
```
docs/                 PROTOCOL, ANALYSIS, windows.md, macos.md, media/ (README GIFs), releases/ (release notes)
shared/i18n/          en.json, uk.json
shared/sprites/       sprite atlases (JSON: default, New Year, both compact), shared by both apps
windows/              Cargo workspace: clawdy (app), clawdy-hook (hook helper)
windows/installer/    Inno Setup script (per-user installer, merges/removes hooks)
shared/icons/         app icon: .ico (Windows), .icns (macOS), both generated by tools/make_icon.py
site/                 the website, English and uk/ (change both pages; lang.js picks the language) (GitHub Pages, .github/workflows/pages.yml; GIFs come from docs/media)
tools/                small dev scripts; tools/mac/: measuring the macOS app (docs/macos.md §2)
.github/workflows/    CI: tests, release build, installer, GitHub Release on v* tags
core/                 clawdy-core crate: platform-free logic shared by both apps (anim, scenes, behavior,
                      sessions, fit, hooks_install, i18n, pipe, procs, release); test with `cargo test` in core/
macos/                Cargo workspace for the macOS app: clawdy (app), clawdy-hook; bundle.sh → Clawdy.app
                      (in progress: docs/macos.md §10)
```

## Rules
- Change `docs/PROTOCOL.md` first, then both implementations.
- The hook helper must always exit 0, print nothing, and finish in < 20 ms.
- Never commit screen recordings of other apps (`/*.mp4` is ignored).
- README.md and README.uk.md describe the same features: update both.

## Machines
Windows parts are built on Windows; macOS parts on a Mac (`git pull`, then follow `docs/macos.md`).
A change to `core/` must keep both apps building: on a Mac, check Windows with
`cargo check --target x86_64-pc-windows-msvc --all-targets` in `windows/` and in `core/` (core's own
tests are compiled and run on Windows CI too: a test that is Unix-only needs `#[cfg(unix)]`, not
`if cfg!(unix)`).
