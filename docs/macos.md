# Clawdy for macOS: build task

This file is everything needed to build the macOS app **on a Mac**. The Windows app is done
(v0.1.6), so `windows/` shows working code for every part: read it when a step here says
"as on Windows". Behaviour must match [PROTOCOL.md](PROTOCOL.md) exactly; this file covers only
what is specific to macOS.

## 0. Getting started on the Mac

```bash
git clone https://github.com/byun1u/clawdy ~/Work/Projects/MY/clawdy   # or git pull
cd ~/Work/Projects/MY/clawdy
claude      # then: "Read CLAUDE.md and docs/macos.md and start the macOS app, step 1"
```

Needed: Xcode with the current SDK, Homebrew, `brew install xcodegen`.

Development machines (both on macOS 27):

| Mac | Notch | Tests |
|---|---|---|
| MacBook Air M1, 13.3" | no | top bar (default), Dock; the oldest Apple silicon Mac |
| MacBook Air M4 | yes | notch (default), top bar, Dock |

### 0.1 Supported Macs and macOS versions

- **Apple silicon only** (M1 and newer): build for `arm64` only (`ARCHS = arm64`), no Intel slice.
  Universal binaries and Intel testing are out of scope.
- **macOS 15 Sequoia and newer** (15, 26 Tahoe, 27): deployment target
  `MACOSX_DEPLOYMENT_TARGET = 15.0`. Every API in this file exists on 15 (notch geometry,
  `SMAppService`, `NSPanel`, `NSStatusItem`, `CGWindowListCopyWindowInfo`, AX, `NWListener` with a
  Unix endpoint, `CGEventSource`, SwiftUI in panels), so no fallbacks are needed. Anything newer than
  15 only behind `if #available(...)`; treat availability warnings as errors.
- macOS 26 changed the look of the menu bar (transparent by default) and of the Dock: check the
  light/dark choice (§1) and the bar readings (§1.1, §2, §4) on 15 as well as on 26/27.
