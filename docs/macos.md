# Clawdy for macOS: build task

This file is everything needed to build the macOS app **on a Mac**. The Windows app is done
(v0.1.6), so `windows/` shows working code for every part: read it when a step here says
"as on Windows". Behaviour must match [PROTOCOL.md](PROTOCOL.md) exactly; this file covers only
what is specific to macOS.

## 0. Getting started on the Mac

```bash
git clone https://github.com/byun1u/clawdy ~/Work/Projects/MY/clawdy   # or git pull
cd ~/Work/Projects/MY/clawdy
claude      # then: "Read CLAUDE.md and docs/macos.md and start the macOS app, step 0"
```

Needed: Xcode with the current SDK (SDK, `codesign`, `notarytool`; run `sudo xcodebuild -license accept`
once), Rust via `rustup` (target `aarch64-apple-darwin`). The app is Rust + `objc2`, not Swift
(ANALYSIS §4.1), so no Xcode project is needed.

Build and run (bundle id `io.github.byun1u.clawdy`). Once per Mac, `macos/dev-cert.sh` creates a
self-signed "Clawdy Dev" code signing identity in the login keychain; `bundle.sh` signs with it,
so the designated requirement (bundle id + certificate) stays the same across rebuilds and the
Accessibility permission is kept (an ad-hoc signature changes with every build). Releases use
Developer ID (§8).
```bash
macos/dev-cert.sh                                  # once per Mac
macos/bundle.sh && open macos/build/Clawdy.app     # release build → macos/build/Clawdy.app
(cd core && cargo test)                            # shared logic tests
(cd macos && cargo clippy --all-targets -- -D warnings)
```

Development machines (both on macOS 27). Work started on the M1 (no notch); the M4 has a notch.
Models verified in step 0.

| Mac (as told by the user) | Notch | Tests |
|---|---|---|
| MacBook Air M1, 13" | no | top bar (default), Dock; the oldest Apple silicon Mac. **First machine** |
| MacBook Air M4 15" (`Mac16,13`) | yes | top bar (never under the camera), Dock |

### Step 0: identify the Macs and their screens (on each Mac, before any code)

Run and record the results in a "Development Macs" table here (commit it; no serial numbers):
```bash
sysctl -n hw.model machdep.cpu.brand_string      # model identifier (e.g. MacBookAir10,1) and chip
system_profiler SPHardwareDataType | grep -E "Model Name|Model Identifier|Chip|Memory"
system_profiler SPDisplaysDataType               # panel resolution, "UI Looks like", Retina, each display
sw_vers                                          # macOS version and build
```
Then, in System Settings → Displays, list every "Looks like" option the built-in display offers
(and "Show all resolutions"), because the pet must be checked at each of them. Once `--print-screen`
exists (step 2), add its output for every option. If a model differs from the table above, fix this
file and CLAUDE.md before going on.

### Step 0b: testing on Macs we do not have (research)

The user has two Macs; the app must work on every Apple silicon Mac and display. Before writing the
placement code, **research how macOS developers handle this** (Apple's Human Interface Guidelines
and AppKit docs on the notch, safe areas and display scaling; open-source notch and menu bar apps
such as Boring Notch, NotchNook-like projects, Ice, Hidden Bar, Stats; developer forums), and write
the findings here as rules.

**Rules** (research done 2026-12-17: Ice, Boring Notch, NotchDrop, DynamicNotchKit, three Claude notch
apps, Apple docs and forums; checked on the M1 where marked ✓):

1. **Never branch on the model**: read geometry at run time, lay out in points, recompute on
   `NSApplication.didChangeScreenParametersNotification`. A model table is for tests only.
