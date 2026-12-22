# Clawdy for macOS: build task

This file is everything needed to build the macOS app **on a Mac**. The Windows app is done
(v0.1.6 at the time), so `windows/` shows working code for every part: read it when a step here says
"as on Windows". Behaviour must match [PROTOCOL.md](PROTOCOL.md) exactly; this file covers only
what is specific to macOS.

## 0. Getting started on the Mac

```bash
git clone https://github.com/byun1u/clawdy      # or git pull in your clone
cd clawdy
claude      # then: "Read CLAUDE.md and docs/macos.md and start the macOS app, step 0"
```

Needed: the Xcode command line tools (`xcode-select --install`: the linker and the macOS SDK that
cargo uses; `bundle.sh` also calls `codesign` and `security`, which come with macOS) and Rust via
`rustup` (target `aarch64-apple-darwin`). Full Xcode works too (run `sudo xcodebuild -license accept`
once). Notarization, if there ever is a Developer ID (§8), also needs `xcrun notarytool` and `stapler`. The app is
Rust + `objc2`, not Swift (ANALYSIS §4.1), so no Xcode project is needed.

Build and run (bundle id `io.github.byun1u.clawdy`). Once per Mac, `macos/dev-cert.sh` creates a
self-signed "Clawdy Dev" code signing identity in the login keychain; `bundle.sh` signs with it,
so the designated requirement (bundle id + certificate) stays the same across rebuilds and the
Accessibility permission is kept (an ad-hoc signature changes with every build). Releases use
their own certificate, "Clawdy Release" (§8).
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
| MacBook Air M1, 13" | no | Dock (default), top bar; the oldest Apple silicon Mac. **First machine** |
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
(and "Show all resolutions"), because the pet must be checked at each of them. Add the
`Clawdy --print-screen` output for every option. If a model differs from the table above, fix this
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
4. **The notch is not a place** (§3). Its rect (rule 2) is read for each screen only to keep the
   top bar pet from under the camera. A screen without one (an external display, the lid closed)
   needs nothing special.
5. **Dock** without permission: its side and thickness from `frame` vs `visibleFrame`, plus
   `com.apple.dock` `orientation`, `tilesize`, `autohide`, `magnification`
   (`CFPreferencesCopyAppValue`). AX `AXList` frames only when `AXIsProcessTrusted()`.
   The Dock's layer-20 window is full-screen on macOS 27 (✓ 1440×900): its bounds say nothing
   about the icons; use it only for "shown or hidden" (`kCGWindowIsOnscreen`, alpha).
6. **Status items are a hint, not a must** ✓: from a terminal process `CGWindowListCopyWindowInfo`
   showed no layer-25 windows at all on macOS 27.3 (7 on-screen windows in total). Menu bar
   managers (Ice, Bartender) and "Allow in the Menu Bar" hide items too. As built (step 4): the
   status items' edge comes from Accessibility (`AXExtrasMenuBar` of every app, `ax.rs`); without
   it the pet is a status item of its own, which macOS places (§2).
7. **Fullscreen and hidden bars**: no public notice comes early enough, so the app listens and
   polls (§1.1, §4). Notices: `NSWorkspace.activeSpaceDidChangeNotification` and app activations.
   Polls: the window list for a window as big as the display (`screens::full_screen_app`, every
   2 s, more often for 2 s after a click or an app switch) and, only while an app's full-screen
   Space is shown, the mouse and the Spaces list (`app.rs` `follow_bar` and `tick`; how often is
   in §1.1). The Spaces list
   is a private call (`CGSMainConnectionID` + `CGSCopyManagedDisplaySpaces`, `screens::spaces`),
   looked up at run time with `dlsym`: it can break in any release (Ice uses `CGSSpaceGetType`
   the same way). Without it full screen is seen by the window's size only, the pet's windows
   always follow one Space (`screens::FOLLOW`) and no copy of the pet shows in a full-screen
   app's menu bar.
