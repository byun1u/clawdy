# Clawdy

**A tiny pixel pet that lives on your Windows 11 taskbar or next to your Mac's Dock and shows what Claude is doing.**
It types while Claude works, waves when Claude has answered, gets its hand slapped when Claude needs your approval, throws confetti when a long task is done, and falls asleep when nothing happens. It fits any taskbar, the menu bar and the Dock, and it even gets knocked aside when a new app's icon lands on its spot.

[Website](https://byun1u.github.io/clawdy/) · [Українською](README.uk.md) · [How it works](docs/PROTOCOL.md) · [Windows](docs/windows.md) · [macOS](docs/macos.md)

[![Windows build](../../actions/workflows/windows.yml/badge.svg)](../../actions/workflows/windows.yml) [![macOS build](../../actions/workflows/macos.yml/badge.svg)](../../actions/workflows/macos.yml)

> **Download:** [the latest release](../../releases/latest) for Windows 11 and for Macs with Apple silicon (macOS 15 or newer). [How to install](#install). Unofficial fan project, not affiliated with or endorsed by Anthropic. "Claude" is a trademark of Anthropic.

<p align="center"><img src="docs/media/hero.gif" width="510" alt="Clawdy types on a laptop, puts it away, waves with a 'Waiting for you · 2 chats' bubble and walks along the taskbar"></p>

---

## Meet Clawdy

Clawdy sits in the free space of your taskbar, next to your app icons (on a Mac: next to the Dock or in the menu bar), and reacts to every Claude session you have open, in a terminal, in VS Code or in Claude Desktop.

| | When | What Clawdy does |
|---|---|---|
| <img src="docs/media/working.gif" width="255" alt="typing"> | **Claude is working** | Pulls a laptop out and types. Puts it away when the work is done. |
| <img src="docs/media/multi.gif" width="255" alt="typing faster"> | **Several sessions work at once** | Types faster: one speed for each of 1 to 5 sessions. |
| <img src="docs/media/waiting.gif" width="255" alt="waving and walking"> | **Claude has answered and waits for you** | Waves with a bubble, then strolls along the taskbar, turning around at the edges. |
| <img src="docs/media/attention.gif" width="255" alt="second pet slaps its hand"> | **Claude needs your approval** (a permission prompt or a question) | Reaches for the laptop, and a second Clawdy runs in and slaps its hand: not without your OK! |
| <img src="docs/media/done.gif" width="255" alt="jump with confetti"> | **A long task (2 min+) is done** | Jumps for joy in a burst of confetti. |
| <img src="docs/media/error.gif" width="255" alt="looks around confused"> | **A session failed** | Looks around, confused, with an "Error" bubble. |
| <img src="docs/media/sleeping.gif" width="255" alt="sleeping"> | **Claude is not running, or nothing happened for 10 min** | Lies down and sleeps with a floating *z Z Z*, and wakes up when something starts. |
| <img src="docs/media/compacting.gif" width="255" alt="squeezes itself"> | **Claude compacts the context** | Squeezes itself, again and again, until it is done. |
| <img src="docs/media/knocked.gif" width="255" alt="knocked away by a new taskbar icon"> | **You open an app and its icon lands where Clawdy sits** | The new icon knocks it away: it tumbles, lies there for a moment, gets up, shakes the dust off and goes back to what it was doing. |

### Gentle reminders, not nagging
When Claude waits for you, Clawdy reminds you at **5, 10, 20 and 35 minutes**: a wave and a bubble, then a walk. After that it stops nagging and idles, and at 50 minutes it falls asleep. A permission request reminds you at once, then on the same schedule.

- **You are away** (no mouse or keyboard for 5 min): no reminders. When you come back, one bubble tells you how long it has been waiting and how many chats wait.
- **You opened the list:** reminders pause for 15 min.
- **Do Not Disturb** or a presentation: no bubbles.
- **A full-screen app covers Clawdy** (a video, a game): a reminder waits and plays once when you can see Clawdy again.
- **Locked screen:** everything pauses. When you unlock it and a chat waits, Clawdy greets you with how long it has been waiting.

No sounds, ever.

### New Year theme 🎄

<p align="center"><img src="docs/media/newyear.gif" width="510" alt="Clawdy in a knitted beanie and a striped scarf types and walks while snow falls; the beanie falls off and goes back on"></p>

From 15 December to 15 January (or any time you pick it), Clawdy wears a knitted beanie and a red-green striped scarf in every animation. Snow falls around it all the time, whatever it does. Every few minutes the beanie slides off its head, and Clawdy looks at it, squats and puts it back on. In a confetti jump the beanie flies up, and in sleep it slips over the eyes. When a new icon knocks Clawdy over, the beanie flies off too, and Clawdy picks it up and puts it back on.

---

## Click it

<img src="docs/media/list-en.png" width="332" align="right" alt="The waiting list: my-api waiting 15 min, landing-page waiting 6 min, mobile-app needs approval 2 min">

**Left-click** the pet: a small list opens above it with every session that waits for you and for how long.

Click a row and Clawdy brings that session's **existing** window to the front: the right Windows Terminal tab (on a Mac: the Terminal or iTerm2 tab), the VS Code window or Claude Desktop. It never opens a new one.

Click the pet again, or anywhere else, to close it.

<br clear="right">

<img src="docs/media/menu-en.png" width="366" align="right" alt="The menu: Position, Pet theme (Default, New Year, Automatic), Language, Start with the system, Check for updates, Quit">

**Right-click** for the menu:
- **Position:** left or right of your taskbar icons (above or below them on a side taskbar). On a Mac: the menu bar or next to the Dock, and the side of the Dock
- **Pet theme:** Default, New Year or Automatic
- **Language:** Automatic, Українська, English
- **Start with the system** (on after the install)
- **Check for updates** (becomes **Update to X.Y.Z** when a new version is out)
- **Quit**

The list, the menu and the bubbles follow the system's light or dark theme.

<br clear="right">

---

## Fits any taskbar

Clawdy lives in the free space of your taskbar, left or right of your icons (you choose; "left" needs centered icons). It measures the real free space, so it moves aside for Widgets, search, the system tray and your app icons, and follows them when they change; if your side fills up, it moves to the other one. Main monitor.

| Taskbar | What you get |
|---|---|
| **Bottom or top**, default size | The full-size pet. On a top taskbar the bubbles and the list open below it. |
| **Small** ("Show smaller taskbar buttons") | The same pet at 3/4 size, so it fits the 32-px bar. |
| **Left or right** | The pet (3/4 size on the default 48-px bar) stands above or below the icons and faces your desktop. It hops up and down instead of walking, jumps higher when a task is done, and its bubbles open beside the bar. |
| **Display scaling 150 % and up** | The pixels double (or more) with Windows and stay crisp. At 100–149 % they stay 1:1. |

<p align="center">
<img src="docs/media/small.gif" width="510" alt="On a small taskbar the 3/4 Clawdy types, waves with a 'Waiting for you' bubble and walks"><br>
<em>A small taskbar</em>
</p>

On a side taskbar, when Claude needs your approval, the second Clawdy comes out from behind your taskbar icons, hops down them one by one and lands right on Clawdy's head. The path follows the icons you actually have.

<p align="center">
<img src="docs/media/side.gif" width="342" alt="On a side taskbar a second Clawdy comes out from behind an icon, hops down the icons and lands on Clawdy's head with a 'Needs your approval' bubble"><br>
<em>A side taskbar</em>
</p>

### On a Mac

| Place | What you get |
|---|---|
| **Menu bar** | Clawdy stands left of the status icons. With the Accessibility permission it walks across all the free space of the bar and new icons knock it away; without it, it stays by the status icons. It never goes under the camera of a Mac with a notch. |
| **Next to the Dock** (the default) | Right or left of the Dock's icons (above or below them on a side Dock), like on a taskbar. |

<p align="center">
<img src="docs/media/place-mac-bar.png" width="510" alt="Clawdy walks in the menu bar, right after Finder's menus"><br>
<em>The menu bar</em>
</p>

<p align="center">
<img src="docs/media/place-mac-dock.png" width="225" alt="Clawdy types on its laptop to the right of the Dock"><br>
<em>Next to the Dock</em>
</p>

<p align="center">
<img src="docs/media/list-mac-en.png" width="308" alt="The list on a Mac: my-api waiting 15 min, landing-page waiting 6 min, mobile-app needs approval 2 min">
<img src="docs/media/menu-mac-en.png" width="263" alt="The menu on a Mac: Position, Pet theme, Language, Start with the system, Check for updates, Quit"><br>
<em>The list and the menu</em>
</p>

When the place you picked has no room or is not there, Clawdy waits in the menu bar and goes back later. It hides together with an auto-hidden menu bar or Dock.

**Languages:** English and Ukrainian, picked from your system language (anything else: English).

**Light:** native code, no browser engine, nothing else to install (no runtimes, no Python). The app and its hook helper together are about 1.2 MB; it uses about 20 MB of RAM and next to no CPU, and redraws only when a frame changes.

---

## What it watches

| Source | Covered | How |
|---|---|---|
| Claude Code in a terminal | ✅ | Claude Code hooks |
| Claude Code in VS Code (and Cursor, Windsurf, VSCodium) | ✅ | Claude Code hooks |
| Claude Desktop, **Code** tab | ✅ | Claude Code hooks |
| Claude Desktop, **Chat** and **Design** | ⚠️ "answered, waiting for you" only, no "working" | Claude Desktop's notifications as Windows stored them (keep them on in Claude → Settings → Notifications). Opening Claude Desktop clears them from the list. **On a Mac** (with the Accessibility permission) the chat open in the window is read from the screen instead, and "working" is shown too. |
| Is Claude running at all | ✅ | process check (the native installer, npm, Claude Desktop) |
| Claude Code over SSH, or inside WSL | ❌ | its hooks run on the other machine or in Linux, where Clawdy is not. Clawdy watches Claude Code on this computer only. |

A moved Claude folder (`CLAUDE_CONFIG_DIR`) gets the hooks too, when the app can see the variable (on a Mac: set it with `launchctl setenv` too, apps started from the Dock do not get your shell's variables).

**Privacy:** Clawdy never reads your prompts, files or answers. For Claude Desktop chats it reads only the title line of Claude's own notifications, locally; on a Mac, with the Accessibility permission, only the open chat's title and whether a reply is being written. When you stop Claude mid-answer no hook runs, so while a session is working or asks for a permission Clawdy looks at the last lines of its transcript file for Claude Code's "interrupted" marker; it keeps nothing of it. The hook passes only the event name and time, the kind of notification, the session id, the folder, the transcript file's path, Claude's process id, where Claude runs (a terminal, VS Code or Claude Desktop), the id Claude Code gives a subagent, a fingerprint (a hash) of a tool call that tells two calls apart and the terminal tab id to Clawdy on your own machine, through a channel only your own account on the computer can use (see [PROTOCOL.md](docs/PROTOCOL.md)). None of it leaves your computer. The only thing Clawdy sends out is a question to GitHub, "what is the latest version?", when it starts and once a day, plus the download of a new version. (The website, not the app, may ask [GeoJS](https://www.geojs.io/) which country a visitor's IP address is from, to open the right language; it keeps nothing but the country, in the visitor's own browser.)

**What Clawdy changes:** the installer (on a Mac: the app, when it starts) adds Clawdy's hooks to `~/.claude/settings.json`. Your own hooks and settings stay as they are, a backup is saved as `settings.json.clawdy-bak`, and uninstalling removes only Clawdy's entries. If you install Claude Code later, Clawdy adds its hooks the first time Claude starts.

---

## Install

### Windows 11
**You need:** Windows 11 and Claude (Claude Code in a terminal or VS Code, and/or Claude Desktop). Nothing else: no runtimes, no Python.

1. Download `Clawdy-Setup-x.y.z.exe` from the [latest release](../../releases/latest).
2. Run it. No admin rights needed (it installs for your user into `%LOCALAPPDATA%\Programs\Clawdy`).
   The installer is not signed with a paid certificate, so Windows SmartScreen may say "Windows protected your PC": click **More info**, then **Run anyway**.
3. Clawdy appears on your taskbar. Start a Claude session and watch it get to work.

Uninstall it from Windows Settings → Apps like any other app: its hooks are removed from `~/.claude/settings.json`, everything else stays.

**Updates are automatic.** Clawdy checks GitHub for a new release when it starts and once a day, and installs it by itself in a few seconds (your settings, hooks and "start with the system" choice stay as they are). You can also check now from the right-click menu: **Check for updates** turns into **Update to X.Y.Z** when there is one.

### macOS
**You need:** a Mac with Apple silicon (M1 or newer), macOS 15 or newer, and Claude.

Clawdy is free and has no paid Apple certificate, so macOS blocks it the first time. You allow it once:

1. Download `Clawdy-x.y.z.dmg` from the [latest release](../../releases/latest), open it and drag **Clawdy** onto **Applications**. Start it from Applications, not from the disk image: only there can it watch Claude.
2. Open **Clawdy** from Applications. macOS says it could not check it. Click **Done** (not "Move to Trash").
3. Open **System Settings → Privacy & Security**, scroll down to **Security** and click **Open Anyway** next to Clawdy. The button is there for about an hour after step 2.
4. Confirm with **Open Anyway** and your password or Touch ID. Clawdy appears next to the Dock, or in the menu bar when there is no room for it there.
5. Clawdy opens a window about the **Accessibility** permission: what it is for and how to allow it. The window comes back at every start until you do; **Not now** closes it, and without the permission everything else works.
   - **For what:** to walk the whole menu bar, see the open Claude Desktop chat, bring the right editor or terminal window forward, stand exactly beside the Dock's icons and stay quiet while a Focus is on.
   - **macOS 27.3 and newer:** **Open Settings** → **+** under the list → **Clawdy** → **Override System Protections** (not Choose Apps) → **OK** on every warning → **Allow System & App Protection Override** and your password. macOS warns about full control of your Mac: it has no smaller permission that would do.
   - **macOS 15 to 27.2:** **Open Settings** → turn on the switch next to Clawdy.

Clawdy starts together with your Mac from now on (macOS shows a notice about a new login item). To change that, right-click Clawdy → **Start with the system**.

<details>
<summary>The same with one Terminal command instead of steps 2–4</summary>

After dragging Clawdy to Applications, this removes the "downloaded from the internet" mark from this one app, and macOS no longer asks:

```bash
xattr -dr com.apple.quarantine /Applications/Clawdy.app
open /Applications/Clawdy.app
```
</details>

Only allow a Clawdy you downloaded from this page. The first time you click a waiting session in Terminal or iTerm2, macOS asks if Clawdy may control that app: it needs this to bring the right tab forward.

**Updates are automatic**, as on Windows.

**Uninstall:** right-click Clawdy → turn off **Start with the system**, then **Quit**. Remove its hooks and the app:

```bash
/Applications/Clawdy.app/Contents/MacOS/Clawdy --uninstall-hooks
rm -r /Applications/Clawdy.app
```

---

## Questions

**I don't see the pet.** Is it running? Start **Clawdy** from the Start menu (after **Quit** it stays off until you start it again or sign in with "Start with the system" on). On a Mac start it from Applications; if it does not open, see [Install](#macos). Right after a start from the Windows Start menu the pet can stay out of sight until your next click anywhere: Windows lets nothing onto the taskbar while the Start menu holds it. Clawdy lives on the main monitor, in the free room of the taskbar: when the side you picked is full of icons it moves to the other side, and it hides only when there is no room on either.

**Clawdy shows nothing while Claude works.** The hooks may be missing, for example if `~/.claude/settings.json` was replaced. Quit Clawdy and start it again: it puts them back (on a Mac it must be in the Applications folder). Or run `clawdy.exe --install-hooks` from the install folder. Then start a new Claude session.

**Can I keep my own hooks?** Yes. Clawdy only adds its own entries (they call `clawdy-hook`) and never touches the rest.

**Does it slow Claude down?** No. The hook helper finishes in about 10 ms, prints nothing and always lets Claude go on.

---

## Code signing

The releases are not signed with a paid certificate, which is why both systems warn at the first start.

- **Windows:** the files are unsigned.
- **macOS:** the app is signed with the project's own self-signed certificate ("Clawdy Release"), the same for every version. It does not remove the first warning; it lets macOS see that an update is the same app.
- Every release is built by GitHub Actions ([Windows](.github/workflows/windows.yml), [macOS](.github/workflows/macos.yml)) from the source in this repository. GitHub shows a SHA-256 for every file of a release, and Clawdy checks it before it installs an update.
- Network: Clawdy sends nothing about you or your Claude sessions. It asks GitHub (`api.github.com`) for the latest release when it starts and once a day, and downloads the new version from GitHub when there is one. See [What it watches](#what-it-watches) for what it reads on your computer.

---

## Build from source

| Platform | Guide |
|---|---|
| Windows | [docs/windows.md](docs/windows.md): Rust (stable, MSVC) |
| macOS | [docs/macos.md](docs/macos.md): Rust (stable), Xcode command line tools; Apple silicon, macOS 15+ |

```
docs/            protocol, per-platform guides, media for this README
shared/          what both apps use: i18n strings, sprite atlases, icon
core/            Rust crate with the logic both apps share: sessions, behaviour, animation, hooks
windows/         Rust workspace: clawdy (app) + clawdy-hook (hook helper), installer
macos/           Rust workspace: Clawdy.app (menu bar, Dock) + clawdy-hook
site/            the website
tools/           GIF previews and README media from the sprite atlases
```

The GIFs above are rendered from the same sprite atlases the app draws (`python tools/readme_media.py`).

## Credits
Pixel art drawn for this project. Clawdy is an unofficial fan project inspired by Claude's mascot.

## License
MIT. See [LICENSE](LICENSE).
