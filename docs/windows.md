# Clawdy for Windows 11

## Build

Requirements: Rust stable (MSVC toolchain), Visual Studio Build Tools (C++ workload), Windows 11.

```powershell
cd windows
cargo build --release
# target\release\clawdy.exe, target\release\clawdy-hook.exe
cargo run -p clawdy -- --side right     # run from source (no hooks installed, no updates)
```

Installer: Inno Setup 6 (`winget install JRSoftware.InnoSetup`), then from the repo root:

```powershell
python tools/make_icon.py                      # only when the sprite changes
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" /DAppVersion=0.1.6 windows\installer\clawdy.iss
# -> windows\installer\Output\Clawdy-Setup-0.1.6.exe
```

CI (`.github/workflows/windows.yml`) checks formatting and lints, runs the tests and builds the release
binaries and the installer on pushes to `main`, `v*` tags and pull requests; a `v*` tag (which must match
the workspace version) publishes a GitHub Release. Code signing is not set up yet (a SignPath Foundation
application is planned; a comment marks where the step goes).

Clean Windows: the C runtime is linked statically (`windows/.cargo/config.toml`, `+crt-static`), so
both executables import only Windows system DLLs (kernel32, user32, gdi32, ole32, oleaut32,
advapi32, shell32, dwmapi, wtsapi32, winhttp, bcrypt, ntdll, bcryptprimitives, api-ms-win-core-synch)
and need no Visual C++
Redistributable. Desktop notifications are read through the system `winsqlite3.dll`, loaded at run
time; without it that one feature is off. Python is used only by the dev tools in `tools/`.

Useful flags: `--log <file>` (release builds have no console), `--side left|right` (overrides the saved
setting), `--focus-test <host> [pid]`, `--install-hooks` / `--uninstall-hooks [--settings <path>]`,
`CLAWDY_LANG=uk|en`. Debug builds only: `CLAWDY_DEBUG_HOME_AT_ICONS=1` puts the pet's home next to the
taskbar icons, so opening a new app shows the knock (PROTOCOL §5.4) live.