8. **Multiple displays**: read each screen on its own (Ice#114 used one display's height for all);
   AX menu bar readings belong to the active screen only.
9. **Safe defaults** (`placement.rs`): a missing or odd top bar reading (a display with zero size
   or scale, a menu bar thicker than 60 pt (`MAX_BAR`) or hidden, no status items' edge) ⇒ the
   top bar status item; an odd Dock reading (no thickness, a strip thicker than a third of the
   display, size unknown) ⇒ the top bar. The reason (`placement::Why`) is logged with
   `CLAWDY_LOG=1`.
10. **One pure layout function** (`Placement`): plain values in (frame, visibleFrame, safe top,
    auxiliary areas, scale, Dock prefs, status item and menu rects), frames out; unit-tested with
    values from the tables below (step 3 in §10 lists the cases).
11. **Diagnostics**: `--print-screen`, `--debug-layout` overlay (no menu item: the user wants the menu short)
    (every screen's frame, visibleFrame, safe insets, auxiliary areas, scale; no personal data);
    a pre-release before each release. The bug template (`.github/ISSUE_TEMPLATE/bug_report.yml`)
    has only Windows fields so far and none for this report: ask for the `--print-screen` output
    in the issue.
12. **VMs** (`tart set --display 1512x982pt`, UTM) for odd sizes and scales and for macOS 15;
    they never have a notch.

Known values (for the test table; measure the rest with `--print-screen`):

| Model, "Looks like" | Values (pt) | Source |
|---|---|---|
| MacBook Air M1 13", 1440×900, macOS 27.3 | no notch; menu bar strip 30 (`thickness` 22); Dock strip 60 (bottom, tilesize 40) | ✓ our M1 |
| MacBook Air M5 13.6", 1470×956, macOS 27.2 | safe top 32; each auxiliary area 645.5 wide ⇒ notch ≈ 179 | boring.notch#1760 |
| MacBook Pro 14" M2 Pro | safe top 34, `thickness` 24 (scaling not stated) | Apple forum 779268 |
| MacBook Air M4 15", 1710×1107, macOS 27.0.1 | safe top 33.5; notch 185 wide; menu bar strip 34 (`thickness` 22); every other mode in the table below | ✓ our M4 |
| MacBook Pro 16" | not found yet | |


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

Modes were read with `CGDisplayCopyAllDisplayModes` (usable for desktop GUI). One reading differs
from what was assumed at first: the status bar thickness API says 22 pt on both Macs while the
menu bar strip is 30 pt (M1) and 34 pt (M4) on macOS 27, so the pet size must come from the
measured strip, not from a constant (§2 "Size"). Measured so far: the M1 at 1440×900 only (menu
bar 30 pt, Dock strip 60 pt, top bar pet compact at 2 px per cell); the M4 at every mode that has
the notch strip (the Notch row above). The M1's other "Looks like" options are still to measure.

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
Windows app (PROTOCOL §4–7). The pet can live in **two places**, picked in the right-click menu →
"Position" (the Windows menu's name; the owner, 2026-12-22):

| Place | Offered on | Default | Section |
|---|---|---|---|
| **Top bar**: in the menu bar's free space, left of the status icons (Wi-Fi, battery, clock) | every Mac | no | §2 |
| **Next to the Dock**: beside the Dock's icons, **left or right** of them (above or below on a side Dock), like the free area of the Windows taskbar | every Mac | **yes, right** | §4 |

Every Mac offers 2 places (default: next to the Dock, right of its icons, the owner 2026-12-22, before it the top bar; a place beside the notch was tried and dropped,
§3). After the first run the user's choice is kept. The Dock has a **Side** setting (left or right
of the icons; on a side Dock, above or below them). The top bar has no side: the pet is always
next to the status icons, and on a notched Mac never under the camera.

When the chosen place is not available right now (no room beside the Dock),
the pet uses the top bar and goes back when the chosen place returns.
The menu's item says why ("not available now", "no room for every animation"); it can still be
chosen. A Dock side without room is greyed out. Checked again (`app.rs`) on
`NSApplicationDidChangeScreenParametersNotification`, when an app launches or quits, when the
settings change and every 30 s (`CHECK_MS`).

### 1.1 The pet hides with its bar

The pet lives on its bar, so when the bar is hidden the pet is hidden too, and it comes back with
the bar (fade or slide with it, ≤ 0.2 s; the sessions are still followed while hidden; what
happens to reminders and bubbles is at the end of this section):

| Bar hidden because | Top bar place | Dock place |
|---|---|---|
| A fullscreen app on the pet's display | in the menu bar while it is slid down (mouse at the top), as built below | hidden (§4) |
| "Automatically hide and show the menu bar" | shown only while the menu bar is shown (a status item, §2) | not affected |
| Dock "Automatically hide and show the Dock" | not affected | shown only while the Dock is shown (needs Accessibility; without it the pet stays, §10 step 5) |

Detecting it, as built: a full-screen app and the menu bar over it are described right below
(`screens.rs`, `app.rs`); every place and the Space rules are in §4 ("Full-screen apps"); the
auto-hidden Dock is read with Accessibility (§10 step 5, `dock.rs`); a menu bar that hides itself
has no strip (`menu_bar_h` 0), so the pet is a status item, which macOS hides with the bar (§2).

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
  knocked the pet within a read, and it came back when the app quit. The reader thread wakes the
  main thread when a reading changed, so the pet reacts at once also when it sleeps (its own
  ticks are up to a second apart then).
  An app that does not answer a read within 50 ms (`ax::Silent`) keeps the icons it had and is
  asked again at the next five reads. Read as "no icons", it was off the list until the next
  full scan, and the pet stood on its icons: seen on the M1 with the system's menu bar agent
  (`MenuBarAgent`, which owns the clock, Control Centre and the screen-recording capsule), slow
  exactly while our own status item comes and goes at the start.
  Note: the app opened from Finder/`open` has Accessibility only if Clawdy itself was granted it;
  started from Terminal it inherits Terminal's, so tests from Terminal run the panel place.
- Panel (with AX): the pet stays on its own desktop (it slides away and back with the desktop, no
  blink), and a copy of it in a second panel (`TopBar::mirror`, full-screen auxiliary, on the
  app's own Space so it slides away and back with that Space and its bar) shows only while the
  bar is slid down. New Year: the copy shows the desktop snow's own flakes (white: that bar is
  black), not a snow of its own, so going between them shows one snow going on (two snows, the
  user saw "a mass replaced by another"; checked: the same 52 flake pixels in both windows).
  The bar gives no signal (AX says y 0 and the window list says on screen whether it is shown
  or not, measured), so the mouse is followed while a full-screen Space is shown: by its move
  events (`App::watch_mouse`: a global monitor, no permission needed, installed only then), not
  by a timer. First built with a look every 25 ms: 40 wake-ups a second for as long as a film
  ran. A tick is due only for what brings no event: the two delays below, a menu of the bar
  that keeps it (looked at every 25 ms while it is open and the mouse is below the bar), and a
  look every 500 ms in case the mouse was put somewhere with no event.
  - the bar slides down 0.2 s after the mouse reaches the top edge: the copy shows 212 ms after
    (`REVEAL_MS`; 195 ms when the mouse was read every 25 ms, which made 200–225 ms);
  - it stays while the mouse is over the bar **or over the app's title bar and toolbar, which
    slide down with it, and about a bar's height below them** (TextEdit on the M4: down to
    136–144 pt, not 34). That title bar is a window of the app's own at the bar's bottom, the
    display's width; its bottom is read once each time the bar slides down
    (`screens::full_screen_keep`, + bar height + 8 pt; no such window: 4 bar heights);
  - out of that zone the bar goes about 0.13–0.18 s later: the copy goes 137 ms after the mouse
    left (`HIDE_MS`; 125 ms with the 25 ms reads, which made 125–150 ms); an open menu of the
    bar keeps it: a window at the pop-up menu level (101) whose top is at the bar's bottom, on
    the display with the menu bar (`screens::menu_open`; our own bubble and list, and other
    apps' floating windows elsewhere, do not count);
  - "Show menu bar in full screen" (`AppleMenuBarVisibleInFullscreen`) keeps it shown;
  - only the mouse on the display with the menu bar counts (`screens::bar_zone`): a display
    beside it may reach as high, one above it is higher.
- Two displays with "Displays have separate Spaces": only the Spaces of the display with the
  menu bar count (`screens::spaces` picks its entry by the display's UUID). First built over
  all displays: a film in full screen on the other display hid or froze the pet. Not tried on
  two displays yet (both development Macs were used with their built-in display only).
- In the slid-down bar the copy behaves as the pet: its bubble shows there (never while the bar is
  up), and the click target follows it (every Space + full-screen auxiliary while it is shown), so
  a click opens the list. The list and the menu close when the app goes full screen.
- Leaving full screen by the keyboard brings no Space notice and the Spaces list says "full
  screen" ~0.7 s longer: while a full-screen Space is shown it is read every 100 ms for 2 s
  after any key or mouse input (every 250 ms otherwise: a film), then looks are fast for a
  moment; the pet and its click target are back ~0.8 s after the keystroke.
- A tick that is due only for the bar or the Spaces and finds nothing new stops there
  (`tick`, `rest_at`): the pet's frame, the settings and the bubble have their own times.
- What runs whether the pet is seen or not (`App::upkeep`): the settings read, the hooks
  every 10 min, the update check. The place is not started again over a full-screen app for
  a wallpaper read there.
- When the place changes (the menu, a restart) all of this starts over (`App::check`): what
  was known of the bar went with the old place and its copy.
- Checked on the M4 (macOS 27.0.1) by driven tests recorded at 30 fps and read frame by frame:
  entering and leaving full screen, Ctrl+←/→ between it and the desktop (the pet slides with the
  desktop), the bar revealed and left quickly, slowly (2 pt steps down to 200 pt) and from the
  title bar, the File menu open, a click on the copy, states idle / working / waiting /
  needs-permission (bubble), status item mode (`CLAWDY_NO_AX=1`). The copy shows and goes within
  one frame of the bar's own icons; no pet and no bubble while the bar is up.
- Checked on the M1 (macOS 27.3, no notch, 2026-12-19), the mouse put at the top edge and
  below the zone by a script, eight times, recorded at 60 fps and read by a script frame by
  frame, with the app's log beside it:
  - the app sees the mouse at the top edge 5.1–7.4 ms after it was put there and asks for the
    copy 209.7–218.1 ms later (`REVEAL_MS` 212); the bar starts to slide about 60 ms after the
    mouse arrived and takes 133–150 ms (8–9 frames); the copy shows in the frame the bar is
    down, or one frame later;
  - the mouse's leaving came as an event 6–66 ms late, and the copy stayed up to four frames
    after the bar: so while the bar is down the mouse is also looked at every 25 ms
    (`BAR_MS`). With that the app sees it 9.8–35.3 ms after, takes the copy away
    128.8–143.0 ms later (`HIDE_MS` 137), and the copy is gone 2 ms before the bar on average
    (from three frames before to three after; the bar takes 133 ms to leave);
  - a status item (`CLAWDY_NO_AX=1`) in that bar goes on with its animation: 38 frame changes
    in 2.9 s while typing, 83.3 ms apart (the typing frame);
  - a list of 25 waiting chats, taller than the display, opens with its top under the bar (it
    made the app quit before: `screens::keep_in`); a click beside its rows leaves it open.
- The system's "stop recording" capsule (shown while the screen is recorded) is a status item
  of `MenuBarAgent` on macOS 27.3 (seen in its `AXExtrasMenuBar` on the M1). On the M4 the pet
  stood over it: most likely the unanswered read described above, to check there.

Bubbles and reminders while the pet is hidden (`app.rs`: `say`, `show_bubble`, `tick`):
- A bubble lasts 8 s from the moment it is due (`BUBBLE_MS`). It is not kept for later: while the
  pet is hidden it is not drawn, and it shows for what is left of its 8 s only if the pet (over
  a full-screen app: the slid-down menu bar) comes back in that time.
- Whenever the pet is not seen, a reminder that is due waits, and the newest one due plays once
  when the pet is seen again (PROTOCOL §5.3 "not seen", `App::unseen`, `core::behavior`): a
  full-screen app over its bar, on the pet's own desktop or in a Space of its own (until that
  app's menu bar is slid down, where the copy is), and a Dock that hides itself while it is
  hidden. The base state follows the sessions meanwhile. Before 2026-12-21 a pet left on its
  desktop, and one beside a hidden Dock, played its reminders on time with nobody to see them.
- No "Error" bubble while the user is away (no input for 5 min), as no other bubble then.
- The list and the menu open only from the pet (a click, a right click), so not while it is
  hidden. The menu has no item for the list.

### 1.2 Accessibility permission

**macOS 27.3 and newer** (`ax::by_hand`: the system has `kAXTrustedCheckTargetAllApplications`, looked
up at run time): an app that asks gets no window and is not in the list, only under "Recently
Requested" in the menu of the list's "+" (seen 2026-12-22), and Apple names no way around it for a new
app (§10.3). Then "Override System Protections", OK on every warning, "Allow System & App Protection
Override" and the password; "Choose Apps" gives access to single apps and, left empty, adds nothing. Access to a
few chosen apps only does not count (`ax::trusted`). Before 27.3 asking puts the app into the
Accessibility list with a switch.

**Our own window** (`guide.rs`) says what the permission is for, gives the steps of the system it runs on
and has a button to the settings page and the app's icon to drag there. It opens at every start until
the permission is there (the owner, 2026-12-22), in either place, and from the menu's "Allow
Accessibility…"; "Not now" closes it until the next start, and it closes by itself once the permission
is there. Not from a download or the disk image (`hooks::not_installed`). To look at both on one Mac:
`CLAWDY_NO_AX=1`, and `CLAWDY_OLD_AX=1` for the older steps.

Features that use it: the free space in the top bar (§2); exact Dock
icons, knocks by magnified icons and the auto-hidden Dock (§4); Claude Desktop chats (§6); raising
an editor's or terminal's window by its title (§7). Without the permission the top bar pet is a
status item, the Dock's icons are estimated and the rest of these is off.

Shared by all places:

| | macOS |
|---|---|
| Click | Panel with the waiting list, opened away from the bar (below the top bar, above the Dock) in the system light/dark theme |
| Monitor | The main display (`NSScreen.main`, follow changes) |
| Themes | Default, New Year, Automatic (PROTOCOL §5.5): New Year atlases, `hat_fall`, snow. Colours for a light bar (PROTOCOL §5.5) wherever the bar under the pet is light: the top bar follows the menu bar's own look (on macOS 26+ the wallpaper under the see-through bar decides it), the Dock the system appearance |
| Away / locked / Do Not Disturb | Idle time from `CGEventSource.secondsSinceLastEventType`, lock from the `com.apple.screenIsLocked` / `screenIsUnlocked` distributed notifications; Do Not Disturb (a Focus): no bubbles while the menu bar shows the Focus item, read with Accessibility (below) |
| Menu (right-click) | Our own panel like on Windows, not `NSMenu` (`app.rs` `menu_items`, in this order): Position (the places and, when the Dock is chosen, its side), Pet theme, Language, each with a submenu; a separator; Start with the system; "Move Clawdy to Applications to watch Claude…" (only when the app runs straight from a download); "Allow Accessibility…" (while not granted); Check for updates / Checking for updates… / Update to X.Y.Z; a separator; Quit |
| Fullscreen apps, hidden bars | §1.1 |
| Size rule | As PROTOCOL §5.4, counted in **pixels**: the biggest pet (full 52×38, compact 39×28) at the largest integer scale that fits the bar's thickness × `backingScaleFactor`, at most the display's scale in pixels per cell. In the menu bar nothing is cut: the whole frame stays in the bar (`Pet::menu_bar`, §2). Beside a bottom Dock the pet is sized from the icons' line, with up to 3 empty rows above the head allowed past the strip's top (`Pet::on_ground`, `CUT_ROWS`). On a side Dock the whole frame fits across the strip (`Pet::fit`). A new, smaller atlas would need GIF approval first |

Nothing slow on the main thread (the Windows app froze the taskbar when it did that). The rule as
built:
- Accessibility reads of other apps run on background threads (the bar reader in `menubar.rs`,
  the Dock reader in `dock.rs`, `desktop.rs`, the focus thread in `focus.rs`). One exception:
  the Dock place reads the Dock's list once on the main thread when it starts (`dock::start`,
  "under 1 ms" in the code), because the first layout needs it.
- Network work (`update.rs`), the hooks file (`hooks::ensure`) and the process list (`procs.rs`)
  run on their own threads.
- The short system reads stay on the main thread: the window list (`screens::full_screen_app`,
  "about 0.2 ms on the M1" in the code; `menu_open`; `full_screen_keep`, once each time a
  full-screen app's menu bar slides down), the Spaces list (`screens::spaces`, "about 0.05 ms
  on the M1" in the code), AppKit's list
  of running apps (`menubar::refresh_apps`), the settings and the Dock preferences
  (`NSUserDefaults`), and the end of a working session's transcript (the last 16 KB, only when
  the file changed, every 2 s; `core::sessions::InterruptWatch`).

**Do Not Disturb** (2026-12-21, PROTOCOL §5.3; `ax::shows_focus`, `App::say`). macOS does not tell
an app that a Focus is on unless the app has a permission for it. Looked at on the M1 (macOS
27.3), each from an app without Full Disk Access and without Accessibility:
- the files in `~/Library/DoNotDisturb/DB` (`Assertions.json` has the answer): not readable
  without Full Disk Access;
- preferences (`com.apple.controlcenter`, `com.apple.ncprefs`, the old `doNotDisturb`): nothing
  changes with a Focus on macOS 27;
- distributed and Darwin notifications (307 names tried, the old `_NSDoNotDisturb…` among
  them): none is sent;
- `INFocusStatusCenter`: answers "not focused" whatever the state without the Communication
  Notifications entitlement, which needs a provisioning profile and its own prompt;
- the system's own service (`DNDStateService`): refuses apps Apple did not sign for it.

What works is the menu bar's Focus item (`AXIdentifier` `com.apple.menuextra.focusmode`, one
level under the status items of `MenuBarAgent`; Control Centre before macOS 27, not checked
there): with the system's default, "show when active", it is there only while a Focus is on. So,
with Accessibility, each bubble first asks for it (4–7 ms, off the main thread: the bubble comes
that much after the clip) and is not shown when it is there. The item comes 0.3–0.4 s after a
Focus is switched on and stays about 6 s after it is switched off: a bubble in those 6 s is not
shown either. When the app cannot tell, the bubble shows: no Accessibility, no answer, or the item
set to show always (then it says nothing; read from Control Centre's per-host `FocusModes`, bit
16, as its other items have it on the M1: to check on a Mac set so). Checked on the M1 by
switching Do Not Disturb on: no bubble; off again: the bubble.

## 2. Top bar (menu bar)

**As built (step 4, 2026-12-17), two modes** (`macos/clawdy/src/topbar.rs`):
- **With Accessibility** (§1.2): a click-through panel over the whole free space,
  from the frontmost app's menus to the status items. Both edges come from AX (`ax.rs`,
  `menubar.rs`): `AXMenuBar` of the frontmost app, `AXExtrasMenuBar` of every app (on macOS 27
  other apps' status items are not in the window list, step 0b rule 6). The pet walks the whole
  space; a new status icon knocks it to the left, longer app menus to the right (`knock_dir`,
  checked on the M1 with a test item). Reading is event-driven on a background thread
  (`menubar.rs`): app launched, quit or activated → read after 250 ms (a launched app again
  at 1, 2, 3 and 5 s); apps with status items every 2 s; the frontmost app's menus every 30 s
  (an app coming forward reads them at once); a full scan of every app (~3 s, mostly
  waiting) every 5 min. Each place reads only what it uses (`menubar::Reads`): the Dock place
  reads the Dock's tiles every 30 s and no menu bar at all, the top bar reads no Dock. Nothing
  is read while the screen is locked. The panel
  itself is not over full-screen apps (no `.fullScreenAuxiliary`); over an app's full-screen
  Space a copy of the pet in a second panel (`TopBar::mirror`, which has `.fullScreenAuxiliary`)
  shows in the slid-down menu bar (§1.1).
- **Without Accessibility, or a menu bar that hides itself**: the pet inside our own
  `NSStatusItem` button: macOS keeps its room next to the icons and hides it with the bar;
  walking widens the item to the left; no knocks (nothing can cover it). The app starts this
  way and moves into the panel once AX gives both edges (then reads again: our item's removal
  moves the other items).
- **Height and size**: the feet stand on the icons' line, `menu_ground` = bar/2 − 9 pt (M1,
  30 pt bar: icons and clock end 6 pt above the bar's bottom, measured on screenshots), not on
  the bar's edge. The pet is the biggest whose whole frame fits from there to the bar's top;
  nothing is cut above the head, and to keep a size it may stand up to 3 pt below that line
  (`Pet::menu_bar`: cut 0, slack 3 pt; the user's choice, §10 step 11). 30 pt bar → compact at
  2 px (1 pt) per cell, 3 pt below the icons' line: the frame takes 2..30 pt of the bar, so the
  peaks of jumps and, New Year, the pompom's top row stay inside it.
  Lying down (sleep) is one art row lower than standing, as drawn in the atlas.
- **Colours** follow the bar's own appearance (the see-through bar follows the wallpaper).
- **Measured** on the M1 (macOS 27.3, release build, 2026-12-19): CPU time and wake-ups from
  `proc_pid_rusage` over 40 s, 20 s after the start, 89 apps running, Claude Desktop open on its
  Code tab, the default theme unless said. Three builds: before the full-screen work
  (`1f433fb`), that work as first built (`d20ad21`), and now. CPU is % of one core; the M1 runs
  such ticks on an efficiency core at its lowest speed, so the wake-ups say more.

  | State | before: CPU, wake-ups/s | first built | now |
  |---|---|---|---|
  | panel, asleep | 0.81 %, 2.6 | 1.53 %, 3.1 | 0.39 %, 3.0 |
  | panel, typing | 1.22 %, 13.6 | 2.14 %, 14.0 | 0.85 %, 14.0 |
  | panel, asleep, New Year snow | 1.44 %, 18.6 | 2.39 %, 18.6 | 1.09 %, 19.1 |
  | status item (no Accessibility), asleep | 0.44 %, 2.4 | 1.42 %, 7.8 | 0.41 %, 2.1 |
  | Dock, asleep | 0.81 %, 2.6 | 0.90 %, 3.1 | 0.40 %, 2.7 |
  | panel, an app's full-screen Space, mouse still | 0.51 %, 2.9 | 7.89 %, 42.7 | 0.59 %, 6.9 |
  | status item, the same | 0.53 %, 2.2 | 1.35 %, 37.6 | 0.43 %, 4.8 |

  What the differences were: the mouse read every 25 ms in a full-screen Space (now its move
  events); the list of running apps asked for every second (each app's pid is a round trip to
  Launch Services, 7 ms a second on the main thread; now the list is observed); the status
  item's button displayed on every frame (now only while a full-screen Space exists); the
  frontmost app's menus and the whole Dock read every 2 s (now every 30 s, and only by the place
  that uses them); and, older than that work, a Claude Desktop window without a chat walked
  whole every 2 s (now when the keyboard focus moved, or every 10 s).
  Memory (footprint): 16 MB without Accessibility; with it about 70 MB a minute after the start
  (the first scan of every app), 18–36 MB later. App 1 MB.
  One run of the snow state out of three took 1.65 % and 127 MB instead: not found why (the
  walk of Claude Desktop's window after its keyboard focus moved is the likely cause, this
  session's long page being in it); to look at when it shows again.
  Measured again by thread on 2026-12-21 (§10.1 C): the thread that looks for Claude Desktop
  was most of the load at rest and is not any more (the panel asleep: 0.23 %).
- **Frame times** (the same day, `CLAWDY_FRAMES=1`: each frame shown is logged with its time and
  compared with the atlas): typing, 459 frames: shown longer than the atlas says by +0.003 ms
  on average, median +0.20 ms, 95 % within 1.6 ms, the worst two −16.5 and +19.6 ms; three
  sessions typing (53 ms frames), 530 frames: +0.001 ms on average, 95 % within 1.7 ms; asleep
  +0.44 ms, walking +0.10 ms on average. A frame that is late does not move the ones after it:
  the player counts from the clock, not from the tick.
- **To measure again** (on the M4, after a change): `tools/mac/measure.sh <label> <Clawdy.app>`
  prints the table's states for one build (it needs a quiet Mac and the bundle, not the bare
  binary: only the bundle reads the user's theme); `tools/mac/bar_test.sh <Clawdy.app>` is the
  recorded test of the copy against a full-screen app's menu bar (§1.1; `frames.py` reads the
  recording, written for a display without a notch); `CLAWDY_FRAMES=1 Clawdy … 2> log`, then
  `tools/mac/frame_times.py log shared/sprites/clawdy-compact.json` compares the frames shown
  with the atlas. `move.swift`, `click.swift` and `item.swift` put the mouse somewhere, click,
  and show a status item of a given width (another app's icon).


Works like the Windows horizontal taskbar (PROTOCOL §5.4), with the menu bar as the bar:

```
 Apple  App  File  Edit  View  Window  Help       [ free space ......🐾 ]  ⏺ ᯤ 🔋 12:00
 |------ app menus (frontmost app) ------|        |----- pet's zone -----|  status items
```

How the parts work now (`topbar.rs`, `menubar.rs`, `ax.rs`, `app.rs`):
- **Zone**: the free space between the right end of the frontmost app's menus and the leftmost
  status item, 4 pt (`GAP`) off each, and on a notched Mac never left of the camera housing's
  right edge. Home is at the right end of the zone, next to the status items.
- **Window** (panel mode): a borderless, transparent `NSPanel`, `.nonactivatingPanel`, level 25
  (`PANEL_LEVEL`, the status items' level), over the **whole** free space, not only the pet.
  It ignores every mouse event (`ignoresMouseEvents` true), so the app menus under it still
  work. Its Spaces behaviour is `screens::FOLLOW` (`[.moveToActiveSpace, .ignoresCycle]`) or
  `screens::EVERY` (`[.canJoinAllSpaces, .stationary, .ignoresCycle]`), switched by `app.rs`
  (§4 "Full-screen apps").
- **Clicks** (panel mode): a second transparent panel (`hit` in `app.rs`, level 26,
  `ignoresMouseEvents` false) is kept over the pet's frame, as wide as the pet and as high as the
  bar. A local event monitor reads its clicks; only the pet's drawn pixels count
  (`PetLayer::drawn_at`). In status item mode the item's own button takes the clicks, anywhere
  on it.
- **Status items' left edge**: from Accessibility, the `AXExtrasMenuBar` items of every app
  (`ax::status_items`), read on the background thread of `menubar.rs` (the cadence is in "As
  built" above). The window list is not used for it: on macOS 27 it shows no status item windows
  of other apps (step 0b rule 6). `--print-screen` still prints how many layer-25 windows it sees.
  Menu bar managers (Bartender, Ice) move items, and the next read follows them.
- **App menus' right edge**: the frontmost app's `AXMenuBar` children (`ax::menus_right`). Until
  it is read the panel's zone is three pet lengths wide (`WALK_PETS`), left of the status items.
- **Walking** (waiting after the first reminder): along the whole zone in panel mode. A status
  item widens to the left instead, to at most three pet lengths (`WALK_PETS`), never past the
  screen's centre or the camera, and narrows again when the pet is back home.
- **Knocked away** (panel mode), as on Windows (`knocked` clip, PROTOCOL §5.4 rules: the zone
  shrinks from one side only, by at most four frame lengths, past a quarter of the frame;
  `core::fit::knock_dir`):
  - a **new status icon** appears (an app adds one, a hidden one is shown) and the status items
    grow to the left into the pet's place: the icon knocks the pet away to the left;
  - another app comes to the front and its **menus grow** into the pet's place: knocked to the right.
  Moving to another display, a scaling change or the bar coming back from hiding restarts the
  place and never knocks.
- **Status item mode** (no Accessibility, no reading yet, or a menu bar that hides itself): our
  own `NSStatusItem`; the pet is a `CALayer` in the button's layer (not `button.image`), and the
  button's layer does not clip. The app always starts this way and moves into the panel once
  the free space is read and is at least one pet wide (`TopBar::move_to_panel`).
- **No room**: when the free space gets shorter than the pet by more than the gap (`GAP`, 4 pt:
  a clock one digit wider must not send the pet back and forth), the pet moves from the panel
  back into a status item (`TopBar::move_to_item`), whose room macOS keeps. It moves into the
  panel again when the room returns. Before this the panel stayed where it was, the pet over
  other apps' icons, taking their clicks. Checked on the M1 with a 415 pt test item: the pet
  became a status item within a read and went back into the panel when the item was gone.
  When the bar has no room for one more item either, macOS hides the newest items behind its
  `«` mark, the pet's among them: the pet is then not seen until there is room (open question
  for the user: use the Dock place meanwhile).
- **Needs permission scene**: the drawn wide clip (112 cells, 84 for the compact pet), as on the
  Windows horizontal taskbar. It opens to the left, towards the app menus; a status item widens
  to the clip's width while it plays (made again first, `TopBar::go_leftmost`, so it grows into
  the free space). There is no second pet hopping over the status icons.
- **Size**: read the menu bar's height at run time, never assume it. On the M1 with macOS 27,
  `NSStatusBar.system.thickness` = 22 pt but the strip above `visibleFrame` = 30 pt (step 0
  results). Size and height: see "As built" above (feet on the icons' line). On a non-Retina
  external display with a 24 px bar the pet is compact at 1 px per cell (the `placement.rs`
  test); check it with the user on a real one.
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

- **Dock position** (`com.apple.dock` `orientation`: bottom / left / right) and size
  (`tilesize`, `autohide`, `magnification`, `largesize`): `screens::dock_prefs` reads them with
  every layout. No change notification is used: `dock.rs` lays out again every 30 s
  (`RELAYOUT_MS`), every 0.5 s for 6 s after an app launches or quits (`BUSY_MS`), and at once
  when the Dock's strip changes (the visible frame, looked at on every tick, at least once a
  second).
- **Bar thickness**: the Dock's strip = the difference between `NSScreen.frame` and
  `visibleFrame` on the Dock's edge. Windows never enter this strip, so the pet standing in it
  covers nothing, like the free area of the Windows taskbar.
- **Dock icons**: with Accessibility permission, the frame of the Dock process's `AXList` at
  rest and one tile's size (`ax::dock_rest`). Without the permission the Dock's extent is
  `placement::dock_length` from counts (`screens::dock_tiles`: kept apps, running apps that are
  not kept, recent apps when shown, folders and files, the Trash, and the separators), centred
  on the display. On the M1 the estimate matched AX exactly (24 tiles, 1 separator, 1032 pt).
- **Zone**: the strip beside the Dock on the chosen side, from the Dock's end to the screen edge.
  Home is at the zone's far end, the screen's edge, as on Windows (next to the tray, or at the
  taskbar's left end); mirrored left of the icons, as in the Windows left zone (the user chose
  this 2026-12-18: the same facing as Windows, the wide scene opening towards the icons).
- **Bottom Dock**: the pet is sized from the icons' line (`dock_ground`) and stands where the
  Dock's glass ends, 5.5 pt above the screen's bottom edge (`DOCK_FLOOR`, §10 step 11). It walks
  along the zone, as on the Windows horizontal taskbar.
- **Side Dock** (left or right): Side = above or below the icons; the pet hops up and down the zone
  instead of walking, as on the Windows vertical taskbar (PROTOCOL §5.4).
- **Knocked away**: a new Dock icon (an app that is not kept in the Dock starts) widens the Dock
  into the pet's place → the `knocked` clip, same rules as PROTOCOL §5.4. Magnified icons that
  reach the pet knock it too (the user asked for it). The mouse counts as over the Dock up to the
  magnified icons' top (strip + `largesize` − `tilesize` + 8 pt): the mouse on a magnified icon's
  top keeps the Dock magnified (M1: the Trash's top 76 pt up in a 60 pt strip).
- **Needs permission scene**, as on Windows (PROTOCOL §5.4): beside a bottom Dock the drawn wide
  clip, opening towards the icons; on a side Dock the second pet comes out of the Dock icons
  nearest to the pet and hops over them onto its head, in a panel of its own (`GuestLayer`).
- **Window**: a borderless transparent `NSPanel` over the whole zone at level 21 (`LEVEL` in
  `dock.rs`: just above the Dock's own 20, below the menu bar). Spaces behaviour:
  `screens::FOLLOW` (`[.moveToActiveSpace, .ignoresCycle]`) or `screens::EVERY`
  (`[.canJoinAllSpaces, .stationary, .ignoresCycle]`), switched by `app.rs` ("Full-screen apps"
  below). The panel ignores every mouse event; the pet's clicks go to the `hit` panel of
  `app.rs` (§2 "Clicks").
- **Size**: the Dock is usually much thicker than the top bar (`tilesize` 16–128 pt, default about
  48 pt + padding), so the pet can be bigger here: the §1 size rule. As on Windows (PROTOCOL
  §5.4) at most the display's scale in pixels per cell, the full pet first at each scale: on
  a Retina display with tilesize 40 the full pet at 2 px (52×38 pt), not the compact one blown
  up to 3 px (the user asked for the best-looking art; changed 2026-12-18).
  The contact shadow under the second pet's feet (side Dock scenes) is drawn like on Windows
  (`core::anim::contact_shadow`, shared).
- **Light/dark**: the Dock follows the system appearance; use the light-bar colours in light mode.
- **Dock hides automatically, or a fullscreen app**: the pet is shown only while the Dock is shown
  (§1.1); while shown it stands beside the Dock as usual. Full-screen apps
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
  run time; without it always `FOLLOW`). The pet's own windows never go into an app's
  full-screen Space. The one thing shown there is the top bar's copy of the pet in the slid-down
  menu bar, with the click target over it (`TopBar::mirror`, §1.1). Leaving
  a desktop next to a full-screen Space the pet slides out with it and shows on the next one
  when the switch ends. A full-screen window on the
  pet's desktop (`screens::full_screen_app`: a layer-0 window of another app as big as the main
  display, or the Spaces list saying that an app's full-screen Space is shown; "about 0.2 ms
  on the M1" in the code, no permission; looked for every frame for 0.5 s and every 100 ms for
  2 s after a click or an app switch, else every 2 s) turns the pet invisible at once; once the
  app is in its own full-screen Space the pet is visible again on its desktop and slides back
  in with it; still on the desktop a second later (a call, a game) it is ordered out and fades
  back in (0.25 s) when the mode ends. No bubble, list or menu meanwhile (but from the top
  bar's copy in a slid-down menu bar, §1.1). Checked frame by frame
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
                      (anim, scenes, behavior, sessions, fit, hooks_install, i18n, procs,
                      release; Win32 calls stay in windows/)
macos/                Cargo workspace
├─ clawdy/            the app (objc2), depends on ../core
├─ clawdy-hook/       hook helper (std, serde_json, libc, ../core; Unix socket)
├─ bundle.sh          cargo build --release → build/Clawdy.app (Info.plist, both binaries), codesign
└─ release.sh         bundle.sh, then the zip and the DMG of §8
```

```
Clawdy.app
├─ Contents/Info.plist             LSUIElement = YES: no Dock icon
├─ Contents/MacOS/Clawdy           main app
├─ Contents/MacOS/clawdy-hook      hook helper
└─ Contents/Resources/             empty
```

Nothing else is copied into the bundle: the sprite atlases and the strings are compiled into the
binaries (`include_str!` of `shared/sprites/*.json` in `core/src/anim.rs` and of
`shared/i18n/*.json` in `core/src/i18n.rs`).

`core/` changes must keep the Windows app building: check it from the Mac with
`cargo check --target x86_64-pc-windows-msvc --all-targets` in `windows/` and run its tests on
Windows (CI).

The app's modules (`macos/clawdy/src/`):

| Module | Responsibility |
|---|---|
| `main` | Command line: the app, `--test-window`, `--print-screen`, `--debug-layout`, `--install-hooks` / `--uninstall-hooks`, `--focus-pid`, `--version` |
| `app` | The controller: which place the pet lives in, the one timer, sessions (`core::sessions::Store`) and reminders (`core::behavior::Brain`), bubble, list, menu, the click target (`hit` panel), full-screen apps, updates |
| `placement` | The pure layout (§1–4): offered places, default, fallback, zone, home and pet size from plain readings; unit-tested |
| `screens` | What the system says about each display (frame, visible frame, notch, Dock strip and preferences), the window list, the Spaces list, `Cover` and the `EVERY` / `FOLLOW` window behaviours, the `--print-screen` report |
| `topbar` | The top bar place (§2): the panel over the free space, the `NSStatusItem`, the copy in a full-screen app's menu bar |
| `menubar` | The background reader of the menu bar's free space and the Dock's tile counts (Accessibility), woken by app launches, quits and switches |
| `ax` | The Accessibility calls: app menus, status items, the Dock's list; the permission check |
| `dock` | The Dock place (§4): the panel beside the icons, walking or hopping, knocks, magnification, the auto-hidden Dock, the second pet's panel |
| `pet` | The pet's layer (cached frame images, nearest-filter scaling), the second pet's layer, the New Year snow (`StepSnow`) |
| `bubble` | The speech bubble panel |
| `list` | The waiting list panel |
| `menu` | The right-click menu panel with submenus |
| `guide` | The window with the steps to allow Accessibility on macOS 27.3+ (§1.2) |
| `glass` | The system backdrop of the list and the menu (Liquid Glass on macOS 26+, the menu material on 15); `ClawdyKeyPanel`, a panel that can take the keyboard |
| `focus` | Bring the **existing** session window forward (§7) |
| `hooks` | The Unix socket server (`clawdy.sock` in the user's temporary folder, `socket_path`); keeping our hooks in Claude's settings (`core::hooks_install`) |
| `procs` | Is Claude running, which session processes are alive: the process numbers every 3 s on a thread, their paths until a Claude is found (`proc_listallpids` + `proc_pidpath`), as on Windows; a session's own process must still be Claude Code (`claude_process`) |
| `desktop` | Claude Desktop's open chat through Accessibility (§6), every 2 s while Claude Desktop runs (Launch Services is asked for it by its bundle id) |
| `settings` | `UserDefaults` (`io.github.byun1u.clawdy`): `place`, `dockSide` (only the Dock has a side), `theme`, `language`. Start at login is `SMAppService`: on by default, switched on once at the first start of an installed copy (`start_at_login_once`, the owner 2026-12-22; `loginItemSet` remembers it), then the user's, set from the menu in `app.rs` |
| `l10n` | The UI language: the Language setting, else Ukrainian when the system's first language is Ukrainian, else English (`core::i18n`) |
| `update` | PROTOCOL §7 on a worker thread: HTTPS through the system's `curl`, size and SHA-256 check, `codesign` check, the in-place swap, restart |
| `demo` | `--test-window`: the pet in a plain window, playing every state; the test states that `--demo` and `--state` play in the app |
| `overlay` | `--debug-layout`: outlines of what the app reads, on every display |

### Hook helper (`clawdy-hook`)
- Reads stdin JSON, builds the message from PROTOCOL §2. `host`: walks up the parent processes
  with `proc_pidinfo` (at most 16 levels); an ancestor inside Claude Desktop's app →
  `desktop-code`, inside VS Code or an editor built on it → `vscode`, else `cli`. Claude Code is
  found by its executable's path (`core::procs`). Claude Desktop's app is `Claude.app`, or any
  app whose `Contents/MacOS` holds a file named `Claude` **as written** (the folder is read):
  since 2.1.353 the native installer runs Claude Code from a bundle of its own,
  `~/.local/share/claude/versions/bundles/<version>@…/claude.app/Contents/MacOS/claude`, and on
  the Mac's volume, which ignores case, that `claude` answered for `Claude`: every terminal
  session was `desktop-code` (found and fixed 2026-12-21, §10.1).
- `term`: `TMUX_PANE`, `TMUX`, `WEZTERM_PANE`, `KITTY_WINDOW_ID`, `KITTY_LISTEN_ON`. Also the
  **tty** of `claude_pid` (from `proc_pidinfo`): Terminal.app and iTerm2 can find a tab by tty,
  so `TERM_PROGRAM`, `TERM_SESSION_ID` and `ITERM_SESSION_ID` are not sent (they were until
  2026-12-21, and nothing read them).
- Sends one line to `clawdy.sock` (write timeout 200 ms) and gives up after 500 ms in any case
  (`DEADLINE`). Always exits 0, no output, < 20 ms in total (measured: §10 step 8).

## 6. Claude Desktop chats and Design on macOS

**As built (step 12, `desktop.rs`, PROTOCOL §6):** once Accessibility is granted, a background
thread reads Claude Desktop's open chat every 2 s while Claude Desktop runs. There is no separate
setting for it. What follows is the plan and the experiments that led there.

The plan (this does not work on Windows): Electron apps build their
accessibility tree for third-party assistive apps when the client sets the attribute
**`AXManualAccessibility` = true** on the app's `AXUIElement`. With Accessibility permission,
Clawdy can then look for the "Stop response" button / streaming indicator and the chat title.
Steps:
1. `AXUIElementCreateApplication(pid)`, `AXUIElementSetAttributeValue(app, "AXManualAccessibility", kCFBooleanTrue)`.
2. Dump the tree with Accessibility Inspector; find stable markers (prefer roles and AX identifiers over visible text).
3. Poll at most every 2 s, and only while Claude Desktop runs.
Without Accessibility there is activity only: Claude Desktop running → `idle`; macOS has no public
API to read other apps' notifications.

The permission is the one of §1.2.

**Experiment results (step 12, 2026-12-18, M1, macOS 27.3, Claude Desktop 19.x):**
- Setting `AXManualAccessibility` = true works (`AXEnhancedUserInterface` is refused, -25208).
  Before it the window has 10 groups and 3 buttons; 2 s after it, the whole web content: one
  `AXWebArea`, ~316 nodes (groups, static texts, links, buttons, headings, lists).
- Stable markers: buttons and headings carry English `AXDescription` labels ("Hide sidebar",
  "Search", "Recents", "Pinned", "Use incognito", "Dictate", "Use voice mode", "Model: …",
  "Permission mode: …"); the Claude/Code switch is an `AXRadioGroup` ("Claude", "Code"). DOM ids
  (`_r_8_`) and class lists (`cds-btn…`) are generated and change between builds: do not use them.
- Every chat in the sidebar is an `AXLink` whose `AXURL` is `https://claude.ai/chat/<uuid>`
  (projects `…/project/<uuid>`), its text is the chat title: the list could open the exact chat
  with `claude://claude.ai/chat/<uuid>`. Not built: `focus.rs` only brings Claude Desktop
  forward (§7).
- Not seen yet: the markers of a reply in progress (expected: a "Stop response" button in the
  composer) and of a finished or waiting chat in the sidebar. Seeing them needs a chat that is
  streaming while the tree is read; sending a message from the user's account was not done in
  an unattended run. Next: with the user, read the tree every 2 s during a reply and note what
  appears and disappears (labels and roles only).
- Cost to keep in mind: with the attribute on, Chromium keeps the accessibility tree of the
  renderer up to date for the life of the app (some CPU in Claude Desktop while it renders).
  It is read only while Claude Desktop runs, every 2 s, and only once Accessibility is granted
  (`App::watch_desktop`); there is no setting to turn it on or off.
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
the session's folder is raised with Accessibility, then the app is brought forward with `open
<the app's path>`; nothing is ever opened with a folder argument (`open -a … <folder>` could open
a new window). Checked on the M1: Terminal.app
(`--focus-pid`, a development flag); the others are not installed here and were checked by build
only.

| Host | How (`focus.rs`) |
|---|---|
| tmux (in any terminal) | `tmux select-window` / `select-pane` on the hook's pane (and `switch-client` when its session is not shown), then the client's terminal as below |
| Terminal.app | AppleScript: for each window/tab, compare `tty of tab` with the session's tty → `set selected tab`, `set index of window to 1`, `activate` |
| iTerm2 | AppleScript: sessions have `tty` → `select` the session, its tab and window |
| WezTerm | `wezterm cli activate-pane --pane-id`, then the app is brought forward |
| kitty | `kitten @ focus-window` (when its remote control is on), then the app is brought forward |
| VS Code and editors built on it, Ghostty, Warp, Alacritty, others | the window whose title has the session's folder is raised with Accessibility (`AXRaise`), then the app is brought forward with `open <the app's path>`. Without Accessibility only the app comes forward; no tab is chosen |
| Claude Desktop (Code tab and chats) | brought forward by its bundle id (`open -b com.anthropic.claudefordesktop`); no link to a specific session or chat |

Apple Events need `NSAppleEventsUsageDescription` in Info.plist; macOS asks the user once per target app.

## 8. Signing and distribution

| Step | Tool |
|---|---|
| Certificate | **"Clawdy Release"**, self-signed, valid to 2051, SHA-1 `FBF4D9BA1FDFC38E95C8F62DF75A55D2E2045F81` (decided 2026-12-22: no Apple Developer Program, $99/year). The same for every version, so the designated requirement (bundle id + certificate) does not change and macOS keeps the Accessibility permission after an update (checked 2026-12-22, §10.3). It is in the GitHub secrets `MACOS_CERT_P12`, `MACOS_CERT_PASSWORD`, `MACOS_SIGN_ID`; the original is with the owner (made on the Windows PC). CI stops a build signed with another one |
| First start | Not notarized, so Gatekeeper blocks it: System Settings → Privacy & Security → "Open Anyway" (or `xattr -dr com.apple.quarantine`). README, "Install" |
| Sign app + helper | `bundle.sh`: `codesign --force --options runtime -s "$CLAWDY_SIGN_ID"` (the helper first, then the app with `Clawdy.entitlements`). Without `CLAWDY_SIGN_ID`: the local "Clawdy Dev" identity, else ad hoc |
| Try before a tag | A push to a `release/**` branch builds the same signed zip and DMG as a tag (the run's artifact `clawdy-macos`) and publishes nothing |
| Package | `release.sh`: `Clawdy-X.Y.Z-macOS.zip` (`ditto -c -k --keepParent`, for the self-update) and `Clawdy-X.Y.Z.dmg` (`hdiutil create`: the app and a link to /Applications, for a manual install), both in `macos/build/` |
| Notarize (not used: needs a Developer ID) | `release.sh` with `CLAWDY_NOTARY_PROFILE`: `xcrun notarytool submit <zip> --keychain-profile … --wait` and `xcrun stapler staple Clawdy.app`, then the zip is made again from the stapled app; the DMG (signed with the same identity) is notarized and stapled too |
| Updates | PROTOCOL §7 (the asset names are there): GitHub `releases/latest`, tag = version, menu "Check for updates" / "Update to X.Y.Z". The asset is `Clawdy-X.Y.Z-macOS.zip`. Install (`update.rs`): the zip is unpacked next to the app, checked, swapped with the running `Clawdy.app` in one step (`renamex_np`, `RENAME_SWAP`) and started with `open` (a short `/bin/sh` line waits until the old process is gone). No helper program |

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
   (`Clawdy --test-window [--state <name>] [--new-year] [--light] [--compact] [--zoom <n>]`);
   `--print-screen`, `--debug-layout`. Frame images are cached and walking only moves the layer; the app sleeps
   until `Player::next_due` instead of ticking every 25 ms. Release build, M1: CPU 0.03 % asleep,
   0.4 % typing or walking.
3. ✅ `Placement` (`macos/clawdy/src/placement.rs`): `layout(readings, choice)` → place, display,
   zone, home, pet size and the fallback reason; `offered` and `default_place`. Pure, 10 unit
   tests now (`cargo test` in `macos/`): the offered places and the default; pet sizes on the
   M1's 30 pt bar, a 24 pt bar, the 60 pt Dock strip and a non-Retina external display; the top
   bar zone with and without the app menus' edge; the status item fallbacks (no status edge, no
   room, a hidden or too thick menu bar); never under the camera (the M4 at 1710×1107, the M5
   value from step 0b); a bottom Dock on both sides; the other side, then the top bar, when
   there is no room; a side Dock above and below the icons; a Dock too long for the display; the
   estimate without AX and the auto-hidden Dock.
   `--print-screen` also prints what `layout` picks for each place.
   Found on the M1 then: without AX the Dock estimate (kept items × tilesize) ended ~50 pt
   before the real Dock (running apps that are not kept, separators). Step 5 fixed it: the
   estimate counts them (`screens::dock_tiles`) and AX reads the real frame. Status items
   unknown → the top bar is a status item; since step 4 their edge comes from AX.
4. ✅ `TopBarHost` on the M1 (`topbar.rs`, §2 "As built"): panel over the whole free space
   with AX (walks it, knocked from both sides), status item without; feet on the icons' line.
   It played every state in turn until the hooks came (step 8); now `--demo` does that.
   `CLAWDY_LOG=1` prints the free space.
   To check by hand: fullscreen app and menu bar auto-hide; a light wallpaper; Ice/Bartender;
   the first-run Accessibility prompt from the bundle (`open macos/build/Clawdy.app`).
5. ✅ `DockHost` on the M1 (`dock.rs`, run with `--place dock [--side left|right]`): a click-through
   panel beside the icons at level 21, sized from the icons' line (`dock_ground`) of the Dock
   **at rest**: at most the display's scale in pixels per cell (1 pt), the full pet first, so
   the full pet at 2 px (52×38 pt) for the 60 pt strip of tilesize 40 (the `placement.rs` test;
   at first it was the compact pet at 1.5 pt per cell, changed 2026-12-18, §4 "Size"). Its feet
   stand on `DOCK_FLOOR`, 5.5 pt above the screen's edge (step 11), not on the icons' line.
   Measured on the M1 (tilesize → strip): 16 → 36, 28 → 48, 40 → 60, 48 → 74, 64+ → 77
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
     `dock_sides` lists them for the menu, a chosen side without room falls back (`NoRoom`).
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
     clicks and no bubble while hidden (the bubble's 8 s run on: it shows only if the Dock is
     back within them, §1.1). Without AX the pet stays.
     Checked with the user's Dock set to hide and restored from a backup afterwards.
6. ✅ Places (`app.rs`, `settings.rs`): the controller hosts the pet in one place and moves it.
   - Settings in `UserDefaults` (`io.github.byun1u.clawdy`): `place` = topbar / dock,
     `dockSide` = left / right (a `notch` from an earlier build reads as unset). The first run saves the default
     (`DEFAULT_PLACE`: right of the Dock). `--place`, `--side` override them, unsaved. A bare
     `target/.../Clawdy` (no bundle) uses the domain `Clawdy`: test settings with the bundle.
   - The place used is `placement::layout`'s: the chosen one when available, else the fallback
     (no Dock room → top bar); it goes back by itself.
   - Checked again on display or scaling changes (`NSApplicationDidChangeScreenParameters`, which
     also restarts the place; the Dock's resize fires it too), app launches and quits, settings
     changes (read every 5 s; the menu applies its own at once) and every 30 s.
   - Checked on the M1 with the bundle: first run saved `topbar`; `place dock` → right of the
     icons; `dockSide left` → left; tilesize 64 → no room → top bar; tilesize 40 → back to the
     Dock on the left; `place topbar` → top bar. Release: CPU 0.14–0.17 % asleep (one wake a
     second to follow the free space; the bar reader could wake the main thread instead),
     10–12 MB.
   - The settings UI (offered places with the reason when one is not available, sides from
     `dock_sides`) came with the menu, step 11.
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
     no output, no prompt or tool content (checked). (Since Claude Code 2.1.353 its path is
     another, inside a bundle of its own, and the host rule had to change: §10.1.)
   - Processes every 3 s on a thread (~1 ms; 5 s until 2026-12-21, Windows had 3): Claude
     running, sessions whose process died.
   - Hooks: `--install-hooks` / `--uninstall-hooks [--settings <path>]` (without a path: every
     settings file, a moved Claude folder too); installed copies (in an Applications folder)
     add them by themselves when Claude starts. The command is guarded
     (`[ -x "<helper>" ] && "<helper>" || true`, `core::hooks_install::guarded`): an app is
     deleted by moving it to the Trash and nothing of ours runs then, so the hooks it leaves
     must do nothing and succeed, not fail with "command not found" in every Claude Code
     session. An app that finds itself in the Trash while it runs takes its hooks away and
     quits (`hooks::ensure`). Hooks written by an older version (the plain command, or fewer
     events: `PostCompact` came on 2026-12-21) are written again at the next pass. The socket
     reads up to 16 clients at once, each on its own thread (one at a time before: a client
     that stalled held the others for up to 1 s). Checked on a copy of the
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
   beside a side Dock; it follows the pet while it walks. Held at the display's edge, the
   body stays on the display and the tail stays at the pet (`bubble::tail_at`, as on Windows).
   Away and snooze (the brain) hold bubbles back, and a Focus where the app can tell (§1.2).
   - Scene per place, as on Windows: the drawn wide clip (112/84 cells) in the top bar and beside
     a bottom Dock, opening towards the icons as on Windows (the home is at the zone's far end;
     left of the Dock it is mirrored; the status item widens while a wide clip plays); on a side Dock the scripted hops with the second pet coming
     out of the Dock icons in its own panel (`GuestLayer`, icon centres from the Dock's extent).
   - Checked on the M1 with `--demo` states: bubbles in the top bar (panel and, with
     `CLAWDY_NO_AX=1`, status item) and both Dock sides; the scene on both Dock sides, in the
     widened status item, and on a left Dock (tilesize 16) with the guest; the user's Dock was
     restored afterwards.
10. ✅ `ListPanel` + `Focuser` (`list.rs`, `focus.rs`, `app.rs`): a click on the pet opens the
    list of waiting sessions (the Windows list's parts: header, rows with the status dot, title,
    host and "waiting 5 min", hover, system light/dark), next to the pet away from its bar. Its
    metrics follow the system design (the owner's rule), not the Windows list's 300 / 34 / 42:
    280 pt wide, a 24 pt header, 40 pt rows; text 11 pt (header, host, duration) and 13 pt
    (title) (`list.rs`: `WIDTH`, `HEADER`, `ROW`);
    opening it snoozes reminders (PROTOCOL §5.3). A click on a row brings that session's existing
    tab forward and closes the list; a click elsewhere closes it.
    - Clicks: the status item's own window, or a transparent panel kept over the pet
      (`ignoresMouseEvents` false) while the pet's panel lets clicks through; both read by a local
      event monitor (no view or delegate classes for clicks), outside clicks by a global one. The
      app's only Objective-C class is `ClawdyKeyPanel` (`glass.rs`), the list's and the menu's
      panel.
    - Focus: from the session's `claude` process up to the outermost `.app` among its
      ancestors (§7). Parents come from
      `PROC_PIDT_SHORTBSDINFO`: the full info is refused for the root-owned `login` between
      Terminal and the shell. Terminal.app / iTerm2 by `tty` with AppleScript (`osascript`);
      VS Code, other editors and other terminals: the window with the session's folder in its
      title is raised with Accessibility, then the app comes forward with `open <the app's
      path>`; Claude Desktop with `open -b` and its bundle id (LaunchServices:
      `NSRunningApplication.activate` is refused to a background app since macOS 14). The first
      build ran `open -a … <cwd>` for VS Code; that is gone (§7).
    - The hardened runtime refuses Apple Events silently without
      `com.apple.security.automation.apple-events`: `Clawdy.entitlements`, signed in `bundle.sh`.
    - Checked on the M1: click on the pet → list with a waiting session → click on the row → the
      session's Terminal tab came to the front (from Finder).
11. ✅ Themes, menu, settings (`menu.rs`, `glass.rs`, `settings.rs`, `pet.rs` `StepSnow`). Updates
    were done in step 13 (the asset name is in PROTOCOL §7 now).
    - Pet theme Automatic / Default / New Year: Automatic = 15 December to 15 January (local
      date, as on Windows), re-checked every 5 s; New Year atlases, the beanie falling off every
      3–6 min while idle, snow. The app moves the snow every 60 ms (`pet.rs` `StepSnow`, as on
      Windows; not a `CAEmitterLayer`, the reason is below): one cell per flake (two on a light
      bar, in the two blue-greys), 3–7 cells a second, one flake per 45 px of width. Beside the
      Dock the snow falls from the Dock's height: the snow covers the Dock strip, its top edge
      where the flakes start.
      **Intended difference from Windows** (the owner asked for snow along the whole bar): the
      number of flakes follows the width of the whole zone, the menu bar's free space or the
      Dock's zone: `(width in px / 45)` clamped to 4..200 (`StepSnow::fill`). Windows counts the
      pet's own window only and caps it at 14 (`windows/clawdy/src/main.rs`:
      `(w / 45.0).clamp(4, 14)`).
    - Right-click menu: our own panel on the system backdrop (Liquid Glass `NSGlassEffectView` on
      macOS 26+, the menu material on 15; the list uses it too), text in the Windows colours,
      translucent hover. Sections: where Clawdy lives (offered places; one not available now
      says why, and can still be chosen: Clawdy goes there when it returns), the side (left/right or
      above/below the Dock; sides without room greyed), pet theme, language
      (Automatic / Українська / English), then, in this order (`app.rs` `menu_items`): start at
      login (`SMAppService`), "Move Clawdy to Applications to watch Claude…" (only when the app
      runs straight from a download or the disk image, `hooks::not_installed`), "Allow Accessibility…" (while not
      granted), "Check for updates" / "Checking for updates…" / "Update to X.Y.Z" (step 13),
      Quit. Changes apply at once and are saved.
    - Grouped like a macOS menu (the user asked for it short and tidy): three rows — where Clawdy
      lives, pet theme, language — each with its current value and a submenu opening at the side
      on hover (places with the side below a separator); then, after a thin separator, start at
      login, the two items shown only when needed (move to Applications, Accessibility) and the
      update item; then a separator and Quit. No "copy diagnostics" item:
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
      density (one flake per 45 px, up to 200 flakes; Windows caps its window at 14). It is
      moved by the app every 60 ms like on Windows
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
      starts from; a light/dark switch (`AppleInterfaceThemeChangedNotification`) or a new
      wallpaper (checked every 5 s) restarts the place. A change of the pet's theme (the
      setting, or the date under Automatic) does not: the atlas and the snow are swapped where
      the pet is (`TopBar::set_theme`, `DockPet::set_theme`), as on Windows, so a pet that walks
      goes on walking (checked on the M1: Default → New Year → Default while walking, no jump,
      the beanie, scarf and snow come and go). A zero-length status item as a probe is no good:
      it still takes 16 pt and shifts the icons. The Dock follows the system theme. Checked:
      dark theme + Big Sur (dark bar), dark + Silver (light bar), light + Silver, back.
    - Checked on the M1: the menu on Liquid Glass, the New Year pet in the menu bar.
    - Parity with Windows (2026-12-18, from a code audit of both apps):
      - a restart of the place (light/dark, wallpaper, side, Dock size, fallback) keeps the same
        pet (`core::anim::Player::moved`): it goes on with what it was doing, no new wake-up;
        a new wallpaper restarts only the top bar (the Dock does not depend on it);
      - side Dock: the pet faces the desktop (mirrored on a left Dock) and stands at the
        bottom of its zone, as on a vertical Windows taskbar; the second pet follows the zone;
      - snow: flakes stay put on the screen when the zone moves (no restart, no freeze while
        the Dock is magnified), move by one device pixel like Windows, a new pattern each time;
      - bubble: Windows colours (border `muted`), one outline around body and tail, no
        shadow, the tail 2 device pixels off the bar, redrawn on a light/dark switch, ends on
        time, a click opens the list. Opening the list clears the bubble for good (it was
        seen). The menu only hides it: it is back when the menu closes if its 8 s are not
        over;
      - list: the duration column as wide as its text (at most half the row); beside a side
        Dock it hangs above the pet like Windows;
      - the menu's theme and language lists in the Windows order, "Check for updates";
      - a locked screen pauses everything (`com.apple.screenIsLocked` / `…Unlocked`).
      - Kept on purpose: knocks also from longer app menus, new status items and the magnified
        Dock (the user asked for both sides).
      - Done after the user's check (2026-12-18): clicks count on the pet's drawn pixels only
        (`PetLayer::drawn_at`); Esc closes the list and the menu, as on Windows: they are key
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
    together; the site's macOS "coming soon" becomes a download). Partly done:
    - Done (2026-12-18): self-update (PROTOCOL §7, `update.rs`, shared `core::release`; menu
      "Check for updates" like Windows; checked: GitHub check, download through curl, the
      in-place swap on a copy of the bundle, a broken zip changes nothing); `release.sh` makes
      `Clawdy-X.Y.Z-macOS.zip` and `Clawdy-X.Y.Z.dmg` (577 KB and 983 KB for 0.1.6), with
      Developer ID signing and notarization when `CLAWDY_SIGN_ID` / `CLAWDY_NOTARY_PROFILE` are
      set; `.github/workflows/macos.yml` (fmt, clippy, tests; on a tag the zip and the DMG go to
      the release; signing steps wait for the secrets listed in it).
    - 2026-12-22: no membership (the owner). Releases are signed with a self-signed certificate (§8);
      README and site have the macOS texts. Left: §10.3.

### 10.1 The Mac session of 2026-12-21 (the task written on the Windows PC, and what was found)

**What happened.** The Mac work ran on Windows for the first time, was reviewed whole by three
independent reviews, tested through the interface in every taskbar position and theme, and
fixed. Much of that changed code the Mac shares: `core/` (sessions, behavior, hooks_install,
i18n), the macOS helper and one call in `app.rs`. From the PC it was formatted, linted and
type-checked for the Mac; none of it had run on a Mac. The record of that day is
docs/windows.md, "Checked on the Windows PC (2026-12-21)". PROTOCOL changed there in §1
(settings file), §2 (`agent`, `ts`, `term`, `host`), §3 (the helper's limits), §4 ("who asked"),
§5.1, §5.3 (the ladder, "not seen"), §6 and §7 (retry after a failed download).

The same night all of it ran on the MacBook Air M1 (macOS 27.3, Claude Code 2.1.354). The
boxes below are the PC's list; under each is what was seen. What the Mac found on its own is
in "Found on the Mac", and it changed PROTOCOL again: §1 (the backup's access rights), §2
(`host` and `claude_pid` with Claude Code's own bundle; three `term` fields gone), §4 (the
process must still be Claude Code, on macOS too), §5.3 (the hooks while the screen is locked).

**How it was run.** macOS has one socket per user, so there is no pipe of its own for a test
as on Windows. Instead `macos/build/Clawdy.app` was moved aside for the time (the user's own
sessions' hooks, which point at it, then do nothing) and a signed copy of the bundle ran from
a temporary folder, under a `target` folder of a stand-in Cargo workspace (a development
build: it keeps no hooks and never updates). It heard only the test's own events: a real
Claude Code session (`claude --setting-sources project --settings <test hooks> --model haiku
--permission-mode manual`, in a pseudo-terminal a script typed into; its hooks noted the names
of the input's fields and passed the input to the new helper), or lines written to the socket
with a `ts` in the past (a session that "has waited 4 min 50 s" gets its 5 min reminder 10 s
later). The user's `~/.claude/settings.json` was not touched: hooks were installed into
copies (`--settings <path>`, and for the app's own pass `HOME` pointed at a test folder for
a copy of the bundle outside any workspace). States were read from `CLAWDY_LOG`, pictures
from screenshots. Where "away" would have held a reminder back, a posted mouse move stood in
for the user; where "away" was wanted, the Mac was left alone for 5 min.

**A. Build and tests**

- [x] `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, `cargo test
      --locked` in `macos/`, and the same two for `clawdy-core`: green at the first run
      (`macos/` 19 tests, `core` 91: the one more than on Windows,
      `hooks_install::tests::a_private_settings_file_stays_private`, passed). After the day's
      changes: `macos/` 22, the helper its first test, `core` 91.
- [x] The Windows side from the Mac: `cargo check --target x86_64-pc-windows-msvc
      --all-targets` in `windows/` and in `core/`, before and after the changes, and `cargo
      clippy` for `core` with that target: clean.
- [x] `macos/bundle.sh` (signed "Clawdy Dev"), the app started: the pet in the top bar (the
      panel left of the status items) and next to the Dock, right and left, with the New Year
      look and the snow. Seen on screenshots.
- [x] CI: `macos.yml` on `0416113` is green (57 s), the new step "Lint shared logic (core/)"
      among them. Its release job did not run (no tag): the `concurrency` group it shares with
      the Windows one is still untried.

**B. Behaviour**

- [x] **Who asked.** A real session, twice. (1) The main agent starts a background subagent
      (12 × `sleep 4`) and asks for `touch`: its `PermissionRequest` has no `agent_id`; the
      subagent's 12 pairs of `PreToolUse` / `PostToolUse` and its `SubagentStop` carry its id.
      The pet: the scene and the bubble at the request, then guarding for 62 s through all of
      them, until the answer; then typing, then waiting. (2) The subagent asks
      (`PermissionRequest` with its `agent_id`; the `Notification` 6 s later has none and
      changes nothing), the main agent runs 10 × `sleep 4`: guarding for 49 s through all of
      them. Seen there and new: the main agent then finished, and its `Stop` ended the wait
      for the answer as PROTOCOL §4 says, with the subagent's dialog still open: the pet
      stood "waiting", not "needs permission" (part E). Also seen: after a background
      subagent ends, Claude Code starts a turn on its own with `UserPromptSubmit`, as its
      hooks reference says; and after each `Stop` one more `SubagentStop` comes, from an agent
      that sent no `SubagentStart` (ignored: the session is `waiting`).
- [x] **The ladder.** Lines on the socket. A stopped "9 min ago": one wave with its bubble
      at once (its 5 min step). B stopped: the ladder anew. A new turn in B, then the marker
      written to its transcript: `Waiting(Walk)` 1.0 s later and no reminder in the next
      48 s. A's 10 min reminder came 60.0 s after the app got A's line (due: 60 s), with the
      bubble. Then both answered, B's wait became the last ladder and went, and A stopped
      "4 min 50 s ago" (older than B's wait): its 5 min wave with the bubble 10.0 s later.
- [x] **An old interruption marker.** The real session. Esc during `sleep 60`: the marker
      was in the transcript 0.10 s later and the pet was idle 1.55 s after Esc. Clawdy quit,
      started again 12 s later; a new prompt in that session 28 s after the marker: typing
      for 16.8 s until `Stop`, never idle.
- [x] **The settings file.** On copies. `--install-hooks --settings <path>`: a `-rw-------`
      file with one of our hooks removed has 14 again and is still `-rw-------`; a file with
      a byte order mark, CRLF and mode 640 is read, written back without the mark with its
      mode, the user's own hook kept; a second install gives the same bytes; uninstall leaves
      the user's hook alone; no `settings.json.clawdy-tmp-*` after any of them. The app's own
      pass (a copy of the bundle outside any workspace, `HOME` at a test folder, a copy of
      the real file whose hooks point at a helper that is gone): `Ok(true)`, then `Ok(false)`
      for the second pass of the start (one at a time): 14 hooks at its own helper, the
      user's 3 other hook commands kept, the mode kept. **Found:** the backup of a
      `-rw-------` file was `-rw-r--r--` (below).
- [x] **The helper.** `ts` is read first (in a line caught on the socket it was 3–5 ms after
      the moment before the process was started); the line has `"agent"` (the subagent's id,
      `null` for the main agent), no prompt and no tool content. Run time, process start
      included, 300 runs each in turn with the app listening: 4.46 ms median (4.84 at the
      90th percentile, 5.02 at the 95th) against 4.40 (4.76, 4.89) for the helper of
      `315cc3d`; `/usr/bin/true` takes 2.00 ms the same way. Exit code 0 and nothing printed
      in every run. (Step 8's 3.9 ms was measured another way.)
- [x] **Texts.** `core`'s tests in both languages, and live: with one chat "Waiting for you
      25 min", with two "Waiting for you 25 min · 2 chats" (each after 5 min without input);
      a row whose `host` is `made-up` reads "Terminal".
- [x] Nothing else of `macos/` noticed: it builds and lints clean.

**C. Measured: the load by thread**

`tools/mac/threads.py <pid> <seconds>` (new: every thread's CPU time, by its name) beside
`rusage.py`, 20 s after the start, over 40 s, the Mac left alone, Claude Desktop not running,
730 processes. % of one core:

| State (Default theme unless said) | whole app, before → after | `clawdy-desktop` | main | `clawdy-procs` | `clawdy-menubar` | drawing (unnamed) |
|---|---|---|---|---|---|---|
| Dock, asleep | 0.70 → 0.25 | 0.46 → 0.006 | 0.16 | 0.05 | 0.004 | 0.02 |
| Dock, the real states (idle) | 0.70 → 0.23 | 0.46 → 0.006 | 0.15 | 0.05 | 0.002 | 0.02 |
| top bar panel, asleep | 0.65 → 0.23 | 0.39 → 0.006 | 0.12 | 0.04 | 0.05 | 0.02 |
| top bar panel, typing | 1.07 → 0.70 | 0.39 → 0.005 | 0.49 | 0.05 | 0.04 | 0.11 |
| top bar panel, asleep, New Year snow | 1.36 → 0.98 | 0.40 → 0.005 | 0.69 | 0.05 | 0.05 | 0.19 |
| Dock, asleep, New Year snow | 1.59 (before only) | 0.42 | 0.88 | 0.06 | 0.002 | 0.22 |
| status item (no Accessibility), asleep | 0.47 (no such thread) | none | 0.29 | 0.04 | none | 0.14 |

- **What it showed, as on Windows that day: a periodic read, not the picture.** With
  Accessibility granted, the thread that reads Claude Desktop's open chat took 0.39–0.46 % of
  a core in every state, more than all the rest of the app at rest, and that with Claude
  Desktop **not running**: to find it, the thread read the path of every process (9 ms for
  730) every 2 s, for as long as it was not found.
- **Fixed** (`desktop::find_app`): Launch Services is asked for the app by its bundle id. One
  question took 12 µs, and a thread without a run loop saw an app come and go at its next
  look (a small program, TextEdit started and quit). The thread now takes 0.006 %; the app at
  rest 0.23–0.25 % instead of 0.65–0.70 %. Wake-ups, energy and memory (14–16 MB a minute
  after the start, 14 MB after 10 min) are as they were. Checked with Claude Desktop started for it: found
  ("1 window(s), 0 chat(s) read"), 0.02 % for the thread while its window shows no chat,
  dropped when it quit.
- **What is left at rest:** the main thread 0.12–0.16 % (the tick, the look for a full-screen
  app every 2 s, the settings every 5 s), the process list every 3 s 0.05 % (1.6 ms a time),
  the status items every 2 s 0.05 % (the top bar only), the drawing 0.02 %. The Dock's own
  read every 30 s is 0.004 %. The snow adds 0.75 % (0.57 on the main thread, 0.17 drawing),
  typing 0.46 %. Nothing else stood out, and none of it was changed: the frames and their
  times are what they were.

**D. Found by the review on the macOS side**

- [x] `tick` returned before `decide` while a full-screen window covered the pet on its own
      desktop, and for a status item over a full-screen Space. Fixed: the brain runs there
      too, with `unseen` set, as on Windows; the pet's own picture still waits. (The New
      Year beanie does not fall while unseen: asked for then, the clip would play as the pet
      comes back.) Checked with the pet as a status item under TextEdit in full screen: a
      turn that began and was interrupted there was `Working`, then `Idle` 1.4 s after the
      marker (the build as pushed logged neither until the pet was seen); 5 min without
      input, two chats waiting, then a mouse move: no reminder in 5 s under the app, and
      "Waiting for you 25 min · 2 chats" about a second after full screen was left.
- [x] `focus.rs` logged the whole target, a Claude Desktop chat's title in it. Now the host
      and the process id only.
- [x] The helper no longer sends `term_program`, `term_session_id` and `iterm_session_id`:
      nothing read them (Terminal and iTerm2 are found by the tty), and what is not needed is
      not sent (PROTOCOL §2).
- [x] The hooks pass while the screen is locked: it runs, on both systems (PROTOCOL §5.3).
      The sessions are followed while locked, and the hooks are what lets them be. On macOS
      the pass moved from `upkeep` to where the process list comes in (`drain`), as on
      Windows: also reached while locked or covered. Checked unlocked, on a copy of the
      settings: a hook removed by hand 6 s after the start was back 10 min 6 s after the
      start, the file still `-rw-------`. Not tried under a real lock (it needs the password
      to end) nor a posted one (`com.apple.screenIsLocked` would tell every other app the
      screen is locked): the locked branch calls the same `drain`.
- [x] The comments: `procs.rs` and `app.rs` say 3 s; `list.rs` cites PROTOCOL §5.4 and §5.3;
      `desktop.rs` says the chat waits.
- [x] `procs::claude_process`: a session lives only while its process number still belongs
      to a Claude Code executable or `node` (PROTOCOL §4), asked for the sessions' own
      processes when a process list comes (one path each; the list itself still holds every
      number). It matters here: an app started during this session got the number 212, so
      the numbers do go round on a working Mac. Checked: a session with a tool running whose
      number belongs to `sleep` is dropped 2.5 s later; one of a live Claude Code is kept.

**Found on the Mac** (each has a test)

- **Every terminal session was `desktop-code`.** Since 2.1.353 the native installer runs
  Claude Code from a bundle of its own
  (`~/.local/share/claude/versions/bundles/<version>@…/claude.app/Contents/MacOS/claude`).
  The helper took an ancestor for Claude Desktop when its app's `Contents/MacOS` had a file
  `Claude`, and on a volume that ignores case `claude` is that file. So the list said
  "Claude · Code" and a click on the row brought Claude Desktop forward, or started it. Now
  the name is read from the folder as written (`in_claude_desktop`). A real session reads
  `cli` again.
- **A click on a row would have opened Claude Code's bundle.** `focus.rs` took the first
  `.app` among the session's ancestors for the terminal: now Claude Code's own bundle, which
  it would have opened (a new Claude Code with no terminal), leaving the tab where it was.
  `outer_app` skips Claude Code itself. Checked with `--focus-pid` on this session's own
  process: Finder in front before, Terminal after, with the tab of that tty selected and no
  new process.
- **The backup of a private settings file was readable by everyone**: `settings.json.clawdy-bak`
  of a `-rw-------` file (it can hold tokens) was written `-rw-r--r--`. It gets the file's
  access rights now, as the new file does (`private_like`; PROTOCOL §1).
- **`dev_build` took any path with `/target/` for a development build** (a user named
  "target" would get no hooks and no updates): only the `target` folder of a Cargo workspace
  now, and the bundle beside one, as on Windows that day.
- **The load, as on Windows that day, was a periodic read and not the picture** (part C):
  looking for Claude Desktop among all processes every 2 s.

**E. The owner's decisions**

Four of the five were made the next day (§10.2). Still open:
- The next `v*` tag publishes `Clawdy-X.Y.Z-macOS.zip` and the `.dmg` beside the Windows
  installer (`macos.yml` has a release job), while both READMEs say the macOS app is in testing
  with no release yet. Either the tag ships the Mac app (then the READMEs change), or that job
  is held back.

**Not done that night**

- The lock (above). A session inside tmux, iTerm2, VS Code or Claude Desktop's Code tab with
  the new Claude Code: only Terminal.app was at hand; `outer_app` and `in_claude_desktop` are
  tested with their paths.
- The M4: everything above is from the M1.

### 10.2 The owner's decisions of 2026-12-22 (made, built and checked on the M1)

PROTOCOL changed first: §1, §2 (`tool`), §4 ("who asked", a request and the end of the turn),
§5.3 (a lock is an absence), §5.4 ("Side"). All the logic is in `core` (97 tests, 6 of them
new); each app got a few lines. Checked as in §10.1 (a copy of the bundle, the real one moved
aside; a real Claude Code 2.1.354 session with Haiku, or hook inputs through the real helper).

- **A background subagent's request stands when the main agent finishes** (the owner: change).
  Before, `Stop` ended every request, so the pet stood "waiting" with the dialog open. Now it
  goes on guarding, and when the request ends by that subagent's own event the session waits
  since the `Stop` (it does not "work": a background subagent does not wake a session that
  waits). What was looked at first, with a real session: a refused background subagent sends
  its `SubagentStop`, and Claude Code then starts a turn of its own (`UserPromptSubmit`), so
  a request does not stay for good. A subagent the main agent waits for is another matter: it
  runs inside the main agent's Agent call, and refused it sends nothing more (seen once, with
  `WebFetch`): there the main agent's `Stop` still ends the request. The two are told apart
  by the tool calls that run (`Session::in_background`).
  Checked with a real session: the request, then `Stop` 3.7 s later, the pet guarding for
  31 s until the answer, then "waiting" at once (the subagent's `PostToolUse`), the turn
  Claude Code starts, "waiting" again. Refused: `Stop` 19 ms after the request, guarding for
  21.7 s, then "waiting" (`SubagentStop`). The subagent inside a call: its events as seen,
  through the real helper: guarding through the Agent call's end, "waiting" at `Stop`.
  (Claude Code 2.1.354 started every subagent in the background when asked not to, so that
  last case could not be had from a real session again.)
- **Two tools of one agent at once, one asks** (the owner: change). The helpers send `tool`:
  a 64-bit hash of the hook's `tool_name` and `tool_input` (`core::sessions::tool_key`). Seen
  with a real session: a `PermissionRequest` has no `tool_use_id`, but its name and input,
  and so its hash, are those of the call's `PreToolUse` and `PostToolUse`. The end of another
  call no longer answers a request. Checked through the real helper: `Read` and `WebFetch`
  begin, `WebFetch` asks (its input's keys in another order), `Read` ends: still guarding;
  `WebFetch` ends: typing. Haiku would not make two calls in one message when asked, so not
  from a real session. The helper's run time: 4.45 ms median against 4.40 for the helper of
  `0416113` with a small tool input, 6.21 against 5.84 with one of 210 KB (200 runs each).
- **A lock is an absence** (the owner: change). `Brain::locked`, called while the screen is
  locked: at the unlock, with something waiting, the return greeting, however short the lock.
  A test in `core`; **not tried on a real lock** (it needs the password to end). To try by
  hand: let a chat wait a few minutes, lock, unlock: a wave and "Waiting for you N min".
- **Windows: the side with room for the widest scene** (the owner: change; when the other
  side has no room either, the pet stays where it is; no room at all, no pet).
  `core::fit::takes_other_side` and `widest_scene`, a test with the PC's numbers (104 px and
  505 px at 200 %); `windows/clawdy` type-checks and lints for Windows from the Mac. **Not
  run on Windows**: docs/windows.md has what to check. The Mac keeps its own rule (a Dock
  side without room for every animation is not offered, §1).

### 10.3 Before the release of 0.2.0: what only the Mac can do

Branch `release/0.2.0` (`git fetch && git switch release/0.2.0`). The owner decided on 2026-12-22:
0.2.0 for both systems, not a beta; no Apple Developer ID; a self-signed certificate (§8). Do **not**
tag, merge into `main` or publish: `main` deploys the site, a tag releases for everybody, and the
owner says when. Commit results and fixes to this branch and tick the items here.

The files to test are CI's, not a local build (that one is signed "Clawdy Dev"):
```bash
gh run list --workflow macos --branch release/0.2.0 --limit 1
gh run download <id> -n clawdy-macos -D ~/Downloads/clawdy-ci
```
Before starting: quit the Clawdy that runs, and move an installed `/Applications/Clawdy.app` aside
(do not delete it). The owner has to be there for the password and for the Accessibility switch.

**Must pass (the release waits for them)**
- [x] `cargo test` in `core/` and `macos/`, with the ignored `swap` test after `bundle.sh`; fmt, clippy.
      2026-12-22, MacBook Air M1, macOS 27.3.1: `core` 102, `macos/` 23 and the helper's 1, all passed; the
      ignored `swap`, update check and download tests too; fmt and clippy clean.
- [x] The signature: `codesign --verify --deep --strict`, and `codesign -d -r-` names
      `FBF4D9BA…5F81` for the app **and** for `clawdy-hook`.
      Checked on CI's files of `01b354a`: valid, the requirement names it for the app and the helper; the
      DMG is not signed, on purpose. To repeat if the code changes again.
- [ ] **The install as a user does it**, by the README's steps to the letter. `gh` does not mark
      files as downloaded: get the DMG with a browser (the run's page, Artifacts), or add the mark:
      `xattr -w com.apple.quarantine "0083;$(printf %x $(date +%s));Safari;$(uuidgen)" <dmg>`. Does the DMG
      itself open? Is the first start blocked, what do the window and its buttons say, does "Open
      Anyway" come and does one approval do? Then the `xattr` way, on a fresh copy. Correct both READMEs
      and the site's two pages (`#mac`) where the words differ from the screen, in English and in Ukrainian.
- [ ] Started from Applications: the hooks are written with the right path, a real Claude session
      makes it type. Started from the DMG: the menu asks to move it to Applications, no hooks.
- [x] **An update keeps everything.** Two versions signed with the release certificate are needed:
      CI's 0.2.0 and one more (change the version to 0.2.1 on a scratch branch `release/test-update`,
      push, take its artifact, delete the branch). Install 0.2.0, allow Accessibility, then let the
      updater's code (`put_in_place`) put 0.2.1 in its place; GitHub's latest release cannot be used
      before there is one. After the restart: Accessibility still allowed **and working** (the pet walks
      the bar, not only a tick in Settings), no Gatekeeper window, login item, hooks and settings kept,
      no old copy left. If the permission is lost, say so in the READMEs and in §8.
      2026-12-22, macOS 27.3.1: an earlier 0.2.0 → 0.2.0 of `01b354a` → 0.2.1 with `put_in_place`, then
      0.2.1 → 0.2.0 by the running app itself (a local zip as the release), restart included. Each time
      the pet walked the bar (AX edges in the log), no window, `settings.json` byte for byte the same,
      place and login item kept, one `Clawdy.app` left.
- [x] What `f41ebaa` changed in `core` (PROTOCOL §4, §5.1), with a real session: three tools in one
      message where one asks → guards until the answer; a question (AskUserQuestion) answered → types.
      A real session (Claude Code 2.1.355, Sonnet, CI's app and helper of `c303b1a`): `Read`, `touch`
      and `Read` asked for in one message. `touch` asked: guarding for the 12 s until the answer, then
      typing; the second `Read` began only after it. The question: guarding, typing at once after
      the answer, waiting at `Stop`.
- [x] A real lock (the owner): a chat waits for a few minutes, lock, unlock → a wave with "Waiting for
      you N min"; nothing when no chat waits. The owner checked it on CI's build of `9d33d1a`, 2026-12-22.
- [ ] Uninstall by the README: only our hooks go, the login item goes, nothing of ours is left running.

**Media** (demo sessions only, nothing private on the screen; new animations need the owner's yes first)
- [x] `docs/media/list-mac-en.png`, `list-mac-uk.png`, `menu-mac-en.png`, `menu-mac-uk.png` from the
      running app, and one picture of the pet in the menu bar and one next to the Dock
      (`place-mac-bar.png`, `place-mac-dock.png`; Default theme). Taken at 2 px per point with demo
      sessions on the socket, over a plain window; the language from the argument `-language uk`,
      which changes no saved setting.
- [x] Put them into both READMEs ("On a Mac"); alt texts in the page's language. The website shows `mac-*.gif`
      (`tools/readme_media.py`) instead of screenshots since 2026-12-22 (the owner).
- [x] **Take `menu-mac-en.png` and `menu-mac-uk.png` again, before the release** (done 2026-12-22): the first row is "Position" /
      "Розташування" now (it was "Where Clawdy lives"), as on Windows.

**Start with the system, on by default** (the owner, 2026-12-22; `app.rs` `start_at_login_once`; written and linted
on the PC, run on the M1). On a Mac, with a bundle in Applications:
- [x] `defaults delete io.github.byun1u.clawdy loginItemSet`, the login item off, start → the menu's item is ticked.
      2026-12-22, CI's build of `a447b4f` (the first one made on macos-26, SDK 26.5; menu and list look the same).
- [x] After a restart of the Mac it starts by itself (the owner, 2026-12-22).
- [x] Switch it off in the menu, restart Clawdy → still off. (Not tried: switching it off in System Settings;
      once `loginItemSet` is there the app does not look at the item at all.)
- [x] Started from the DMG or as a development build (`macos/build`): no login item, not even tried.

**Found on the way, fixed**
- Started from a DMG without the quarantine mark (`curl`, `gh`), the app is not translocated: it wrote
  hooks with a path on the image, dead once ejected. A copy on a read-only volume counts as not
  installed now (`hooks::not_installed`, a test).
- The shadow of the list and the menu outlined square corners around the round glass: the panel's
  content is clipped to the radius now (`glass.rs`).

- The self-signed DMG was blocked itself ("Not Opened"): the image is not signed now (`release.sh`).
- The app had no icon: `clawdy.icns` from `tools/make_icon.py`.
- Accessibility on macOS 27.3: the settings page is "System & App Protection Override" now. An
  app that asks (`AXIsProcessTrustedWithOptions`) gets no window and is not listed. Tried from a test
  app too, with the new target option (all apps, three named apps, Finder): each time
  `universalAccessAuthWarn` logs `phase=notEntitled`. Apps granted before 27.3 stay listed; a new one is
  there only after the user adds it with "+". Apple says no more (developer.apple.com/news/?id=oqng0zjk;
  forum thread 860570 has no answer), other apps show the steps themselves (WorkspaceMenu, KiwiDesk).
  So does Clawdy now (`guide.rs`, §1.2), at every start until it is allowed; checked by the owner up to
  the entry in the list, and the window closed by itself. Not tried: an app with a
  paid Developer ID (forum users with one report the same).
- The pet between the icons: without Accessibility it is a status item, and macOS puts every item that
  comes later left of it. An empty item, made for 0.3 s every 10 s, shows whether that happened; only
  then is the pet's item made again (`TopBar::keep_leftmost`), as that blinks for 0.2 s.

**Not needed for the release**
- §11's notch item: the owner decided on 2026-12-22 that 0.2.0 does not wait for a Mac with a notch
  (Clawdy has no place at the notch), and the release notes do not mention it.
- [ ] A macOS 15 virtual machine (§0.1): starts, menu bar, hooks, "Open Anyway" wording.

**Review before the release (2026-12-22, on the M1).** Independent agents ran every check, reviewed the
code, the workflows and the texts, and looked at the fixes again. Fixed: the Dock place and the
controller read the room differently (the pet moved back and forth beside a full Dock); a failed update
download waited a day; Accessibility allowed or taken away later was not followed; hook events over
1 MiB were lost (16 MiB now; the helper takes 3.5 ms for a normal event, 10.5 ms for 5 MB); the order of
the keys in `settings.json`; Claude Code from npm on Windows. Three copies ran for a minute (right and
left of the Dock, top bar): no needless move. The owner then went through CI's build of `9d33d1a` on the M1
and reported that all of it works: the states, the list, the menu, a Dock full of minimized windows, a Dock
moved to another edge, a lock, Accessibility off and on. Left for the PC: docs/windows.md, "Task for the Windows PC".

**After the owner's yes (one machine does it, once)**: the Windows PC does it (the owner, 2026-12-22).
The Mac's checks are done. Not done, and not holding the release: the `xattr` way, the uninstall by the
README, macOS 15.
1. CI green on the branch, then the tag on its last commit: `git tag v0.2.0 && git push origin v0.2.0`.
2. The release must have three files: `Clawdy-Setup-0.2.0.exe`, `Clawdy-0.2.0-macOS.zip`,
   `Clawdy-0.2.0.dmg`. Only then fast-forward `main` to the same commit and push it: that puts the
   READMEs and the site live, and they must not offer a DMG that is not there yet.
   The Mac job often waits, or fails after 15 minutes because GitHub had no Mac free ("The job was not
   acquired by Runner", many times on 2026-12-22, on macos-15 and once on macos-26): that is not the
   code, `gh run rerun <id> --failed`, again if needed. The same before the tag: the branch's last
   commit must be green. Do not move the tag, do not push `main` until all three files are there.
3. `gh release edit v0.2.0 --title "Clawdy 0.2.0" --notes-file docs/releases/0.2.0.md`.
4. The repository's page: `gh repo edit --description "A tiny pixel pet on your Windows 11 taskbar or
   next to your Mac's Dock that shows what Claude is doing. Unofficial fan project." --add-topic macos
   --add-topic menu-bar`. Upload `docs/media/social-preview.png` in Settings →
   Social preview (by hand).
5. An installed Windows 0.1.6 updates itself to 0.2.0 (Check for updates); install the DMG from the
   release page once more.

## 11. Acceptance checklist
- [ ] Every Mac: 2 places, right of the Dock by default; no room there → the top bar, and back.
- [ ] Notched Mac (M4) at every "Looks like" scaling: the top bar pet never under the camera.
- [ ] Top bar on an external display and on a Mac without a notch: the pet sits left of the status
      icons, walks in the free space, is knocked when app menus grow, falls back to a status item
      when there is no room; app menus under the panel stay clickable.
- [ ] Dock at the bottom, left and right; pet on both sides; Dock sizes small to large; new app
      icon knocks the pet; needs-permission scene over the Dock icons.
- [ ] Top bar: a new status icon knocks the pet; app menus growing knock it.
- [ ] Hiding (§1.1): fullscreen app → the Dock pet hidden; the top bar pet never over the app,
      but in the app's menu bar while it is slid down; both back when full screen ends. Menu bar
      auto-hide and Dock auto-hide → pet shown only with its bar.
- [x] Accessibility: the window with the steps at every start until it is allowed, "Not now" closes it.
- [ ] Lid closed with an external display → the pet in the chosen place on that display (the
      place does not depend on the screen); lid open → back, never under the camera.
- [ ] Spaces, Stage Manager: nothing overlaps or gets stuck.
- [ ] States from a real CLI session: working → waiting → wave at 5 min → walking → reminder at 10 min.
- [ ] Permission prompt → bubble at once.
- [ ] No Claude running → sleeping.
- [ ] Click → list with correct durations; row → the right Terminal/iTerm tab comes forward.
- [ ] `~/.claude/settings.json` keeps the user's own hooks; uninstall removes only ours.
- [ ] uk system language → Ukrainian strings.
- [ ] Light and dark appearance, Default and New Year themes, in both places.
- [ ] Without Accessibility permission everything still works (estimates instead of exact frames).
- [ ] Idle CPU ≈ 0%, RAM < 30 MB; nothing slow on the main thread.
- [ ] `arm64` only; builds with deployment target 15.0 with no availability warnings; runs in a
      VM on macOS 15 and on both Macs on macOS 27.
- [ ] Step 0 done: models, screens and every "Looks like" option recorded; step 0b rules written;
      `Placement` unit tests cover the table of known Macs.
