# Clawdy for macOS: build plan

This file is everything needed to build the macOS app **on a Mac**. The Windows app comes first,
so by the time you read this, `windows/` may already show working code for each part.
Behaviour must match [PROTOCOL.md](PROTOCOL.md) exactly; this file covers only what is specific to macOS.

## 0. Getting started on the Mac

```bash
git clone https://github.com/byun1u/clawdy ~/Work/Projects/MY/clawdy
cd ~/Work/Projects/MY/clawdy
claude      # then: "Read CLAUDE.md and docs/macos.md and start the macOS app, step 1"
```

Needed: macOS 27 (Golden Gate) or newer for development (the app itself targets **macOS 14+**),
Xcode with the macOS 27 SDK, Homebrew, `brew install xcodegen`.

## 1. What the Mac app does

Same states, timings, list and focusing behaviour as Windows (PROTOCOL.md §4–5). Differences:

| | macOS |
|---|---|
| Where the pet lives | **Notch mode** (default on screens with a notch): the pet sits beside the notch in a black "ear" that visually extends the notch, like a Dynamic Island. **Menu bar mode**: the animated pet is an `NSStatusItem` |
| Choice | Settings → "Where Clawdy lives": *Next to the notch* / *Menu bar*. The notch option is shown only if `NSScreen.main?.safeAreaInsets.top > 0` |
| Walking (`waiting` after first reminder) | Notch mode: walks along the bottom edge of the ear (the ear widens a little). Menu bar mode: the status item image plays a walk-in-place cycle |
| Click | Popover / panel below the pet with the waiting list |
| Monitor | Main screen only (`NSScreen.main`, follow changes) |
| Pet size | The menu bar is ~24 pt high: use the compact atlas (`*-compact.json`, 39×28) at the Retina backing scale (×2 px per cell), the full atlas only where it fits (notch ear). Same choice rule as PROTOCOL §5.4: the biggest that fits the bar's height |
| Themes | Default, New Year, Automatic (PROTOCOL §5.5): the New Year atlases, `hat_fall`, snow all the time |
| Not on macOS | `knocked` and the side-taskbar scenes (PROTOCOL §5.4) are Windows taskbar behaviours |
| Away / locked / Do Not Disturb | Idle time from `CGEventSource.secondsSinceLastEventType`, lock from the `com.apple.screenIsLocked` / `screenIsUnlocked` distributed notifications; Focus has no public API: skip bubbles only when it can be detected |
| Menu | Our own panel in the system light/dark theme like on Windows (CLAUDE.md), not `NSMenu`: Position, Pet theme, Language, Start at login, Check for updates, Quit |

## 2. Architecture

```
Clawdy.app
├─ Contents/MacOS/Clawdy           main app (LSUIElement = YES: no Dock icon)
└─ Contents/MacOS/clawdy-hook      hook helper (Swift command-line target)
```

| Component | Responsibility | Key APIs |
|---|---|---|
| `HookServer` | Unix socket server `/tmp/clawdy-<uid>.sock`, one JSON line per event | `socket/bind/listen` on a background `DispatchQueue`, or Network.framework `NWListener` with `NWEndpoint.unix` |
| `HookInstaller` | Merge our entries into `~/.claude/settings.json` (rules in PROTOCOL §1); watch for `~/.claude` to appear | `JSONSerialization` (keep key order: use an ordered parse or edit text carefully), `DispatchSource.makeFileSystemObjectSource` |
| `SessionStore` | Session model and aggregate mascot state, `claude_pid` liveness check every 10 s | `kill(pid, 0)` |
| `ProcessWatcher` | Is Claude running (CLI `claude` processes, Claude Desktop app) | `NSWorkspace.shared.runningApplications` (bundle id of Claude Desktop, check `com.anthropic.claudefordesktop`), `proc_listallpids` + `proc_name` for the CLI |
| `MascotView` | Sprite animation from `shared/sprites` atlas | `CALayer` with `contents` = `CGImage` frame, `magnificationFilter = .nearest`; one timer per state, stop when hidden |
| `NotchHost` | Borderless `NSPanel` hugging the notch | `NSScreen.auxiliaryTopLeftArea/auxiliaryTopRightArea` for the notch geometry, `.nonactivatingPanel`, level `.statusBar`, `collectionBehavior = [.canJoinAllSpaces, .stationary, .fullScreenAuxiliary]` |
| `MenuBarHost` | `NSStatusItem` with per-frame `button.image` | `NSStatusBar.system.statusItem(withLength:)`; image not a template (colored pet) |
| `ListPopover` | Waiting list | `NSPopover` (menu bar) / child `NSPanel` (notch), SwiftUI content inside is fine |
| `Focuser` | Bring the **existing** session window forward | see §3 |
| `Settings` | placement, theme, autostart, language override | `UserDefaults`, `SMAppService.mainApp.register()` for login item |
| `L10n` | `shared/i18n/en.json`, `uk.json` copied into the bundle | `Locale.preferredLanguages.first?.hasPrefix("uk")` → uk, else en |