2. **Notch** = `safeAreaInsets.top > 0` **and** both `auxiliaryTopLeftArea` and
   `auxiliaryTopRightArea` present. Rect: x = left area's `maxX`, width = right area's `minX` −
   left area's `maxX`, height = `safeAreaInsets.top` (as Ice's `frameOfNotch`). No hard-coded
   widths or "+4" fudges (Boring Notch drifted on new models, boring.notch#1760).
3. **Menu bar height** = `frame.maxY − visibleFrame.maxY` of that screen (✓ 30 pt on the M1; the
   WindowServer "Menubar" window at layer 24 is also 30 pt high). **Never `NSStatusBar.thickness`**:
   it says 22 here and 24 on a 14" Pro whose strip is about 34 (Apple forum 779268).
4. **Built-in display** = `CGDisplayIsBuiltin` of the screen's `NSScreenNumber`; not among the
   screens ⇒ lid closed ⇒ no notch place (NotchDrop).
5. **Dock** without permission: its side and thickness from `frame` vs `visibleFrame`, plus
   `com.apple.dock` `orientation`, `tilesize`, `autohide`, `magnification`
   (`CFPreferencesCopyAppValue`). AX `AXList` frames only when `AXIsProcessTrusted()`.
   The Dock's layer-20 window is full-screen on macOS 27 (✓ 1440×900): its bounds say nothing
   about the icons; use it only for "shown or hidden" (`kCGWindowIsOnscreen`, alpha).
6. **Status items are a hint, not a must** ✓: from a terminal process `CGWindowListCopyWindowInfo`
   showed no layer-25 windows at all on macOS 27.3 (7 on-screen windows in total). Menu bar
   managers (Ice, Bartender) and "Allow in the Menu Bar" hide items too. Step 4 re-checks it from
   the real app; until then the zone must work with an empty list (keep to the right of the
   screen centre, as without AX).
7. **Fullscreen and hidden bars** without polling: `NSWorkspace.activeSpaceDidChangeNotification`,
   frontmost app changes, `NSApp.currentSystemPresentationOptions`, and
   `NSWindow.didChangeOcclusionStateNotification` on our own panel. No private CGS calls
   (Ice uses `CGSSpaceGetType`; it can break in any release).
8. **Multiple displays**: read each screen on its own (Ice#114 used one display's height for all);
   AX menu bar readings belong to the active screen only.
9. **Safe defaults**: a missing or odd reading (zero sizes, a notch wider than half the screen, a
   bar thicker than 60 pt) ⇒ the top bar status item, and a log line.
10. **One pure layout function** (`Placement`): plain values in (frame, visibleFrame, safe top,
    auxiliary areas, scale, Dock prefs, status item and menu rects), frames out; unit-tested with
    the table below and every "Looks like" option.
11. **Diagnostics**: `--print-screen`, `--debug-layout` overlay (no menu item: the user wants the menu short)
    (every screen's frame, visibleFrame, safe insets, auxiliary areas, scale; no personal data)
    with a "Display" field in the bug template; a pre-release before each release.
12. **VMs** (`tart set --display 1512x982pt`, UTM) for odd sizes and scales and for macOS 15;
    they never have a notch.

Known values (for the test table; measure the rest with `--print-screen`):

| Model, "Looks like" | Values (pt) | Source |
|---|---|---|
| MacBook Air M1 13", 1440×900, macOS 27.3 | no notch; menu bar strip 30 (`thickness` 22); Dock strip 60 (bottom, tilesize 40) | ✓ our M1 |
| MacBook Air M5 13.6", 1470×956, macOS 27.2 | safe top 32; each auxiliary area 645.5 wide ⇒ notch ≈ 179 | boring.notch#1760 |
| MacBook Pro 14" M2 Pro | safe top 34, `thickness` 24 (scaling not stated) | Apple forum 779268 |
| MacBook Pro 16", MacBook Air 15" | not found yet | |


### Development Macs (step 0 results)

| | MacBook Air M1 | MacBook Air M4 |
|---|---|---|
| Model identifier, chip, memory | `MacBookAir10,1`, Apple M1 (7-core GPU), 8 GB | `Mac16,13` (MacBook Air 15"), Apple M4 (10-core GPU), 16 GB |
| macOS | 27.3 (26C62) | 27.0.1 (26A434) |
| Built-in display | 13.3" Retina LCD, panel 2560×1600, no notch (`safeAreaInsets` all 0, no auxiliary areas) | 15.3" Liquid Retina, panel 2880×1864, notch |
| "Looks like" in use | 1440×900 pt at scale 2 (2880×1800 px backing) | 1710×1107 pt at scale 2 (3420×2214 px backing) |
| "Looks like" options (scale 2) | 1024×640, 1280×800 (default), 1440×900, 1680×1050; also 825×525 among the HiDPI modes | with the notch strip: 1024×663, 1280×828, 1440×932, 1710×1107, 1920×1243; 16:10 without it (the strip is off, no notch reported): 960×600, 1024×640, 1280×800, 1440×900, 1710×1068, 1920×1200 |
| "Show all resolutions" (scale 1) | 800×600, 840×525, 1024×768, 1152×720, 1280×800, 1440×900, 1650×1050, 2048×1280, 2560×1600 | 1920×1200, 2048×1280, 2048×1326, 2560×1600, 2560×1656, 2880×1800, 2880×1864 |
| `NSStatusBar.system.thickness` | **22 pt** (not 24) | 22 pt |
| Menu bar strip (`frame` − `visibleFrame`, top) | **30 pt** at 1440×900 | 34 pt at 1710×1107 (safe top 33.5) |
| Notch (pt, at each mode with the strip) | none | 111×20 (1024×663), 139×25 (1280×828), 156×28 (1440×932), **185×33.5** (1710×1107), 208×37.5 (1920×1243), 222×40 (2048×1326), 277×50 (2560×1656), 312×56 (2880×1864); menu bar strip 26, 26, 29, 34, 38, 41, 51, 57 |
| Dock (bottom, `tilesize` 40, magnification on, no auto-hide) | strip 60 pt (`visibleFrame.minY`) | tilesize 67, no magnification: strip 93 pt |
| Appearance | Dark | |

Modes were read with `CGDisplayCopyAllDisplayModes` (usable for desktop GUI). Two readings differ
from §2: the status bar thickness API says 22 pt while the menu bar strip is 30 pt on macOS 27, so
the pet size must come from the measured strip, not from a constant (§2 "Size"). `--print-screen`
output for each option goes here (only 1440×900 measured so far: menu bar 30 pt, Dock strip 60 pt,
top bar pet compact at 2 px per cell).

### 0.1 Supported Macs and macOS versions

- **Apple silicon only** (M1 and newer): build for `arm64` only (`ARCHS = arm64`), no Intel slice.
  Universal binaries and Intel testing are out of scope.
- **macOS 15 Sequoia and newer** (15, 26 Tahoe, 27): deployment target
  `MACOSX_DEPLOYMENT_TARGET=15.0` (set for cargo in `macos/.cargo/config.toml`, and
  `LSMinimumSystemVersion` 15.0 in Info.plist). Every API in this file exists on 15 (notch geometry,
  `SMAppService`, `NSPanel`, `NSStatusItem`, `CGWindowListCopyWindowInfo`, AX, Unix sockets,
  `CGEventSource`), so no fallbacks are needed. Anything newer than 15 only behind a run-time
  version check (`objc2` `available!`).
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
| **Top bar**: in the menu bar's free space, left of the status icons (Wi-Fi, battery, clock) | every Mac | **yes** | §2 |
| **Next to the Dock**: beside the Dock's icons, **left or right** of them (above or below on a side Dock), like the free area of the Windows taskbar | every Mac | no | §4 |

Every Mac offers 2 places (default: top bar; a place beside the notch was tried and dropped,
§3). After the first run the user's choice is kept. The Dock has a **Side** setting (left or right
of the icons; on a side Dock, above or below them). The top bar has no side: the pet is always
next to the status icons, and on a notched Mac never under the camera.

When the chosen place is not available right now (no room beside the Dock),
the pet uses the top bar and goes back when the chosen place returns.
The Settings item says why it is greyed out. Re-check on
`NSApplication.didChangeScreenParametersNotification` and on Dock preference changes.

### 1.1 The pet hides with its bar

The pet lives on its bar, so when the bar is hidden the pet is hidden too, and it comes back with
the bar (fade or slide with it, ≤ 0.2 s; the state, timers and reminders keep running while hidden):

| Bar hidden because | Top bar place | Dock place |
|---|---|---|---|
| A fullscreen app on the pet's display | in the menu bar while it is slid down (mouse at the top), as built below | hidden; shown while the Dock slides in |
| "Automatically hide and show the menu bar" | shown only while the menu bar is shown | not affected | not affected |
| Dock "Automatically hide and show the Dock" | not affected | shown only while the Dock is shown | not affected |

Detecting it (verify each on the Mac first, pick the one that works on macOS 15 to 27; none needs a
permission):
- fullscreen: `NSWorkspace.activeSpaceDidChangeNotification`, then whether the frontmost window
  covers the whole screen (`CGWindowListCopyWindowInfo` bounds);
- menu bar or Dock shown right now: the on-screen bounds of the menu bar window and whether the
  Dock's window is on screen in `CGWindowListCopyWindowInfo` (the Dock's window is full-screen on
  macOS 27, so its bounds do not move; step 0b rule 5), read every ~250 ms only
  while the bar is set to hide or a fullscreen app is in front; otherwise no polling;
- settings: `defaults` `com.apple.dock autohide`, `NSGlobalDomain _HIHideMenuBar` (also
  `AppleMenuBarVisibleInFullscreen`), re-read on their change notifications.

**As built for the top bar over a full-screen app** (2026-12-18, the user's wish: the pet lives in
the menu bar whenever the bar is there):
- Detection: an app's own full-screen Space is read from the Spaces list (`screens::spaces`,
  `current_full`). The window size alone misses it on a notched Mac: the full-screen window starts
  below the camera strip (M4: 1710×1073 on a 1107 pt display).
- Status item: it is in the menu bar itself, so it is never covered: it slides down with the bar
  and keeps animating. Its bubble is a window of its own: it shows only while the bar is slid
  down (the mouse rule below), never over the app. Its New Year snow panel stays on its desktop
  (not brought to the app's Space, not faded: it slides away and back with the desktop; hidden,
  it faded in after the desktop came back and the snow seemed to load again, the user saw), and
  a copy of that snow shows in the slid-down bar (`TopBar::mirror`, as below). Each Space's
  menu bar shows its own copy of the item, redrawn only when the button displays: the button is
  marked for display on every new frame, or a bar sliding in showed the pet as first drawn
  (asleep) and it jumped up (measured). While that bar is up the pet waits (unseen).
  Before it widens (walking, the needs-permission scene) the status item is made again
  (`TopBar::go_leftmost`, the same pet and snow layers): macOS puts a new item left of all the
  others, so it grows into the free space. An item that came later (the system's Now Playing)
  stood left of it and was torn away from the other icons (the user saw). Checked on the M4: the
  widened item left of Now Playing, back home right next to it, a click opens the list.
  Without Accessibility that is all a status item can do: other apps' status items are in no AX
  reading and not in the window list (macOS 27), so a new icon cannot knock it. With
  Accessibility (the panel) a new icon knocks the pet away: the apps with status items are
  re-read every 2 s (~8 ms a read, M4) and the running apps every second (macOS sends no launch
  notice for apps without a Dock icon, most menu bar apps: before, their icons stood under the pet
  until the 5 min full scan). Checked on the M4: an agent app's icon and its later second icon
  knocked the pet within a read, and it came back when the app quit.
  Note: the app opened from Finder/`open` has Accessibility only if Clawdy itself was granted it;
  started from Terminal it inherits Terminal's, so tests from Terminal run the panel place.
- Panel (with AX): the pet stays on its own desktop (it slides away and back with the desktop, no
  blink), and a copy of it in a second panel (`TopBar::mirror`, full-screen auxiliary, on the
  app's own Space so it slides away and back with that Space and its bar) shows only while the
  bar is slid down. New Year: the copy shows the desktop snow's own flakes (white: that bar is
  black), not a snow of its own, so going between them shows one snow going on (two snows, the
  user saw "a mass replaced by another"; checked: the same 52 flake pixels in both windows). The bar gives no signal (AX says y 0 and the
  window list says on screen whether it is shown or not, measured), so the mouse is read every
  25 ms while a full-screen Space is shown:
  - the bar slides down 0.2 s after the mouse reaches the top edge: the copy shows 195 ms after;
  - it stays while the mouse is over the bar **or over the app's title bar and toolbar, which
    slide down with it, and about a bar's height below them** (TextEdit on the M4: down to
    136–144 pt, not 34). That title bar is a window of the app's own at the bar's bottom, the
    display's width; its bottom is read once each time the bar slides down
    (`screens::full_screen_keep`, + bar height + 8 pt; no such window: 4 bar heights);
  - out of that zone the bar goes about 0.13–0.18 s later: the copy goes 125 ms after the mouse
    left (`HIDE_MS`); an open menu of the bar keeps it (layer 101 windows, our own bubble and
    list excluded);
  - "Show menu bar in full screen" (`AppleMenuBarVisibleInFullscreen`) keeps it shown.
- In the slid-down bar the copy behaves as the pet: its bubble shows there (never while the bar is
  up), and the click target follows it (every Space + full-screen auxiliary while it is shown), so
  a click opens the list. The list and the menu close when the app goes full screen.
- Leaving full screen by the keyboard brings no Space notice and the Spaces list says "full
  screen" ~0.7 s longer: while a full-screen Space is shown it is read every 100 ms, then looks
  are fast for a moment; the pet and its click target are back ~0.8 s after the keystroke.
- Checked on the M4 (macOS 27.0.1) by driven tests recorded at 30 fps and read frame by frame:
  entering and leaving full screen, Ctrl+←/→ between it and the desktop (the pet slides with the
  desktop), the bar revealed and left quickly, slowly (2 pt steps down to 200 pt) and from the
  title bar, the File menu open, a click on the copy, states idle / working / waiting /
  needs-permission (bubble), status item mode (`CLAWDY_NO_AX=1`). The copy shows and goes within
  one frame of the bar's own icons; no pet and no bubble while the bar is up.
- Known limit: the system's own "stop recording" capsule (shown while the screen is recorded) is
  in no app's AX status items, so the panel's pet can stand over it.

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
| Click | Panel with the waiting list, opened away from the bar (below the top bar, above the Dock) in the system light/dark theme |
| Monitor | The main display (`NSScreen.main`, follow changes) |
| Themes | Default, New Year, Automatic (PROTOCOL §5.5): New Year atlases, `hat_fall`, snow. Colours for a light bar (PROTOCOL §5.5) wherever the bar under the pet is light: top bar and Dock follow the system appearance |
| Away / locked / Do Not Disturb | Idle time from `CGEventSource.secondsSinceLastEventType`, lock from the `com.apple.screenIsLocked` / `screenIsUnlocked` distributed notifications; Focus has no public API: skip bubbles only when it can be detected |
| Menu (right-click) | Our own panel like on Windows, not `NSMenu`: Where Clawdy lives, Side, Pet theme, Language, Start at login, Check for updates / Update to X.Y.Z, Quit |
| Fullscreen apps, hidden bars | §1.1 |
| Size rule | As PROTOCOL §5.4, counted in **pixels**: the biggest pet (full 52×38, compact 39×28) at the largest integer scale that fits the bar's thickness × `backingScaleFactor` (3 empty rows above the head allowed). A new, smaller atlas would need GIF approval first |

Nothing slow on the main thread (the Windows app froze the taskbar when it did that): window list
reads, AX reads, file and network work go to a background queue; the main thread only draws.

## 2. Top bar (menu bar)

**As built (step 4, 2026-12-17), two modes** (`macos/clawdy/src/topbar.rs`):
- **With Accessibility** (asked once, §1.2): a click-through panel over the whole free space,
  from the frontmost app's menus to the status items. Both edges come from AX (`ax.rs`,
  `menubar.rs`): `AXMenuBar` of the frontmost app, `AXExtrasMenuBar` of every app (on macOS 27
  other apps' status items are not in the window list, step 0b rule 6). The pet walks the whole
  space; a new status icon knocks it to the left, longer app menus to the right (`knock_dir`,
  checked on the M1 with a test item). Reading is event-driven on a background thread: app
  launched, quit or activated → read after 250 ms (a launched app again at 1 s and 5 s); apps
  with items every 30 s; a full scan of every app (~3 s, mostly waiting) every 5 min. The panel
  is not over fullscreen apps (no `.fullScreenAuxiliary`).
- **Without Accessibility, or a menu bar that hides itself**: the pet inside our own
  `NSStatusItem` button: macOS keeps its room next to the icons and hides it with the bar;
  walking widens the item to the left; no knocks (nothing can cover it). The app starts this
  way and moves into the panel once AX gives both edges (then reads again: our item's removal
  moves the other items).
- **Height and size**: the feet stand on the icons' line, `menu_ground` = bar/2 − 9 pt (M1,
  30 pt bar: icons and clock end 6 pt above the bar's bottom, measured on screenshots), not on
  the bar's edge. The pet is the biggest whose body fits from there to the bar's top with up to
  3 rows cut (PROTOCOL §5.4): 30 pt bar → compact at 2 px (1 pt) per cell, its body as tall as
  the icons; only the peaks of jumps and, New Year, the pompom's top row reach past the top.
  Lying down (sleep) is one art row lower than standing, as drawn in the atlas.
- **Colours** follow the bar's own appearance (the see-through bar follows the wallpaper).
- **Measured**, release build, M1: panel 11–12 MB, CPU 0.07 % asleep, 0.4 % typing; status item
  11 MB, 0.03 % asleep. App 1 MB.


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
  `kCGStatusWindowLevel` (25) on the main display; bounds and owner need no permission. **Not seen
  from a terminal on macOS 27.3** (step 0b rule 6): verify from the app first, else work without it. Re-read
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
- **Size**: read the menu bar's height at run time, never assume it. On the M1 with macOS 27,
  `NSStatusBar.system.thickness` = 22 pt but the strip above `visibleFrame` = 30 pt (step 0
  results). Size and height as built: see "As built" above (feet on the icons' line). On a non-Retina external display (24–30 px) compact at 1 px per cell is the closest;
  check it with the user.
- **Hidden menu bar, fullscreen**: §1.1.

## 3. The notch: no place of its own (dropped)

Tried on the MacBook Air M4 on 2026-12-18 and dropped by the user ("not now"); do not re-open without
them. What was learned, so nobody tries the same again:
- The camera housing covers **exactly** the rect the system reports (gap between
  `auxiliaryTopLeftArea` and `auxiliaryTopRightArea`, `safeAreaInsets.top` high): a colour grid drawn
  there was photographed, and nothing shows inside it but its small rounded bottom corners. There are
  no pixels around the camera to use.
- A black "ear" beside it never matches the housing: an LCD's black is lit.
- With a transparent ear the pet is just the top bar pet next to the camera; walking behind the
  housing (the pet disappears and comes out on the other side) did not look good; poses made of the
  approved frames (hanging upside down from the housing's bottom edge, peeking out from behind it)
  did not either.
- Other apps that use the notch (pets in black ears, hover-expanding islands): research of
  2026-12-18, e.g. claudepet.com, github.com/joboyx/my-island-pet, shimejiko.app, mac-pet.com,
  github.com/sk-ruban/notchi, github.com/farouqaldori/vibe-notch.

What stays: the notch geometry is read (rule 2, `--print-screen`, `--debug-layout`) so that the top
bar pet never stands or walks under the camera (`placement::top_bar`, `topbar.rs`): the status items
are right of the notch, the pet stays right of it too.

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
  Home is at the zone's far end, the screen's edge, as on Windows (next to the tray, or at the
  taskbar's left end); mirrored left of the icons, as in the Windows left zone (the user chose
  this 2026-12-18: the same facing as Windows, the wide scene opening towards the icons).
- **Bottom Dock**: the pet stands on the screen's bottom edge and walks along the zone, as on the
  Windows horizontal taskbar.
- **Side Dock** (left or right): Side = above or below the icons; the pet hops up and down the zone
  instead of walking, as on the Windows vertical taskbar (PROTOCOL §5.4).
- **Knocked away**: a new Dock icon (an app that is not kept in the Dock starts) widens the Dock
  into the pet's place → the `knocked` clip, same rules as PROTOCOL §5.4. Magnified icons that
  reach the pet knock it too (the user asked for it). The mouse counts as over the Dock up to the
  magnified icons' top (strip + `largesize` − `tilesize` + 8 pt): the mouse on a magnified icon's
  top keeps the Dock magnified (M1: the Trash's top 76 pt up in a 60 pt strip).
- **Needs permission scene**: the second pet comes out of the Dock icons nearest to the pet and
  hops over them onto its head, exactly as on Windows (PROTOCOL §5.4).
- **Window**: borderless transparent `NSPanel` at the Dock's level (`CGWindowLevelForKey(.dockWindow)`),
  `[.canJoinAllSpaces, .stationary, .ignoresCycle]`, clicks outside the pet pass through.
- **Size**: the Dock is usually much thicker than the top bar (`tilesize` 16–128 pt, default about
  48 pt + padding), so the pet can be bigger here: the §1 size rule. As on Windows (PROTOCOL
  §5.4) at most the display's scale in pixels per cell, the full pet first at each scale: on
  a Retina display with tilesize 40 the full pet at 2 px (52×38 pt), not the compact one blown
  up to 3 px (the user asked for the best-looking art; changed 2026-12-18).
  The contact shadow under the second pet's feet (side Dock scenes) is drawn like on Windows
  (`core::anim::contact_shadow`, shared).
- **Light/dark**: the Dock follows the system appearance; use the light-bar colours in light mode.
- **Dock hides automatically, or a fullscreen app**: the pet is shown only while the Dock is shown
  (§1.1); while shown it stands on the screen edge beside the Dock as usual. Full-screen apps
  (done 2026-12-18, every place, `screens::Cover`). A window on every Space
  (`.canJoinAllSpaces`) also shows in apps' full-screen Spaces, and macOS draws it there as a
  switch ends, 2–3 frames before any notice (screen recording at 60 fps, M1, macOS 27.3); no
  window setting is "every desktop but not full-screen Spaces" (eight tried, every window level
  too; adding a window to chosen Spaces through the WindowServer is refused on macOS 27). So
  the pet's windows are on every Space (`screens::EVERY`: they stay put while desktops switch)
  on a desktop with no full-screen Space next to it, and live on one Space
  (`screens::FOLLOW`, ordered in on each desktop at the Space notification, `App::look`) on a
  desktop next to one (Ctrl+arrow and swipes reach only a neighbour, with no notice before the
  switch ends) and for 1.5 s after an app comes to the front (it may take the user to its
  full-screen Space; that notice comes before the switch ends). The Space order comes from the
  WindowServer (`screens::spaces`, `CGSCopyManagedDisplaySpaces`, not public API, looked up at
  run time; without it always `FOLLOW`). Into an app's full-screen Space they never go. Leaving
  a desktop next to a full-screen Space the pet slides out with it and shows on the next one
  when the switch ends. A full-screen window on the
  pet's desktop (`screens::full_screen_app`: a layer-0 window of another app as big as the main
  display, about 0.5 ms, no permission; looked for every frame for 0.5 s and every 100 ms for
  2 s after a click or an app switch, else every 2 s) turns the pet invisible at once; once the
  app is in its own full-screen Space the pet is visible again on its desktop and slides back
  in with it; still on the desktop a second later (a call, a game) it is ordered out and fades
  back in (0.25 s) when the mode ends. No bubble, list or menu meanwhile. Checked frame by frame
  in screen recordings: desktop 1 → 2 → Claude Desktop full screen → 2 → 1 (no frame over
  Claude, the pet slides in with desktop 2), a native full-screen enter and exit, and a
  call-like borderless full-screen mode after a click (no frame over it). An auto-hiding Dock:
  step 5.

- **Reduce Motion** (system setting): the UI fades (the pet back after a full-screen app, the
  auto-hidden Dock) are instant; the pet's own animations stay (they are what it shows).

## 5. Architecture

Rust, like Windows. AppKit, Core Animation and Core Graphics through the `objc2` crates
(`objc2-app-kit`, `objc2-quartz-core`, `objc2-core-graphics`, `objc2-foundation`); no Swift, no
Xcode project. Code layout:

```
core/                 clawdy-core: platform-free logic for both apps, unit-tested on both
                      (moved from windows/clawdy/src: anim, scenes, behavior, sessions,
                      hooks_install, i18n; Win32 calls stay in windows/)
macos/                Cargo workspace
├─ clawdy/            the app (objc2), depends on ../core
├─ clawdy-hook/       hook helper (std only + serde_json; Unix socket)
└─ bundle.sh          cargo build --release → Clawdy.app (Info.plist, binaries, shared/ data), codesign
```

```
Clawdy.app
├─ Contents/MacOS/Clawdy           main app (LSUIElement = YES: no Dock icon)
├─ Contents/MacOS/clawdy-hook      hook helper
└─ Contents/Resources/             sprite atlases, i18n, icon
```

`core/` changes must keep the Windows app building: check it from the Mac with
`cargo check --target x86_64-pc-windows-msvc` in `windows/` and run its tests on Windows (CI).

| Component | Responsibility | Key APIs |
|---|---|---|
| `HookServer` | Unix socket server `/tmp/clawdy-<uid>.sock`, one JSON line per event | `socket/bind/listen` on a background `DispatchQueue`, or Network.framework `NWListener` with `NWEndpoint.unix` |
| `HookInstaller` | Merge our entries into `~/.claude/settings.json` (rules in PROTOCOL §1); watch for `~/.claude` to appear | `JSONSerialization` (keep key order: use an ordered parse or edit text carefully), `DispatchSource.makeFileSystemObjectSource` |
| `SessionStore` | Session model and aggregate mascot state, `claude_pid` liveness check every 10 s | `kill(pid, 0)` |
| `ProcessWatcher` | Is Claude running (CLI `claude` processes, Claude Desktop app) | `NSWorkspace.shared.runningApplications` (check Claude Desktop's bundle id), `proc_listallpids` + `proc_name` for the CLI |
| `Atlas` / `MascotView` | Sprites from `shared/sprites` atlases, frame timing from `core/src/anim.rs` (first-tick reset, catch-up cap) | `CALayer` with `contents` = `CGImage` frame, `magnificationFilter = .nearest`; redraw only on frame change, stop when hidden |
| `Placement` | Offered places, default, fallback, side, zone and icons (§1–4) from screens, status items, app menus and the Dock | `NSScreen`, `CGWindowListCopyWindowInfo`, `AXUIElement` (optional), Dock defaults |
| `TopBarHost` | Free-space panel in the menu bar, plus the `NSStatusItem` fallback | §2 |
| `DockHost` | Panel beside the Dock, walking or hopping, knock, icon scene | §4 |
| `ListPanel` / `Bubble` | Waiting list and reminder bubbles | child `NSPanel`, our own drawing (Core Graphics, Core Text) like the Windows popup |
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

**Experiment results (step 12, 2026-12-18, M1, macOS 27.3, Claude Desktop 19.x):**
- Setting `AXManualAccessibility` = true works (`AXEnhancedUserInterface` is refused, -25208).
  Before it the window has 10 groups and 3 buttons; 2 s after it, the whole web content: one
  `AXWebArea`, ~316 nodes (groups, static texts, links, buttons, headings, lists).
- Stable markers: buttons and headings carry English `AXDescription` labels ("Hide sidebar",
  "Search", "Recents", "Pinned", "Use incognito", "Dictate", "Use voice mode", "Model: …",
  "Permission mode: …"); the Claude/Code switch is an `AXRadioGroup` ("Claude", "Code"). DOM ids
  (`_r_8_`) and class lists (`cds-btn…`) are generated and change between builds: do not use them.
- Every chat in the sidebar is an `AXLink` whose `AXURL` is `https://claude.ai/chat/<uuid>`
  (projects `…/project/<uuid>`), its text is the chat title: the list can open the exact chat
  with `claude://claude.ai/chat/<uuid>` (§7).
- Not seen yet: the markers of a reply in progress (expected: a "Stop response" button in the
  composer) and of a finished or waiting chat in the sidebar. Seeing them needs a chat that is
  streaming while the tree is read; sending a message from the user's account was not done in
  an unattended run. Next: with the user, read the tree every 2 s during a reply and note what
  appears and disappears (labels and roles only).
- Cost to keep in mind: with the attribute on, Chromium keeps the accessibility tree of the
  renderer up to date for the life of the app (some CPU in Claude Desktop while it renders).
  Read only while Claude Desktop runs, at most every 2 s, and only when the user turns the
  feature on.
- Notification Center's store (`~/Library/Group Containers/group.com.apple.usernoted/db2/db`,
  SQLite: `app`, `record`, `delivered`…) was readable from a terminal that has Full Disk Access;
  whether Clawdy can read it without that permission is not known, and it is undocumented.
  Claude Desktop's bundle id is `com.anthropic.claudefordesktop`.
- Live check with the user (2026-12-18): while a reply streams the composer shows a
  **"Stop response"** button (from send to the end; "Send message" before, "Retry" / "Read aloud"
  after); the chat's title is the label of the "‹title›, rename session" button (a new chat is
  "New chat" for a second first). Shipped (step 12): titles stay in memory, nothing about chats
  is written to disk or logs.

## 7. Focusing the existing window

**As built (2026-12-18, universal):** the host app is the outermost `.app` among the Claude Code
process's ancestors (an editor's helper app counts as the editor), with the pid of its own
process. tmux first: `select-window`/`select-pane` on the hook's `TMUX_PANE` (and `switch-client`
when no client shows its session), run with the server's own binary and socket (`TMUX`), then the
client's terminal. Terminal.app and iTerm2 by `tty` (AppleScript); WezTerm `wezterm cli
activate-pane`; kitty `kitten @ focus-window` (needs its remote control); any other terminal or
editor (VS Code, Cursor, Windsurf, VSCodium, Ghostty, Warp, Alacritty…): the window whose title has
the session's folder is raised with Accessibility, then the app is activated; VS Code is no longer
opened with `open -a … <folder>` (that could open a new window). Checked on the M1: Terminal.app
(`--focus-pid`, a development flag); the others are not installed here and were checked by build
only.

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
| Sign app + helper | `codesign --options runtime --timestamp -s "Developer ID Application: …"` (helper first, then the app) |
| Notarize | `xcrun notarytool submit Clawdy.dmg --keychain-profile … --wait`, then `xcrun stapler staple` |
| Package | DMG (`hdiutil create` or `create-dmg`) |
| Updates | PROTOCOL §7: GitHub `releases/latest`, tag = version, menu "Check for updates" / "Update to X.Y.Z". Asset `Clawdy-X.Y.Z.dmg` (or `.zip`); install = replace `/Applications/Clawdy.app` and relaunch (a small helper process). Add the asset name to PROTOCOL §7 first |

## 9. Known macOS 27 issues
Developer-forum reports for macOS 27 betas: `NSStatusItem` hover/drag/highlight/occlusion
regressions, some fixed in beta 5, plus a new `expandedInterfaceDelegate`
([thread](https://developer.apple.com/forums/thread/836113)). Test the status item fallback on the
current build early. macOS 27 also hides symbol images in `NSMenu` by default (release notes).

## 10. Order of work (each step ends with something you can run)
0. Identify the Macs and screens (§0 step 0); research and rules for untested Macs (§0 step 0b).
1. ✅ `core/` crate: move the platform-free modules out of `windows/clawdy` (Windows still builds and
   its tests pass); `macos/` Cargo workspace with `clawdy` + `clawdy-hook`; `bundle.sh` makes a
   runnable `Clawdy.app` (LSUIElement) with both binaries in `Contents/MacOS`.
2. ✅ `Atlas` + `MascotView` (`macos/clawdy/src/pet.rs`): the pet animating in a test window
   (`Clawdy [--state <name>] [--new-year] [--light] [--compact] [--zoom <n>]`); `--print-screen`,
   `--debug-layout`. Frame images are cached and walking only moves the layer; the app sleeps
   until `Player::next_due` instead of ticking every 25 ms. Release build, M1: CPU 0.03 % asleep,
   0.4 % typing or walking.
3. ✅ `Placement` (`macos/clawdy/src/placement.rs`): `layout(readings, choice)` → place, display,
   zone, home, pet size and the fallback reason; `offered` and `default_place`. Pure, 13 unit
   tests (`cargo test` in `macos/`): M1 at 24 and 30 pt bars, notched Air and Pro values from step
   0b at several scalings, lid closed, external display main, both ears taken, odd readings, Dock
   bottom/left/right, both sides, no room, auto-hidden Dock, Dock estimate without AX.
   `--print-screen` now also prints what `layout` picks for each place.
   Found on the M1: without AX the Dock estimate (kept items × tilesize) ends ~50 pt before the
   real Dock (running apps that are not kept, separators): step 5 must count those or use AX
   before the pet stands next to the Dock. Status items unknown → the top bar uses the status
   item until step 4 reads their edge.
4. ✅ `TopBarHost` on the M1 (`topbar.rs`, §2 "As built"): panel over the whole free space
   with AX (walks it, knocked from both sides), status item without; feet on the icons' line;
   plays every state in turn until the hooks (step 8). `CLAWDY_LOG=1` prints the free space.
   To check by hand: fullscreen app and menu bar auto-hide; a light wallpaper; Ice/Bartender;
   the first-run Accessibility prompt from the bundle (`open macos/build/Clawdy.app`).
5. ✅ `DockHost` on the M1 (`dock.rs`, run with `--place dock [--side left|right]`): a click-through
   panel beside the icons at level 21, feet on the icons' line (`dock_ground`), sized from the
   Dock **at rest** (compact at 1.5 pt per cell for the 60 pt strip of tilesize 40, at most
   2 pt). Measured on the M1 (tilesize → strip): 16 → 36, 28 → 48, 40 → 60, 48 → 74, 64+ → 77
   (a Dock too long for the display is kept 41 pt from each edge and its icons shrink to ~53).
   - Icons at rest: with AX the `AXList` frame and one tile's size, read in the background only
     when the mouse is not over the Dock; without AX `dock_length` from counts (prefs, running
     apps that are not kept, recent apps), capped at the display width − 82 pt, icon size capped
     at strip − 20.
   - Resizing the Dock (the visible frame, checked every second) sizes the pet again; launches and
     quits are read every 0.5 s for 6 s (a new icon knocks the pet ~1 s after the launch).
   - Magnification (with AX): a listen-only event tap (an AppKit global monitor does not see
     moves over the Dock) wakes a reader that follows the list's frame every 40 ms while the
     mouse is over the Dock; magnified icons that reach the pet knock it; the pet's size never
     follows them.
   - **Room for every animation**: a side is offered only when the zone fits the widest clip
     (`core::anim::WIDEST`, the attention scene: 112 or 84 cells; a side Dock: two pets);
     `dock_sides` lists them for Settings, a chosen side without room falls back (`NoRoom`).
     With 24 icons the M1's side Dock and a tilesize-64 Dock have none.
   - Checked on the M1: bottom Dock both sides, knock by a launched app and by magnification,
     tilesize 16/28/64 on the fly, left Dock above and below the icons (tilesize 16). The user's
     Dock settings were restored from a backup afterwards.
   - Release, M1: 11 MB, CPU 0.12 % asleep.
   - To check on other hardware (audit 2026-12-18): `DOCK_FLOOR` 5.5 pt, `DOCK_STRIP_EXTRA` 20,
     `DOCK_MARGIN` 41 and the 0.41 × tile icon line were measured on the M1 (scale 2, tilesize
     16–64). With AX the icons are read; these stay starting values and the fallback without
     it. Check them on a scale-1 external display and on a Mac with another screen size.
   - Auto-hiding Dock (done 2026-12-18, needs AX): the Dock's list frame is past the display's
     edge while hidden (M1, macOS 27.3: y 900 on a 900 pt display, 836 shown). The Dock
     reader thread (the one for magnification) also runs while the mouse is near the edge and
     until the Dock has slid out again; the pet fades in and out (0.2 s) when the Dock is half
     way, so it goes with the slide (recorded: in within 0.13 s, out 0.1 s after the Dock). No
     clicks and no bubble while hidden (the bubble's text waits). Without AX the pet stays.
     Checked with the user's Dock set to hide and restored from a backup afterwards.
6. ✅ Places (`app.rs`, `settings.rs`): the controller hosts the pet in one place and moves it.
   - Settings in `UserDefaults` (`io.github.byun1u.clawdy`): `place` = topbar / dock,
     `dockSide` = left / right (a `notch` from an earlier build reads as unset). The first run saves the default
     (`default_place`: top bar on the M1). `--place`, `--side` override them, unsaved. A bare
     `target/.../Clawdy` (no bundle) uses the domain `Clawdy`: test settings with the bundle.
   - The place used is `placement::layout`'s: the chosen one when available, else the fallback
     (no Dock room → top bar); it goes back by itself.
   - Checked again on display or scaling changes (`NSApplicationDidChangeScreenParameters`, which
     also restarts the place; the Dock's resize fires it too), app launches and quits, settings
     changes (read every 5 s; the menu in step 11 applies its own at once) and every 30 s.
   - Checked on the M1 with the bundle: first run saved `topbar`; `place dock` → right of the
     icons; `dockSide left` → left; tilesize 64 → no room → top bar; tilesize 40 → back to the
     Dock on the left; `place topbar` → top bar. Release: CPU 0.14–0.17 % asleep (one wake a
     second to follow the free space; the bar reader could wake the main thread instead),
     10–12 MB.
   - Settings UI (offered places, greyed out with the reason, sides from `dock_sides`) comes
     with the menu, step 11.
7. Dropped: a place beside the notch (§3, the user's decision of 2026-12-18 after trying it on the
   M4). Instead the top bar keeps off the camera on notched Macs.
8. ✅ `HookServer` + `clawdy-hook` + `HookInstaller` (`hooks.rs`, `procs.rs`, `clawdy-hook`):
   - Socket `clawdy.sock` in the user's temp folder (`confstr(_CS_DARWIN_USER_TEMP_DIR)`, 0700),
     0600, peers checked with `getpeereid`; a socket that answers = another Clawdy, which keeps
     running alone (PROTOCOL §3 updated first). Events wake the main thread at once (main
     dispatch queue); `Store` + `Brain` give the base state and reminders (bubbles: step 9).
   - Helper: parent chain with `proc_pidinfo`; Claude Code is found by its path (`…/claude` or
     `~/.local/share/claude/versions/2.1.352`, whose process name is the version, not
     `claude`); host from an ancestor in `Claude.app` (desktop-code) or VS Code; `tty` of the
     Claude process (`/dev/ttys000`) for focusing (step 10). Median 3.9 ms, p95 4.9 ms, exit 0,
     no output, no prompt or tool content (checked).
   - Processes every 5 s on a thread (~1 ms): Claude running, sessions whose process died.
   - Hooks: `--install-hooks` / `--uninstall-hooks [--settings <path>]`; installed copies (in an
     Applications folder) add them by themselves when Claude starts. Checked on a copy of the
     user's settings (merge next to the user's own hooks, backup, uninstall restores it exactly),
     then installed for real: Claude Code picked the hooks up in the running session at once
     and the pet showed `Working` from this very session.
   - `--demo` / `--state <name>` still play the test states.
   - dotclaude keeps `hooks` per OS (`osSpecificSettingsKeys`), so the Mac's hook path does not
     reach the Windows PC.
9. ✅ Reminders, bubbles and the needs-permission scene (`bubble.rs`, `app.rs`): the brain's
   reminders (`core::behavior`, the same ladder as Windows) play the wave or the scene and show
   the Windows bubble texts for 8 s (waiting / N chats, needs your approval, the return line,
   error). The bubble is our own click-through panel (13 pt semibold, the Windows sizes and
   colours, system light/dark), its tail at the pet: below the menu bar, above a bottom Dock,
   beside a side Dock; it follows the pet while it walks. Focus / Do Not Disturb: no public API,
   so only away and snooze (the brain) hold bubbles back.
   - Scene per place, as on Windows: the drawn wide clip (112/84 cells) in the top bar and beside
     a bottom Dock, opening towards the icons as on Windows (the home is at the zone's far end;
     left of the Dock it is mirrored; the status item widens while a wide clip plays); on a side Dock the scripted hops with the second pet coming
     out of the Dock icons in its own panel (`GuestLayer`, icon centres from the Dock's extent).
   - Checked on the M1 with `--demo` states: bubbles in the top bar (panel and, with
     `CLAWDY_NO_AX=1`, status item) and both Dock sides; the scene on both Dock sides, in the
     widened status item, and on a left Dock (tilesize 16) with the guest; the user's Dock was
     restored afterwards.
10. ✅ `ListPanel` + `Focuser` (`list.rs`, `focus.rs`, `app.rs`): a click on the pet opens the
    list of waiting sessions (the Windows list: 300 pt, header, rows with the status dot, title,
    host and "waiting 5 min", hover, system light/dark), next to the pet away from its bar;
    opening it snoozes reminders (PROTOCOL §5.3). A click on a row brings that session's existing
    tab forward and closes the list; a click elsewhere closes it.
    - Clicks: the status item's own window, or a transparent panel kept over the pet
      (`ignoresMouseEvents` false) while the pet's panel lets clicks through; both read by a local
      event monitor (no Objective-C classes), outside clicks by a global one.
    - Focus: from the session's `claude` process up to the first `.app`. Parents come from
      `PROC_PIDT_SHORTBSDINFO`: the full info is refused for the root-owned `login` between
      Terminal and the shell. Terminal.app / iTerm2 by `tty` with AppleScript (`osascript`),
      VS Code with `open -a … <cwd>`, Claude Desktop and other apps with `open` (LaunchServices:
      `NSRunningApplication.activate` is refused to a background app since macOS 14).
    - The hardened runtime refuses Apple Events silently without
      `com.apple.security.automation.apple-events`: `Clawdy.entitlements`, signed in `bundle.sh`.
    - Checked on the M1: click on the pet → list with a waiting session → click on the row → the
      session's Terminal tab came to the front (from Finder).
11. ✅ Themes, menu, settings (`menu.rs`, `glass.rs`, `settings.rs`, `pet.rs::snow`); updates
    move to step 13 (no macOS release or asset name in PROTOCOL §7 yet).
    - Pet theme Automatic / Default / New Year: Automatic = 15 December to 15 January (local
      date, as on Windows), re-checked every 5 s; New Year atlases, the beanie falling off every
      3–6 min while idle, snow. Snow is a `CAEmitterLayer` (the GPU moves the flakes, no wake-ups):
      one cell per flake (two on a light bar, in the two blue-greys), 3–7 cells a second, about one
      flake per 45 px of width, as on Windows. Beside the Dock the snow falls from the Dock's
      height: the snow covers the Dock strip, its top edge where the flakes start.
    - Right-click menu: our own panel on the system backdrop (Liquid Glass `NSGlassEffectView` on
      macOS 26+, the menu material on 15; the list uses it too), text in the Windows colours,
      translucent hover. Sections: where Clawdy lives (offered places; one not available now
      says why, and can still be chosen: Clawdy goes there when it returns), the side (left/right or
      above/below the Dock; sides without room greyed), pet theme, language
      (Automatic / Українська / English), then start at login (`SMAppService`), Allow
      Accessibility… (while not granted), Quit. Changes apply at once and are saved.
    - Grouped like a macOS menu (the user asked for it short and tidy): three rows — where Clawdy
      lives, pet theme, language — each with its current value and a submenu opening at the side
      on hover (places with the side below a separator), then start at login, Accessibility
      (while needed) and Quit between thin separators. No "copy diagnostics" item:
      `--print-screen` gives the same report.
    - Rows are AppKit labels in the system menu font (`NSFont.menuFont`) and label colours,
      the check mark and chevron are SF Symbols, the width follows the longest row: the same
      look as the system's own menus.
    - Menu bar pet (both themes, the user's choice): the whole frame stays in the bar, nothing
      cut above the head (jump peaks, the pompom); it stands up to 3 pt below the icons' line
      to keep its size (M1: compact at 2 px, frame 2..30 pt of the 30 pt bar).
    - Status item: its button is 22 pt in a 30 pt bar and clips; the button layer no longer
      clips. With a status item a click-through panel from the screen centre to the item carries
      the snow along the bar.
    - Snow falls along the whole free space of the bar (panel) or the Dock's side, not only
      around the pet (the user asked; Windows keeps it in the pet's window), at the Windows
      density (one flake per 45 px). It is moved by the app every 60 ms like on Windows
      (`StepSnow`), not by a `CAEmitterLayer`: measured on macOS 27, an emitter in a
      click-through panel advances only where something nearby is redrawn (snow showed only
      around the walking pet), in a status item never, and outside its layer's bounds it draws
      nothing.
    - Bottom Dock: the pet is sized from the icons' line (unchanged, the user likes the size)
      but stands lower, its feet where the Dock's glass ends: 5.5 pt above the screen's bottom
      edge at every Dock size (measured: 11 px at scale 2 with tilesize 24, 40 and 64;
      `DOCK_FLOOR`).
    - Frame images are tagged sRGB (the atlas colours are sRGB, as on Windows), not device RGB.
      Note for measuring: reading a Display P3 screenshot with `colorAt` and converting to sRGB
      gives wrong values (a reference #D87850 panel reads #D6906B); compare against a reference.
    - Light or dark bar: on macOS 26+ the bar is see-through and takes its look from the
      wallpaper. A new status item button reports the light look for one run-loop turn, the
      bar's own 0.04 s later, so the top bar follows the button's look at every step (pet
      colours and snow, PROTOCOL §5.5). The panel keeps the look read through the item it
      starts from; a theme switch (`AppleInterfaceThemeChangedNotification`) or a new wallpaper
      (checked every 5 s) restarts the place. A zero-length status item as a probe is no good:
      it still takes 16 pt and shifts the icons. The Dock follows the system theme. Checked:
      dark theme + Big Sur (dark bar), dark + Silver (light bar), light + Silver, back.
    - Checked on the M1: the menu on Liquid Glass, the New Year pet in the menu bar.
    - Parity with Windows (2026-12-18, from a code audit of both apps):
      - a restart of the place (theme, wallpaper, side, Dock size, fallback) keeps the same
        pet (`core::anim::Player::moved`): it goes on with what it was doing, no new wake-up;
        a new wallpaper restarts only the top bar (the Dock does not depend on it);
      - side Dock: the pet faces the desktop (mirrored on a left Dock) and stands at the
        bottom of its zone, as on a vertical Windows taskbar; the second pet follows the zone;
      - snow: flakes stay put on the screen when the zone moves (no restart, no freeze while
        the Dock is magnified), move by one device pixel like Windows, a new pattern each time;
      - bubble: Windows colours (border `muted`), one outline around body and tail, no
        shadow, the tail 2 device pixels off the bar, redrawn on a light/dark switch, hidden
        while the list or the menu is open and back after, ends on time, a click opens the list;
      - list: the duration column as wide as its text (at most half the row); beside a side
        Dock it hangs above the pet like Windows;
      - the menu's theme and language lists in the Windows order, "Check for updates";
      - a locked screen pauses everything (`com.apple.screenIsLocked` / `…Unlocked`).
      - Kept on purpose: knocks also from longer app menus, new status items and the magnified
        Dock (the user asked for both sides); no Do Not Disturb check (no public API).
      - Done after the user's check (2026-12-18): clicks count on the pet's drawn pixels only
        (`PetLayer::drawn_at`); Esc closes the list and the menu (not on Windows): they are key
        panels that take the keyboard without activating Clawdy (`glass::KeyPanel`, as in
        Spotlight), so no permission is needed (a global key monitor needs the new "System &
        App Protection Override" grant on macOS 27); no hand cursor (the user does not want
        it); the second pet's
        frame images are cached; AppKit's running apps and the Dock's pid are read on the main
        thread (`menubar::refresh_apps`) and the readers use that copy.
12. ✅ Claude Desktop chats (§6, `desktop.rs`, PROTOCOL §6): with AX, the open chat's "Stop
    response" button = a reply in progress (pet types), its end = waiting like a console session
    (the user's rule); the title from "‹title›, rename session", in memory only. Checked live
    with the user (2026-12-18): typing during the reply, waiting after; no title in the log.
    Cost: the reader thread ≤ 0.05 s CPU a minute (the two toolbars are found once, then read
    alone). Every UI language Claude Desktop ships (its own translations, read from its bundle);
    found by bundle id. Limit: the open chat only (a reply in another chat shows nothing in the
    tree, the sidebar included: checked live).
13. Sign, notarize, DMG, README/site GIFs and screenshots for macOS (README.md and README.uk.md
    together; the site's macOS "coming soon" becomes a download).
    - Done (2026-12-18): self-update (PROTOCOL §7, `update.rs`, shared `core::release`; menu
      "Check for updates" like Windows; checked: GitHub check, download through curl, the
      in-place swap on a copy of the bundle, a broken zip changes nothing); `release.sh` makes
      `Clawdy-X.Y.Z-macOS.zip` and `Clawdy-X.Y.Z.dmg` (577 KB and 983 KB for 0.1.6), with
      Developer ID signing and notarization when `CLAWDY_SIGN_ID` / `CLAWDY_NOTARY_PROFILE` are
      set; `.github/workflows/macos.yml` (fmt, clippy, tests; on a tag the zip and the DMG go to
      the release; signing steps wait for the secrets listed in it).
    - Waiting for the user: an Apple Developer Program membership (Developer ID certificate and
      notarization; without it macOS asks before the first start and the Accessibility
      permission is lost on every update, because an ad-hoc signature changes with each build).
    - Not done yet: README/site for macOS (needs the first real release and its media).

## 11. Acceptance checklist
- [ ] Every Mac: 2 places, top bar by default.
- [ ] Notched Mac (M4) at every "Looks like" scaling: the top bar pet never under the camera.
- [ ] Top bar on an external display and on a Mac without a notch: the pet sits left of the status
      icons, walks in the free space, is knocked when app menus grow, falls back to a status item
      when there is no room; app menus under the panel stay clickable.
- [ ] Dock at the bottom, left and right; pet on both sides; Dock sizes small to large; new app
      icon knocks the pet; needs-permission scene over the Dock icons.
- [ ] Top bar: a new status icon knocks the pet; app menus growing knock it.
- [ ] Hiding (§1.1): fullscreen app → pet hidden in the top bar and Dock places and back with the
      bar; menu bar auto-hide and Dock auto-hide → pet shown only with its bar.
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
- [ ] Step 0 done: models, screens and every "Looks like" option recorded; step 0b rules written;
      `Placement` unit tests cover the table of known Macs.
- [ ] MacBook Air M1 13" and MacBook Air M4 15": 2 places, top bar by default.