Settings: `%APPDATA%\Clawdy\settings.json` (`side`, `language`, `theme`); autostart is the `Clawdy` value in
`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.

## Task for the next Windows session (written on the Mac, 2026-12-18)

The macOS work changed a lot of shared code and some Windows code. Nothing of it has run on
Windows yet: it was checked on the Mac with `cargo clippy --target x86_64-pc-windows-msvc
--all-targets --locked -D warnings` and the `core` tests only. On the PC, in this order:

1. Build and test: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
   `cargo test` in `windows/` and in `core/`. Fix what fails on Windows itself.
2. Go through every unchecked item of the list below (it grew during the Mac work: interrupted
   turns, universal setups, the shared contact shadow, release reading, …) on the real taskbar.
3. **Decide and implement with the user (their decision on the Mac, 2026-12-18):** Claude Desktop
   chats should wait **like a console session**, until the chat's next message, also when Claude
   Desktop is in front (macOS does this now, PROTOCOL §6). Windows sees chats only through
   toasts, at the end of a reply, so it cannot see the next message: if it simply stops
   clearing them when Claude Desktop comes to the front (`WM_APP_DESKTOP_SEEN` →
   `clear_host("desktop-chat")` in `main.rs`), a chat already answered would keep waiting until
   Claude Desktop quits. Options to try with the user: keep the clearing (today), clear only
   the chat whose title is in Claude Desktop's window title when it comes to the front, or a
   later toast of the same chat. Then update PROTOCOL §6 and both READMEs (they say "Opening
   Claude Desktop clears them").
4. Then a Windows release only when the user asks (no new versions were made on the Mac).

Summary of what changed for Windows (details in the items below and in `git log`):
- `core::sessions`: the helper's `transcript` (interrupted turns go idle, `InterruptWatch` in
  `tick`), `term` fields kept per session, a running tool keeps a session working past 10 min
  while its process lives, `transcript_allowed` accepts any Claude `projects` folder.
- `core::hooks_install`: `settings_paths` (`CLAUDE_CONFIG_DIR`), `ensure_file` (adds, keeps another
  copy's, re-points a moved helper); `main.rs::ensure_hooks` uses them at the start, on Claude's
  start and every 10 min.
- `core::procs`: Claude Code / Claude Desktop / VS Code-like matching; the Windows helper and
  `focus.rs` use it (per-user `AnthropicClaude` install, Cursor/Windsurf/VSCodium/Insiders);
  `desktop_toasts.rs` also reads `com.squirrel.AnthropicClaude.*` toasts.
- `core::anim`: `Player::moved`, `contact_shadow`, `darker`; `core::release` (from `update.rs`).
- The Windows helper now depends on `clawdy-core` (still < 20 ms? measure).

## To check on the Windows PC (changes made on the Mac, 2026-12-17)

The macOS work moved shared code into `core/` and changed it. These were checked on the Mac only
(`cargo check`/`clippy --target x86_64-pc-windows-msvc`, `core` tests); nothing has run on Windows
yet. Before the next Windows release, on the PC:

- [ ] `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` in `windows/`,
      and `cargo test -p clawdy-core` (the moved modules' tests); CI runs the same (new `core/` steps
      in `.github/workflows/windows.yml`).
- [ ] Release build still embeds the icon, version info and manifest: `build.rs` now embeds them
      only when the host is Windows (`cfg!(windows)`). Check Explorer → Properties → Details of
      `clawdy.exe` and `clawdy-hook.exe`, and that the pet still sits in the taskbar (manifest).
- [ ] Language "Automatic" still picks Ukrainian on a Ukrainian Windows (the system call moved to
      `system_is_ukrainian` in `main.rs`; `Language` now lives in `core::i18n`, re-exported by
      `settings`). Settings save and load as before.
- [ ] Hooks: `--install-hooks` / `--uninstall-hooks` and the installer still merge and remove ours
      in `%USERPROFILE%\.claude\settings.json` (`hooks_install` moved to `core`; the settings path now
      picks `USERPROFILE` on Windows and `HOME` elsewhere).
- [ ] Knock and size unchanged: `pet_size`, `pet_top`, `knock_dir` and `Span` moved to
      `core/src/fit.rs` as they were. A new taskbar icon still knocks the pet; small and side
      taskbars still get the compact pet.
- [ ] **Changed behaviour in `core::anim`**: a pause is now "the current frame is more than 2 s
      overdue", not "more than 2 s since the last tick". Lock the screen or sleep the PC for a
      minute: the animation must resume without freezing or fast-forwarding.
- [ ] **Improvement to try**: `Player::next_due(&atlas)` says when the frame changes next. On the
      Mac, sleeping until then (one-shot timer) instead of ticking every 25 ms cut CPU from 0.57 % to
      0.03 % asleep and from 1.1 % to 0.4 % typing (with cached frame images). On Windows: replace
      the 25 ms `SetTimer` with a timer to `next_due`, tick at once on every event (hook message,
      state or bounds change, click, bubble); compare CPU in Task Manager before and after.
- [ ] The same idea for drawing: cache frame bitmaps per (clip, frame, mirrored) and only move the
      window while walking, instead of redrawing the surface on every step.
- [ ] **Moved to `core::anim`** (2026-12-18): `darker` and the contact shadow under the second
      pet's feet (`contact_shadow`); `main.rs` calls it instead of its own loop. On a side
      taskbar in the needs-permission scene, the shadow on the pet's head under the guest's
      feet must look as before.
- [ ] **Moved to `core::release`** (2026-12-18): reading the latest release (version compare,
      the `Clawdy-Setup-X.Y.Z.exe` asset, URL and SHA-256 checks); `update.rs` keeps WinHTTP,
      BCrypt and the installer. Run `cargo test -- --ignored update_check download` and do one
      real update from an older installed build.
- [ ] `core::anim::WIDEST` (widest clip, 112/84 cells) is new, with a test against the atlases.
      On the Mac a place is offered only when its zone fits it (the user's rule: no place without
      room for every animation); consider the same for the Windows taskbar zones.
- [ ] **Interrupted turns** (2026-12-18, PROTOCOL §1/§2): no hook runs when the user interrupts
      Claude (Esc, a rejected tool call), so the pet kept typing for up to 10 min. The helper now
      sends `transcript` (`transcript_path`); `core::sessions::InterruptWatch` looks every 2 s
      at the transcripts of working sessions (only when changed, the last 16 KB, only under
      `.claude\projects`, `.jsonl`) and makes an interrupted one idle; `main.rs` calls it in
      `tick`, `desktop_toasts.rs` sets the new field to `None`. Check on Windows: start a turn
      in a terminal, press Esc, the pet stops typing within ~2 s and goes idle (no reminders);
      the helper still takes < 20 ms.
- [ ] **Universal setups** (2026-12-18, audit): hooks are kept by `ensure_hooks` at the start,
      when Claude starts and every 10 min, in `~\.claude` and `$CLAUDE_CONFIG_DIR` too
      (`core::hooks_install::ensure_file`: re-points hooks whose helper was moved); Claude
      Desktop is also the per-user install (`AnthropicClaude\app-…`, toasts
      `com.squirrel.AnthropicClaude.*`), not only the Store package; Cursor, Windsurf, VSCodium
      and Insiders count as VS Code (helper host and focus). Check on Windows: a fresh install
      with Claude Code installed later gets hooks within 10 min; a set `CLAUDE_CONFIG_DIR`
      gets them too; a per-user Claude Desktop is found (toasts, focus, `desktop-code`).
      Not covered: Claude Code from an old npm release under `node.exe` (its command line is
      not read on Windows); Git Bash/mintty and other ConPTY hosts: does a click focus them?
- [ ] **Shared code changed on 2026-12-19** (a review of everything written on the Macs; `core`
      tests cover each, none has run on Windows):
      - `--install-hooks` / `--uninstall-hooks` without `--settings` now go through every
        settings file the app keeps hooks in (`core::hooks_install::apply_everywhere`):
        `~\.claude` and `%CLAUDE_CONFIG_DIR%`. Before, the uninstaller left the hooks of a moved
        Claude folder behind, pointing at a deleted helper. Check: set `CLAUDE_CONFIG_DIR` as a
        user variable, install, see our hooks in both files, uninstall, see them gone from both.
      - `ensure_file` stops at once when `settings.json` exists but cannot be read or is not
        valid JSON at that moment (`apply_to_file` already refused to write then; a file that
        became readable between the two reads had its hooks pointed at this copy).
      - One interruption marker stops one turn (`InterruptWatch` remembers the marker's `uuid`
        per session). Check: press Esc in a turn, type a new prompt at once: the pet must type,
        not go idle; `/compact` after an interrupted turn must show compacting.
      - A session that asks for a permission is watched too. Check: reject a tool call at the
        permission prompt: the pet must stop the needs-permission scene and go idle within ~2 s,
        with no reminders at 5/10/20/35 min.

- [ ] **Both apps behave the same** (the owner's decisions of 2026-12-21, PROTOCOL §2, §5.3–§5.5;
      written on the Mac, type-checked for Windows, never run there). Check each on the PC:
      - *Not seen* (`App::unseen`, `SHQueryUserNotificationState` asked once a second:
        `QUNS_BUSY` or `QUNS_RUNNING_D3D_FULL_SCREEN`): with a session waiting, keep a video in
        full screen on the main monitor from minute 4 to minute 7. No reminder at 5 min; one
        wave with its bubble within a second of leaving full screen; the 10 min one on time.
        Then a full-screen app on a second monitor, the main taskbar in view: reminders must
        come on time (if they wait, the foreground window's monitor must be asked too).
      - *No "Error" bubble while away*: no input for over 5 min, then a `StopFailure`: the
        `error` clip, no bubble, "error" in the list. With input: the bubble for 8 s.
      - *Beanie*: New Year theme, a session working for over 6 min, then ended: no fall at
        once; the first 3–6 min later.
      - *Bubble kept on the screen* (`bubble.rs` `origin`, the tail moves along the body): pet
        on the left with centred icons, a long bubble: all of it on the screen, the tail's tip
        over the pet; while the pet walks the tail follows and the body stays. On the right
        and beside a vertical taskbar it looks as before. Repeat at 150 % and 200 %.
      - *Snow after a pause*: lock for a minute, unlock: the flakes go on from where they
        were. And measure the snow's step: the code steps at the first 25 ms tick after 60 ms,
        the Mac every 60 ms exactly; if Windows really steps every 62 or 75 ms, say so.
      - *Lock*: the list open, Win+L, unlock: the list is gone; the same with the menu.
      - *Helper*: `"tmux"` is in the message (null outside tmux); Claude Code from an old npm
        release under `node.exe` gets its `claude_pid` (`NtQueryInformationProcess`, class 60,
        on a handle with `PROCESS_QUERY_LIMITED_INFORMATION`); the helper still takes < 20 ms
        with a `node.exe` ancestor; the release build links (`ntdll` through `windows-sys`
        `Wdk_System_Threading`) and starts on Windows 10 and 11.
      - *Hooks*: after the app starts, `settings.json` has 14 Clawdy hooks (`PostCompact` is
        new; an older install's 13 are written again). `/compact` at the prompt of a session
        that is not waiting: "compacting" while it runs, then idle, not typing on.
      - Not done, the owner's open decision: Claude Desktop chats as on macOS (not cleared
        when the window comes to the front). Windows only sees the toasts, so it cannot know
        the user answered a chat; it needs the window read through UI Automation first.

Answered from the Mac on 2026-12-19, no PC needed: the Windows CI run on `d20ad21` is green (fmt,
clippy, tests, release build, installer); the release binaries carry the same icons, version info
and manifest as v0.1.6; the old and the new `Player` gave the same frame, position and mirroring
in over 60 million compared ticks (ticks 15–2000 ms apart and stalls over 4.5 s), and differ only
after a stall of 2–4.5 s, when a frame can show up to a second earlier (the changed pause rule
above); the contact shadow is the same in 512,000 frames.

## Architecture

The platform-free logic lives in the shared crate `core/` (`clawdy-core`, also used by the macOS
app): `anim`, `scenes`, `behavior`, `sessions`, `fit`, `hooks_install`, `i18n`, `procs` and
`release`. The rest is in `windows/clawdy`.
Check from a Mac: `cargo check --target x86_64-pc-windows-msvc --all-targets` in `windows/`
(resources are embedded only when building on Windows).

Windows modules (`windows/clawdy/src/`):

| Module | Responsibility |
|---|---|
| `main` | Windows, message loop, the pet window (a child of `Shell_TrayWnd`, fallback: top-most popup; per-pixel alpha via `UpdateLayeredWindow`), layout and size choice, menu commands, the second pet's window; reads the system language for `core::i18n` |
| `taskbar` | Find `Shell_TrayWnd`, read the buttons with UI Automation, compute the free zones and the icon list |
| `ipc` | Named pipe server `\\.\pipe\clawdy-<USERNAME>` (one thread per client) |
| `desktop_toasts` | Claude Desktop chat notifications from the Windows notification database (PROTOCOL §6) |
| `procs` | Is Claude running (any `claude.exe`), which processes exist (polled every 3 s) |
| `bubble`, `popup`, `menu` | The speech bubble, the waiting list and the right-click menu (own windows, system light/dark theme) |
| `focus` | Bring a session's existing window or terminal tab to the front |
| `gfx` | GDI helpers: DIB surfaces, rounded shapes, text |
| `settings` | Saved settings and autostart |
| `update` | Updates from GitHub Releases (PROTOCOL §7): the download and the install (the release reading is `core::release`) |
| `clawdy-hook` (crate) | The hook helper: reads the hook JSON, sends one line to the pipe, always exits 0 |

Shared modules (`core/src/`, no OS calls):

| Module | Responsibility |
|---|---|
| `anim` | The sprite atlases (default/New Year × full/compact) and the clip player (transitions, knocked, scripted scenes) |
| `scenes` | Scripted scenes on a vertical taskbar: hops, the higher done jump, the second pet coming down the icons |
| `behavior` | The mascot's base state and the reminder ladder (PROTOCOL §5.1–5.3) |
| `sessions` | Session model (PROTOCOL §4); noticing an interrupted turn in the end of a transcript |
| `fit` | The pet's size and its top within the bar, and the knock rule (PROTOCOL §5.4): `pet_size`, `pet_top`, `knock_dir` |
| `hooks_install` | Merge/remove our hooks in `~/.claude/settings.json` |
| `i18n` | UI strings from `shared/i18n/*.json`, compiled in |
| `procs` | Telling Claude Code, Claude Desktop and VS Code-like editors by the executable's path (on Windows: the hook helper, `focus`, `main`) |
| `release` | Reading GitHub's latest release: version, this platform's asset, its size and SHA-256 (PROTOCOL §7) |

## Taskbar layout facts (Windows 11, verified 2026-12-16)

UI Automation tree under `Shell_TrayWnd` (36 elements, ~48 ms from PowerShell, much less natively):

| Element | ClassName | AutomationId |
|---|---|---|
| Start | `ToggleButton` | `StartButton` |
| App buttons | `Taskbar.TaskListButtonAutomationPeer` | `Appid: …` |
| Widgets / Search / Task View | buttons (present only when enabled) | to be verified |
| Tray area | pane `TrayNotifyWnd`; buttons `SystemTray.NormalButton`, `SystemTray.AccentButton`, `SystemTray.OmniButton*`, `SystemTray.ShowDesktopButton` | `SystemTrayIcon`, `NotifyItemIcon` |
| Ignore | `Taskbar.TaskbarFrameAutomationPeer`, `ReBarWindow32`, `MSTaskSwWClass` (legacy, wrong bounds) | |

While Explorer's right-click menu on the taskbar is open (and while Explorer starts) the tree has
**no buttons at all** (seen 2026-12-17: 33 buttons, then 0, then 33 again). A read without the tray
or without any other button is not a layout: the app keeps the last one.

Free zones = the gaps between the bounding boxes of all **buttons**, inside the taskbar rect:
- **Right zone** = from the right edge of the last non-tray button to the left edge of the first tray button.
- **Left zone** = from the taskbar's left edge (or the right edge of a left-side button such as Widgets)
  to the first button of the centered group. Only when `TaskbarAl` ≠ 0.
- A zone narrower than 24 px is no room. The pet uses the side the user picked; with no room there,
  the other side; it hides only when neither has room (so its menu stays reachable while it can).

`HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarAl`: 0 = left, 1 or missing = center.

### Taskbar position and size (verified 2026-12-16, build 26300)
Windows 11 lets the user dock the taskbar to any edge and pick a smaller size (Settings →
Personalization → Taskbar → Taskbar behaviors). Settings stores them in the same `Advanced` key:
`TaskbarLocation` (0 left, 1 top, 2 right, 3 bottom) and `TaskbarSize` (0 default, 1 small; small
has no effect on a vertical taskbar). Writing them and broadcasting `WM_SETTINGCHANGE`
("TraySettings") applies them live, which is how the test matrix switches them.

| Position | `Shell_TrayWnd` on 2560×1440 at 100 % | Notes |
|---|---|---|
| bottom / small | 0,1392 – 2560,1440 / 0,1408 – 2560,1440 | 48 / 32 px high |
| top / small | 0,0 – 2560,48 / 0,0 – 2560,32 | |
| left | 0,0 – 48,1440 | icons stacked and centred along y (Start at y 304), tray at the bottom from y 1236 |
| right | 2512,0 – 2560,1440 | same layout as left |

The app reads the edge from the taskbar rect against its monitor (`Edge::of`) and computes the zones
along the taskbar's axis (x or y). On a vertical taskbar the "left/right of the icons" setting means
above/below them (the menu says so). `pet_size` picks the full (52×38) or compact (39×28) atlas and the
integer scale from the taskbar's thickness (PROTOCOL §5.4): full on the default 48-px horizontal bar,
compact on the 32-px small one and on 48-px side bars; at 150 % full ×2 on 72 px. On a vertical taskbar
the frame is centred across the bar, stands at the bottom of its zone, faces the desktop and moves by
scripted hops (`scenes.rs`); `Player.x` is then the frame's top along y. Bubbles, the list and the
menu open away from the taskbar (above, below or beside it). The list and the menu are kept on
the screen (`popup::place`, `menu.rs`). The bubble is not: it is centred on the pet, tail at the
pet, with no clamp to the screen's edges (`bubble::origin`).

The UIA probe also returns every taskbar button's span along the taskbar (`Layout::icons`, tray
excluded). They give the path of the second pet in the needs-permission scene on a vertical
taskbar: it is drawn in a second layered child window of the taskbar with `WS_EX_TRANSPARENT`
(clicks go through to the icons), moved with `SetWindowPos` each beat and destroyed after the scene.

Knocked away: when a new layout arrives the pet keeps its screen position (its x inside the new zone
is recomputed). If the taskbar has more buttons than before and the zone shrank from one end only, by
up to four frame lengths, past a quarter of the pet's frame, the pet is hit (`knock_dir`) and plays
`knocked` away from the icon (Widgets or the tray growing never knock). Explorer
first reports one big zone while the taskbar moves to another edge: such a re-layout changes both
ends and never knocks. Verified live (2026-12-16): a new window's icon appeared next to the typing
pet and knocked it away within one layout poll (≤ 1.5 s).

Auto-hide: `SHAppBarMessage(ABM_SETSTATE, ABS_AUTOHIDE)` is accepted, but in automated tests the taskbar
never slid away (synthetic mouse moves do not trigger it): verify by hand.

Re-layout triggers: `TaskbarCreated` (Explorer restart, re-embed), `WM_SETTINGCHANGE`, `WM_DISPLAYCHANGE`,
`WM_DPICHANGED`, taskbar button changes (polled every 1.5 s; UIA structure-changed events would be quicker).

## PoC 1 result (2026-12-16)
- The pet window embeds as a child of `Shell_TrayWnd` (`GetParent` confirms) and draws with per-pixel
  alpha: no fallback needed on Windows 11 (build 26300).
- Zones on a 2560 px taskbar with centered icons: left 6..768, right 1793..2296; both sides render correctly.
- Walking animation and click → message to the controller work.
- Debug build: 16 MB working set, ~0.27 s CPU in the first 10 s (includes start-up).
- Not tested yet: Explorer restart (re-embed), auto-hide taskbar, full-screen apps, DPI change, left-aligned icons.

## PoC 2–3 results (2026-12-16)
- Hook helper → named pipe → session store → mascot state: Idle → Working (typing) → Waiting
  (wave + bubble at the reminder, then walking) → back home. Helper run time 3–9 ms incl. process start.
- `--install-hooks` on a copy of a real `settings.json`: the user's 3 hooks kept, Clawdy's hooks added (13
  then; 14 with `PostCompact` since 2026-12-21),
  re-install idempotent, uninstall restores the original byte-for-byte as JSON, backup written.
- Bubble (layered top-most window, GDI text with alpha restored inside the shape) and the waiting
  list (DWM rounded corners, dark/light from `SystemUsesLightTheme`) render correctly; uk strings OK.
- Focus: `--focus-test cli <pid>` selects the right Windows Terminal tab (verified with 3 sessions)
  and `--focus-test desktop-code` activates Claude Desktop.

### How focusing a CLI session works
1. `clawdy.exe --console-of <claude_pid>` (child process): `AttachConsole` → `GetConsoleWindow`
   (a `PseudoConsoleWindow` under Windows Terminal) → `GetAncestor(GA_ROOTOWNER)` = the hosting WT
   window, plus `GetConsoleTitleW` = the tab title.
2. Bring that window to the front, then UIA: `TabItem` whose name matches the title (ignoring the
   leading status glyph like ✳ / ◐) → `SelectionItemPattern.Select()`.

### Popup focus note
The pet is a child of Explorer's taskbar, so a click on it activates Explorer first; the popup keeps
focus during its first 400 ms (re-activates itself) and closes on deactivation after that.
Synthetic `PostMessage` clicks do not grant foreground rights, so test the popup with real clicks.

## Embedding
`SetParent(pet, Shell_TrayWnd)` with `WS_CHILD` and `WS_EX_LAYERED`. Layered child windows need the
Windows 8+ `supportedOS` entry in the app manifest (embedded by `build.rs`). If embedding fails, the
pet becomes a `WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` popup at the same screen position.

## Updates (PROTOCOL §7)
`update.rs`: WinHTTP GET `api.github.com/repos/byun1u/clawdy/releases/latest` (system proxy, 10–30 s
timeouts, user agent `Clawdy/<version>`), `serde_json` for the answer; a 404 (no release yet) is "up to
date". The asset `Clawdy-Setup-X.Y.Z.exe` is downloaded to `%TEMP%` (redirect to GitHub's file host
followed), its size and the `sha256:` digest GitHub publishes for release assets are checked with
BCrypt, then it runs with `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LAUNCH=1 /MERGETASKS=[!]autostart`:
the installer stops the app (`taskkill`), keeps the autostart value as the user has it, merges the
hooks and starts the new version (`[Run]` entry with `Check: LaunchAfterUpdate`). Development builds
(run from `target\`) check on demand but never install. CI fails a `v*` tag that differs from the
workspace version, otherwise the new build would keep finding itself older than the release.
Verified 2026-12-16: real requests to GitHub (`cargo test -- --ignored`), the silent install path
(app restarted by the installer, autostart on and off kept, hooks not duplicated), and the menu
check ("Clawdy is up to date"). An end-to-end update needs two published releases.