### Hook helper (`clawdy-hook`)
- Reads stdin JSON, builds the message from PROTOCOL §2. `host`: walk parent processes with
  `sysctl(KERN_PROC_PID)` → `kp_eproc.e_ppid`; Claude Desktop ancestor → `desktop-code`, VS Code → `vscode`, else `cli`.
- `term`: `TERM_PROGRAM`, `TERM_SESSION_ID`, `ITERM_SESSION_ID`, `TMUX_PANE`. Also send the **tty** of
  `claude_pid` (`proc_pidinfo` / `devname`): Terminal.app and iTerm2 can find a tab by tty.
- 200 ms connect timeout, always exit 0, no output.

## 3. Focusing the existing window

| Host | How |
|---|---|
| Terminal.app | AppleScript: for each window/tab, compare `tty of tab` with the session's tty → `set selected tab`, `set index of window to 1`, `activate` |
| iTerm2 | AppleScript: sessions have `tty` → `select` the session, its tab and window |
| Ghostty, Warp, others | activate the app (`NSRunningApplication.activate`); no reliable tab API |
| VS Code | `open -a "Visual Studio Code" "<cwd>"` focuses the window that has that folder open |
| Claude Desktop (Code tab) | activate Claude Desktop; `claude://code/...` links for a specific session are not documented |
| Claude Desktop chat | `claude://claude.ai/chat/<id>` when the id is known, otherwise activate |

Apple Events need `NSAppleEventsUsageDescription` in Info.plist; macOS asks the user once per target app.

## 4. Claude Desktop chats and Design on macOS

Try this first (it does not work on Windows, but may on macOS): Electron apps build their
accessibility tree for third-party assistive apps when the client sets the attribute
**`AXManualAccessibility` = true** on the app's `AXUIElement`. With Accessibility permission,
Clawdy can then look for the "Stop response" button / streaming indicator and the chat title.
Steps:
1. `AXUIElementCreateApplication(pid)`, `AXUIElementSetAttributeValue(app, "AXManualAccessibility", kCFBooleanTrue)`.
2. Dump the tree with Accessibility Inspector; find stable markers (prefer roles and AX identifiers over visible text).
3. Poll at most every 2 s, and only while Claude Desktop runs.
If it does not work, fall back to activity only: Claude Desktop running → `idle`; macOS has no public
API to read other apps' notifications.

## 5. Signing and distribution

| Step | Tool |
|---|---|
| Apple Developer Program | $99/year, needed for Developer ID. Without it: ad-hoc signing only, users must use System Settings → Privacy & Security → "Open Anyway" (or `xattr -dr com.apple.quarantine`) |
| Sign app + helper | Xcode "Developer ID Application", Hardened Runtime on |
| Notarize | `xcrun notarytool submit Clawdy.dmg --keychain-profile … --wait`, then `xcrun stapler staple` |
| Package | DMG (`hdiutil create` or `create-dmg`) |
| Updates | PROTOCOL §7: GitHub `releases/latest`, tag = version, menu "Check for updates" / "Update to X.Y.Z". Asset `Clawdy-X.Y.Z.dmg` (or `.zip`); install = replace `/Applications/Clawdy.app` and relaunch (a small helper process). Add the asset name to PROTOCOL §7 first |

## 6. Known macOS 27 issues
Developer-forum reports for macOS 27 betas: `NSStatusItem` hover/drag/highlight/occlusion
regressions, some fixed in beta 5, plus a new `expandedInterfaceDelegate`
([thread](https://developer.apple.com/forums/thread/836113)). Test the menu bar mode on the current
build early. macOS 27 also hides symbol images in `NSMenu` by default (release notes).

## 7. Order of work (each step ends with something you can run)
1. XcodeGen `project.yml` in `macos/`: app target (LSUIElement) + `clawdy-hook` CLI target, bundled in `Contents/MacOS`.
2. `MenuBarHost` with a placeholder animated sprite.
3. `NotchHost` + notch detection + settings switch.
4. `HookServer` + `clawdy-hook` + `HookInstaller` → states from real Claude Code sessions.
5. `SessionStore`, reminder cycle, walking, bubble.
6. `ListPopover` + `Focuser`.
7. L10n, autostart, Settings window.
8. Claude Desktop AX experiment (§4).
9. Sign, notarize, DMG, README GIFs for macOS.

## 8. Acceptance checklist
- [ ] Notch mode on a notched MacBook; menu bar mode on an external display / non-notch Mac.
- [ ] States from a real CLI session: working → waiting → wave at 5 min → walking → reminder at 10 min.
- [ ] Permission prompt → bubble at once.
- [ ] No Claude running → sleeping.
- [ ] Click → list with correct durations; row → the right Terminal/iTerm tab comes forward.
- [ ] `~/.claude/settings.json` keeps the user's own hooks; uninstall removes only ours.
- [ ] uk system language → Ukrainian strings.
- [ ] Idle CPU ≈ 0%, RAM < 30 MB.