- **Testing macOS 15**: the two Macs run macOS 27. macOS 15 runs in a free virtual machine on Apple
  silicon (UTM or `tart`, built on Apple's Virtualization framework). A VM has no notch: use it for
  the top bar and Dock places, start at login, hooks and the list. Test 15 and the current macOS
  before every release.

## 1. The task

Build `Clawdy.app` for macOS with the same states, timings, reminders, list and focusing as the
Windows app (PROTOCOL §4–7). The pet can live in **three places**, picked in Settings →
"Where Clawdy lives":

| Place | Offered on | Default | Section |
|---|---|---|---|
| **Next to the notch**: in black "ears" that extend the notch sideways, like a Dynamic Island | Macs with a notch (§3.1) | **yes**, on Macs with a notch | §3 |
| **Top bar**: in the menu bar's free space, left of the status icons (Wi-Fi, battery, clock) | every Mac | **yes**, on Macs without a notch | §2 |
| **Next to the Dock**: beside the Dock's icons, **left or right** of them (above or below on a side Dock), like the free area of the Windows taskbar | every Mac | no | §4 |

So a Mac with a notch offers 3 places (default: notch), a Mac without a notch offers 2 (default:
top bar). The default is picked from the hardware on first run; after that the user's choice is
kept. Each place has its own **Side** setting where it applies: notch (left or right ear),
Dock (left or right of the icons; on a side Dock, above or below them). The top bar has no side:
the pet is always next to the status icons.

When the chosen place is not available right now (lid closed with an external display, so no notch),
the pet uses the default place of the current screen and goes back when the chosen place returns.
The Settings item says why it is greyed out. Re-check on
`NSApplication.didChangeScreenParametersNotification` and on Dock preference changes.

### 1.1 The pet hides with its bar

The pet lives on its bar, so when the bar is hidden the pet is hidden too, and it comes back with
the bar (fade or slide with it, ≤ 0.2 s; the state, timers and reminders keep running while hidden):

| Bar hidden because | Top bar place | Dock place | Notch place |
|---|---|---|---|
| A fullscreen app on the pet's display | hidden; shown while the menu bar slides down (mouse at the top) | hidden; shown while the Dock slides in | stays: the notch area is black in fullscreen (`.fullScreenAuxiliary`) |
| "Automatically hide and show the menu bar" | shown only while the menu bar is shown | not affected | not affected |
| Dock "Automatically hide and show the Dock" | not affected | shown only while the Dock is shown | not affected |

Detecting it (verify each on the Mac first, pick the one that works on macOS 15 to 27; none needs a
permission):
- fullscreen: `NSWorkspace.activeSpaceDidChangeNotification`, then whether the frontmost window
  covers the whole screen (`CGWindowListCopyWindowInfo` bounds);
- menu bar or Dock shown right now: the on-screen bounds of the menu bar window and of the Dock's
  window in `CGWindowListCopyWindowInfo` (they move off screen when hidden), read every ~250 ms only
  while the bar is set to hide or a fullscreen app is in front; otherwise no polling;
- settings: `defaults` `com.apple.dock autohide`, `NSGlobalDomain _HIHideMenuBar` (also
  `AppleMenuBarVisibleInFullscreen`), re-read on their change notifications.

A bubble that is due while the pet is hidden waits and shows when the pet comes back; the waiting list
still opens from the menu.

### 1.2 Accessibility permission

Ask only when a feature really needs it, at the moment it is first used, with a short explanation
of that feature, and never again after a "no" (the menu has an item to grant it later). Features:
exact app-menu edge in the top bar (§2), exact Dock icons (§4), Claude Desktop chats (§6). Without
the permission everything works on estimates.

Shared by all places:

| | macOS |
|---|---|
| Click | Panel with the waiting list, opened away from the bar (below the top bar or the notch, above the Dock) in the system light/dark theme |
| Monitor | Notch: the built-in display. Top bar and Dock: the main display (`NSScreen.main`, follow changes) |
| Themes | Default, New Year, Automatic (PROTOCOL §5.5): New Year atlases, `hat_fall`, snow. Colours for a light bar (PROTOCOL §5.5) wherever the bar under the pet is light: top bar and Dock follow the system appearance; the notch ears are always black, so always the dark-bar colours |
| Away / locked / Do Not Disturb | Idle time from `CGEventSource.secondsSinceLastEventType`, lock from the `com.apple.screenIsLocked` / `screenIsUnlocked` distributed notifications; Focus has no public API: skip bubbles only when it can be detected |
| Menu (right-click) | Our own panel like on Windows, not `NSMenu`: Where Clawdy lives, Side, Pet theme, Language, Start at login, Check for updates / Update to X.Y.Z, Quit |
| Fullscreen apps, hidden bars | §1.1 |
| Size rule | As PROTOCOL §5.4, counted in **pixels**: the biggest pet (full 52×38, compact 39×28) at the largest integer scale that fits the bar's thickness × `backingScaleFactor` (3 empty rows above the head allowed). A new, smaller atlas would need GIF approval first |

Nothing slow on the main thread (the Windows app froze the taskbar when it did that): window list
reads, AX reads, file and network work go to a background queue; the main thread only draws.

## 2. Top bar (menu bar)

Works like the Windows horizontal taskbar (PROTOCOL §5.4), with the menu bar as the bar:

```
 Apple  App  File  Edit  View  Window  Help       [ free space ......🐾 ]  ⏺ ᯤ 🔋 12:00
 |------ app menus (frontmost app) ------|        |----- pet's zone -----|  status items
```

- **Zone**: the free space between the right end of the frontmost app's menus and the leftmost
  status item. Home is at the right end of the zone, next to the status items.
- **Window**: a borderless, transparent `NSPanel`, `.nonactivatingPanel`, level `.statusBar`,
  `collectionBehavior = [.canJoinAllSpaces, .stationary, .ignoresCycle]`, only as big as the pet
  (plus the walk path while walking). Clicks outside the pet's pixels pass through
  (`ignoresMouseEvents` switched by hit-testing), so app menus underneath still work.
- **Status items' left edge**: `CGWindowListCopyWindowInfo(.optionOnScreenOnly)`, windows at
  `kCGStatusWindowLevel` (25) on the main display; bounds and owner need no permission. Re-read
  every 2 s and on app activation (`NSWorkspace.didActivateApplicationNotification`); menu bar
  managers (Bartender, Ice) move items, and the re-read follows them.
- **App menus' right edge**: with Accessibility permission, the frontmost app's `AXMenuBar`
  children frames (ask for it as in §1.2). Without it, assume the menus can reach the screen centre
  and keep the zone to the right half.
- **Walking** (waiting after the first reminder): along the zone.
- **Knocked away**, as on Windows (`knocked` clip, PROTOCOL §5.4 rules: the zone shrinks from one
  side only, by at most four frame lengths, past a quarter of the frame):
  - a **new status icon** appears (an app adds one, a hidden one is shown) and the status items
    grow to the left into the pet's place: the icon knocks the pet away to the left;
  - another app comes to the front and its **menus grow** into the pet's place: knocked to the right.
  Moving to another display, a scaling change or the bar coming back from hiding never knocks.
- **No room** (zone narrower than the pet): fall back to an `NSStatusItem` of fixed width whose
  `button.image` is the current frame (not a template image), walking in place. Back to the free
  space when room returns.
- **Needs permission scene**: the second pet comes out of the status icons and hops over the
  nearest ones onto the pet's head (as the vertical-taskbar scene, PROTOCOL §5.4, using the status
  items' bounds as the icons).
- **Size**: the menu bar is 24 pt (`NSStatusBar.system.thickness`): 48 px on Retina → full pet at
  1 px per cell. On a non-Retina external display (24 px) nothing fits: compact at 1 px per cell is
  the closest; check it with the user.
- **Hidden menu bar, fullscreen**: §1.1.

## 3. Next to the notch

```
 Apple  App  File  Edit        ████[🐾]█████ notch █████████        ⏺ ᯤ 🔋 12:00
                                   ^ left ear              ^ right ear
```

- **Geometry from the system, never hard-coded**: `NSScreen.safeAreaInsets.top` (> 0 ⇒ notch),
  `auxiliaryTopLeftArea` and `auxiliaryTopRightArea` (the usable menu bar left and right of the
  camera housing; zero size without a notch). Notch rect = the gap between the two areas, height =
  `safeAreaInsets.top`. All values are in points and change with the display's "Looks like"
  scaling, so recompute on every screen change.
- **Window**: borderless `NSPanel`, `.nonactivatingPanel`, level above the menu bar,
  `collectionBehavior = [.canJoinAllSpaces, .stationary, .fullScreenAuxiliary, .ignoresCycle]`,
  `hasShadow = false`. It covers the notch plus one ear: a black shape with the notch's bottom
  corner radius on the outer bottom corners, so the notch looks a little wider.
- **Side**: left or right ear (default right). The ear is as narrow as possible (pet width + 4 pt).
  Before showing it, check that it does not cover status items (right ear) or app menus (left ear)
  with the readings from §2; if it would, use the other ear; if both are taken, use the top bar.
- **Size**: the notch height is the bar's thickness (§1 size rule). Notched MacBooks are all
  Retina; expect the full pet at 1 px per cell and verify on each model (§3.1).
- **Walking**: the ear widens smoothly (animate the panel frame, ≤ 0.3 s) to about three pet
  lengths and the pet walks inside it; it narrows again when walking stops.
- **Needs permission scene**: the second pet drops from behind the notch's edge onto the pet's head.
- **Knocked away**: a new status icon that grows under the right ear (or app menus growing under
  the left ear) knocks the pet away from the notch; it then moves to the other ear if that one is
  free, else to the top bar.

### 3.1 Macs with a notch

The pet must work on every one of them. Values come from the API at run time, so the code needs no
model table; this table is for testing, filled in by running `Clawdy --print-screen` (a debug flag
that prints `safeAreaInsets`, both auxiliary areas, `backingScaleFactor` and the picked pet size for
every display) on the real machine at each "Looks like" scaling.

| Model | Years | Notch height / width (pt) at default scaling | Tested |
|---|---|---|---|
| MacBook Pro 14" (M1 Pro/Max, M2 Pro/Max, M3, M4, M5 families) | 2021 → | measure | |
| MacBook Pro 16" (same families) | 2021 → | measure | |
| MacBook Air 13.6" (M2, M3, M4, M5) | 2022 → | measure | |
| MacBook Air 15" (M2, M3, M4, M5) | 2023 → | measure | |

Rules for anything not in the table:
- A future model with a **hole-punch camera** instead of a notch (reported for OLED MacBook Pros)
  still reports a top safe area: treat any `safeAreaInsets.top > 0` as a notch and place the ears
  beside the reported camera gap.
- No insets ⇒ no notch ⇒ the notch place is not offered, whatever the model.
- External displays never have a notch.

## 4. Next to the Dock

The closest to Windows: the Dock is the taskbar, its icons are the taskbar icons.

```
                     ┌──────────────────────────────────┐
         🐾          │  🗂  🌐  📝  💬  ⚙️  │  🗑  │      (pet left of the Dock, or right of it)
 ────────────────────┴──────────────────────────────────┴──────────── screen bottom
```

- **Dock position** (`defaults read com.apple.dock orientation`: bottom / left / right) and size
  (`tilesize`, `autohide`, `magnification`); watch for changes (re-read on
  `com.apple.dock.prefchanged` distributed notification, or every few seconds).
- **Bar thickness**: the Dock's strip = the difference between `NSScreen.frame` and
  `visibleFrame` on the Dock's edge. Windows never enter this strip, so the pet standing in it
  covers nothing, like the free area of the Windows taskbar.
- **Dock icons' frames**: with Accessibility permission, the Dock process's `AXList` children
  (one per icon, plus the separator and Trash). Without the permission, estimate the Dock's extent
  from `tilesize` and the number of items in `persistent-apps`, `persistent-others` and running
  apps; check the estimate against the AX frames on the Mac before relying on it.
- **Zone**: the strip beside the Dock on the chosen side, from the Dock's end to the screen edge.
  Home is next to the Dock (like Windows, where home is next to the icons).
- **Bottom Dock**: the pet stands on the screen's bottom edge and walks along the zone, as on the
  Windows horizontal taskbar.
- **Side Dock** (left or right): Side = above or below the icons; the pet hops up and down the zone
  instead of walking, as on the Windows vertical taskbar (PROTOCOL §5.4).
- **Knocked away**: a new Dock icon (an app that is not kept in the Dock starts) widens the Dock
  into the pet's place → the `knocked` clip, same rules as PROTOCOL §5.4. Magnification while the
  mouse is over the Dock is not a new icon: read the frames at rest and ignore growth that comes
  back within a second.
- **Needs permission scene**: the second pet comes out of the Dock icons nearest to the pet and
  hops over them onto its head, exactly as on Windows (PROTOCOL §5.4).
- **Window**: borderless transparent `NSPanel` at the Dock's level (`CGWindowLevelForKey(.dockWindow)`),
  `[.canJoinAllSpaces, .stationary, .ignoresCycle]`, clicks outside the pet pass through.
- **Size**: the Dock is usually much thicker than the top bar (`tilesize` 16–128 pt, default about
  48 pt + padding), so the pet can be bigger here: the §1 size rule, but at most 2 pt per cell.
- **Light/dark**: the Dock follows the system appearance; use the light-bar colours in light mode.
- **Dock hides automatically, or a fullscreen app**: the pet is shown only while the Dock is shown
  (§1.1); while shown it stands on the screen edge beside the Dock as usual.

## 5. Architecture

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
| `ProcessWatcher` | Is Claude running (CLI `claude` processes, Claude Desktop app) | `NSWorkspace.shared.runningApplications` (check Claude Desktop's bundle id), `proc_listallpids` + `proc_name` for the CLI |
| `Atlas` / `MascotView` | Sprites from `shared/sprites` atlases, frame timing like `windows/clawdy/src/anim.rs` (first-tick reset, catch-up cap) | `CALayer` with `contents` = `CGImage` frame, `magnificationFilter = .nearest`; redraw only on frame change, stop when hidden |
| `Placement` | Offered places, default, fallback, side, zone and icons (§1–4) from screens, status items, app menus and the Dock | `NSScreen`, `CGWindowListCopyWindowInfo`, `AXUIElement` (optional), Dock defaults |
| `TopBarHost` | Free-space panel in the menu bar, plus the `NSStatusItem` fallback | §2 |
| `NotchHost` | Black ear panel beside the notch | §3 |
| `DockHost` | Panel beside the Dock, walking or hopping, knock, icon scene | §4 |
| `ListPanel` / `Bubble` | Waiting list and reminder bubbles | child `NSPanel`, SwiftUI or AppKit content inside |
| `Focuser` | Bring the **existing** session window forward | §7 |
| `Settings` | place, side per place, theme, autostart, language override | `UserDefaults`, `SMAppService.mainApp.register()` for start at login |
| `Updater` | PROTOCOL §7, off the main thread | `URLSession` |
| `L10n` | `shared/i18n/en.json`, `uk.json` copied into the bundle | `Locale.preferredLanguages.first?.hasPrefix("uk")` → uk, else en |

### Hook helper (`clawdy-hook`)
- Reads stdin JSON, builds the message from PROTOCOL §2. `host`: walk parent processes with
  `sysctl(KERN_PROC_PID)` → `kp_eproc.e_ppid`; Claude Desktop ancestor → `desktop-code`, VS Code → `vscode`, else `cli`.
- `term`: `TERM_PROGRAM`, `TERM_SESSION_ID`, `ITERM_SESSION_ID`, `TMUX_PANE`. Also send the **tty** of
  `claude_pid` (`proc_pidinfo` / `devname`): Terminal.app and iTerm2 can find a tab by tty.
- Short connect timeout (Windows uses 4 ms), always exit 0, no output, < 20 ms in total.

## 6. Claude Desktop chats and Design on macOS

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

Ask for the Accessibility permission as in §1.2, when this feature is first used.

## 7. Focusing the existing window

| Host | How |
|---|---|
| Terminal.app | AppleScript: for each window/tab, compare `tty of tab` with the session's tty → `set selected tab`, `set index of window to 1`, `activate` |
| iTerm2 | AppleScript: sessions have `tty` → `select` the session, its tab and window |
| Ghostty, Warp, others | activate the app (`NSRunningApplication.activate`); no reliable tab API |
| VS Code | `open -a "Visual Studio Code" "<cwd>"` focuses the window that has that folder open |
| Claude Desktop (Code tab) | activate Claude Desktop; `claude://code/...` links for a specific session are not documented |
| Claude Desktop chat | `claude://claude.ai/chat/<id>` when the id is known, otherwise activate |

Apple Events need `NSAppleEventsUsageDescription` in Info.plist; macOS asks the user once per target app.

## 8. Signing and distribution

| Step | Tool |
|---|---|
| Apple Developer Program | $99/year, needed for Developer ID. Without it: ad-hoc signing only, users must use System Settings → Privacy & Security → "Open Anyway" (or `xattr -dr com.apple.quarantine`) |
| Sign app + helper | Xcode "Developer ID Application", Hardened Runtime on |
| Notarize | `xcrun notarytool submit Clawdy.dmg --keychain-profile … --wait`, then `xcrun stapler staple` |
| Package | DMG (`hdiutil create` or `create-dmg`) |
| Updates | PROTOCOL §7: GitHub `releases/latest`, tag = version, menu "Check for updates" / "Update to X.Y.Z". Asset `Clawdy-X.Y.Z.dmg` (or `.zip`); install = replace `/Applications/Clawdy.app` and relaunch (a small helper process). Add the asset name to PROTOCOL §7 first |

## 9. Known macOS 27 issues
Developer-forum reports for macOS 27 betas: `NSStatusItem` hover/drag/highlight/occlusion
regressions, some fixed in beta 5, plus a new `expandedInterfaceDelegate`
([thread](https://developer.apple.com/forums/thread/836113)). Test the status item fallback on the
current build early. macOS 27 also hides symbol images in `NSMenu` by default (release notes).

## 10. Order of work (each step ends with something you can run)
1. XcodeGen `project.yml` in `macos/`: app target (LSUIElement) + `clawdy-hook` CLI target, bundled in `Contents/MacOS`.
2. `Atlas` + `MascotView`: the default pet animating in a plain test window; `--print-screen`.
3. `NotchHost` on the development MacBook Air: ear beside the notch, both sides, walking ear.
4. `DockHost`: bottom and side Dock, both sides, walking and hopping, knock by a new Dock icon.
5. `TopBarHost`: free-space zone from status items (and app menus with AX), walking, knock,
   status item fallback. Test on an external display or a Mac without a notch.
6. `Placement`: offered places per Mac, default, fallback and return (lid closed, scaling,
   displays added or removed, Dock hiding), Settings.
7. `HookServer` + `clawdy-hook` + `HookInstaller` → states from real Claude Code sessions.
8. `SessionStore`, reminder ladder, bubbles, needs-permission scenes for all three places.
9. `ListPanel` + `Focuser`.
10. Themes (New Year, snow), light/dark bars, L10n, autostart, menu, updates.
11. Claude Desktop AX experiment (§6).
12. Sign, notarize, DMG, README/site GIFs and screenshots for macOS (README.md and README.uk.md
    together; the site's macOS "coming soon" becomes a download).

## 11. Acceptance checklist
- [ ] Mac with a notch: 3 places offered, notch by default; Mac without a notch: 2 places, top bar
      by default.
- [ ] Notch on the MacBook Air M4 at every "Looks like" scaling; both ears; walking ear.
- [ ] `--print-screen` values recorded in §3.1 for every notched model the user can reach.
- [ ] Top bar on an external display and on a Mac without a notch: the pet sits left of the status
      icons, walks in the free space, is knocked when app menus grow, falls back to a status item
      when there is no room; app menus under the panel stay clickable.
- [ ] Dock at the bottom, left and right; pet on both sides; Dock sizes small to large; new app
      icon knocks the pet; needs-permission scene over the Dock icons.
- [ ] Top bar: a new status icon knocks the pet; app menus growing knock it.
- [ ] Hiding (§1.1): fullscreen app → pet hidden in the top bar and Dock places and back with the
      bar; menu bar auto-hide and Dock auto-hide → pet shown only with its bar; notch stays.
- [ ] Accessibility is asked only when a feature needs it, once, and a "no" is respected.
- [ ] Lid closed with an external display → default place of that screen; lid open → back.
- [ ] Spaces, Stage Manager: nothing overlaps or gets stuck.
- [ ] States from a real CLI session: working → waiting → wave at 5 min → walking → reminder at 10 min.
- [ ] Permission prompt → bubble at once.
- [ ] No Claude running → sleeping.
- [ ] Click → list with correct durations; row → the right Terminal/iTerm tab comes forward.
- [ ] `~/.claude/settings.json` keeps the user's own hooks; uninstall removes only ours.
- [ ] uk system language → Ukrainian strings.
- [ ] Light and dark appearance, Default and New Year themes, in all three places.
- [ ] Without Accessibility permission everything still works (estimates instead of exact frames).
- [ ] Idle CPU ≈ 0%, RAM < 30 MB; nothing slow on the main thread.
- [ ] `arm64` only; builds with deployment target 15.0 with no availability warnings; runs in a
      VM on macOS 15 and on both Macs on macOS 27.
- [ ] MacBook Air M1 13.3" (no notch): 2 places, top bar by default; MacBook Air M4: 3 places,
      notch by default.
