# Clawdy

**A tiny pixel pet that lives on your Windows 11 taskbar (and your Mac's menu bar or notch) and tells you what Claude is doing.**

[Українською](README.uk.md) · [Protocol](docs/PROTOCOL.md) · [macOS](docs/macos.md) · [Windows](docs/windows.md)

> **Status:** in development (Windows first, then macOS). Unofficial fan project, not affiliated with or endorsed by Anthropic. "Claude" is a trademark of Anthropic.

<!-- MEDIA: docs/media/hero.gif: the pet on a real taskbar going working → waiting → walking → click → list -->

---

## What it does

Clawdy sits in the free space of your taskbar, next to your app icons, and reacts to your Claude sessions:

| When | Clawdy | |
|---|---|---|
| Claude is working on something (any session) | pulls out a laptop and types | <!-- MEDIA: docs/media/working.gif --> |
| Claude has answered and waits for you | stands and blinks; at **5, 10, 20 and 35 min** waves with a bubble and **walks left and right** in between; then idles and falls asleep at 50 min | <!-- MEDIA: docs/media/waiting.gif --> |
| Claude needs an approval (permission prompt, question) | reaches for the laptop and a second pet slaps its hand: "not allowed!" (at once, then at 5, 10, 20, 35 min) | <!-- MEDIA: docs/media/attention.gif --> |
| Claude is not running at all, or nothing happened for 10 min | lies down and sleeps, with floating *z Z Z* | <!-- MEDIA: docs/media/sleeping.gif --> |
| A long task (2 min+) finished | jumps with confetti | <!-- MEDIA: docs/media/done.gif --> |
| A session failed | looks around, bubble "Error" | <!-- MEDIA: docs/media/error.gif --> |
| Several sessions work at once | types faster (1–5 sessions) | |
| Claude is compacting the context | squeezes itself | |

**New Year theme** (Automatic from 15 December to 15 January, or pick it in the menu): a knitted beanie and a red-green scarf on every animation, snow while it idles or sleeps, and now and then the beanie falls off and is put back on. <!-- MEDIA: docs/media/newyear.gif -->

### Click it
A small window opens above the pet with every session that waits for you and how long it has waited:

```
Waiting for you
  ● my-api              Terminal         waiting 15 min
  ● landing-page        Claude · Code    waiting 5 min
  ● Trip plan           Claude · Chat    waiting 3 min
```

Click a row and Clawdy brings that session's **existing** window to the front: the right Windows Terminal tab, VS Code window or Claude Desktop. It never opens a new one.

<!-- MEDIA: docs/media/click-list.gif -->

### Where it sits
- **Windows 11:** to the **left** or the **right** of your taskbar icons (Settings). It measures the real free space, so it moves aside for Widgets, search, the system tray and your app icons, and follows when they change. "Left" is available only when the icons are centered. Main monitor only.
- **macOS:** next to the **notch** (MacBooks with a notch, you can choose) or in the **menu bar**.

### Right-click menu
Position (left / right of the icons), pet theme (Default / New Year / Automatic), language, start with Windows, quit. The menu, the list and the bubbles follow the system's light or dark theme.

### Languages
English and Ukrainian, picked from your system language (any other language → English).

### Light
Native code, no browser engine: about 10–20 MB of RAM and near-zero CPU. It redraws only when a frame changes and pauses when the taskbar is hidden or a full-screen app is running.

---

## What it watches

| Source | Covered | How |
|---|---|---|
| Claude Code in a terminal | ✅ | Claude Code hooks |
| Claude Code in VS Code | ✅ | Claude Code hooks |
| Claude Desktop, **Code** tab | ✅ | Claude Code hooks |
| Claude Desktop, **Chat** and **Design** | ⚠️ partly: "answered, waiting for you" only, no "working" | Claude Desktop's notifications as Windows stored them (keep them on in Claude → Settings → Notifications). Opening Claude Desktop clears them from the list |
| Is Claude running at all | ✅ | process check |

**Privacy:** Clawdy never reads your prompts, files or answers (for Claude Desktop chats it reads only the title line of Claude's own notifications, locally). The hook sends only the event name, session id, folder, and process id to Clawdy on your own machine (see [PROTOCOL.md](docs/PROTOCOL.md)). Nothing leaves your computer.

### What the installer changes
It adds Clawdy's hooks to `~/.claude/settings.json`. Your own hooks and settings stay as they are, a backup is saved as `settings.json.clawdy-bak`, and uninstalling removes only Clawdy's entries.

---

## Install

### Windows 11
1. Download `Clawdy-Setup-x.y.z.exe` from [Releases](../../releases).
2. Run it. No admin rights needed.
3. Clawdy appears on your taskbar. **Right-click** it for the menu: left/right of the icons,
   start with Windows, language (Automatic / Українська / English), quit.

The installer needs no admin rights (per-user, `%LOCALAPPDATA%\Programs\Clawdy`), merges Clawdy's
hooks into `~/.claude/settings.json`, and the uninstaller removes them again.

### macOS
Coming after Windows. See [docs/macos.md](docs/macos.md).

---

## Build from source

| Platform | Guide |
|---|---|
| Windows | [docs/windows.md](docs/windows.md): Rust (stable, MSVC) |
| macOS | [docs/macos.md](docs/macos.md): Swift / Xcode |

Repository layout:

```
docs/            design, protocol, per-platform guides, media for this README
shared/          things both apps use: i18n strings, sprites
windows/         Rust workspace: clawdy (app) + clawdy-hook (hook helper)
macos/           Swift app (built on a Mac)
```

## Credits
Pixel art: drawn for this project. Clawdy is an unofficial fan project inspired by Claude's mascot.

## License
MIT. See [LICENSE](LICENSE).
