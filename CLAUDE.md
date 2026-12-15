# Clawdy: agent guide

Clawdy is a tiny pixel pet that shows the state of the user's Claude sessions:
on the **Windows 11 taskbar** (Rust) and in the **macOS menu bar / next to the notch** (Swift).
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
- States: `sleeping` (no Claude process), `idle`, `working` (laptop + typing), `waiting` (wave + bubble
  after 5 min, then walks left↔right, reminds every 5 min), `attention` (bubble at once). No sound.
- Click → popup list of waiting sessions with "waiting N min"; click a row → focus the **existing**
  window/tab, never open a new one.
- Windows: pet lives in the taskbar's free area, left or right of the icons (user setting), shifts
  around Widgets/search/tray; "left" only when icons are centered (`TaskbarAl`). Main monitor only.
- macOS: notch placement when the screen has a notch (user can switch), otherwise menu bar.
- Languages: uk if the system UI language is Ukrainian, else en. Strings live in `shared/i18n/*.json`;
  add every key to both files.
- Must be very light: native code only (no Electron/WebView), redraw only on frame change.
- Hooks are merged into the user's `~/.claude/settings.json`, never overwrite it; ours are
  identified by `clawdy-hook` in the command.
- Code signing: Windows via SignPath Foundation (applying), macOS via Apple Developer ID + notarization.

## Layout
```
docs/                 PROTOCOL, ANALYSIS, windows.md, macos.md, media/ (README GIFs)
shared/i18n/          en.json, uk.json
shared/sprites/       sprite atlas (PNG) + frames JSON, shared by both apps
windows/              Cargo workspace: clawdy (app), clawdy-hook (hook helper)
macos/                Swift app (built on a Mac)
```

## Rules
- Change `docs/PROTOCOL.md` first, then both implementations.
- The hook helper must always exit 0, print nothing, and finish in < 20 ms.
- Never commit screen recordings of other apps (`/*.mp4` is ignored).
- README.md and README.uk.md describe the same features: update both.

## Machines
Windows parts are built on Windows; macOS parts on a Mac (`git pull`, then follow `docs/macos.md`).
