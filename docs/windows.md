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
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" /DAppVersion=0.2.0 windows\installer\clawdy.iss
# -> windows\installer\Output\Clawdy-Setup-0.2.0.exe
```

CI (`.github/workflows/windows.yml`) checks formatting and lints, runs the tests and builds the release
binaries and the installer on pushes to `main`, `v*` tags and pull requests; a `v*` tag (which must match
the workspace version) publishes a GitHub Release. A push to a
`release/**` branch builds the same files without publishing them. The files are not signed: SignPath
Foundation refused (2026-12-22: the project has to be popular first) and a self-signed certificate
changes nothing for SmartScreen, so the README tells users about "More info → Run anyway".

Clean Windows: the C runtime is linked statically (`windows/.cargo/config.toml`, `+crt-static`), so
both executables import only Windows system DLLs (kernel32, user32, gdi32, ole32, oleaut32,
advapi32, shell32, dwmapi, wtsapi32, winhttp, bcrypt, ntdll, bcryptprimitives, api-ms-win-core-synch)
and need no Visual C++
Redistributable. Desktop notifications are read through the system `winsqlite3.dll`, loaded at run
time; without it that one feature is off. Python is used only by the dev tools in `tools/`.

Useful flags: `--log <file>` (release builds have no console), `--side left|right` (overrides the saved
setting), `--focus-test <host> [pid]`, `--install-hooks` / `--uninstall-hooks [--settings <path>]`,
`CLAWDY_LANG=uk|en`. Debug builds only: `CLAWDY_DEBUG_HOME_AT_ICONS=1` puts the pet's home next to the
taskbar icons, so opening a new app shows the knock (PROTOCOL §5.4) live;
`CLAWDY_DEBUG_NO_EMBED=1` keeps the pet's window out of the taskbar, to try the top-most window
that stands in for it (Embedding, below).

Settings: `%APPDATA%\Clawdy\settings.json` (`side`, `language`, `theme`); autostart is the `Clawdy` value in
`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.

## Checked on the Windows PC (2026-12-21)

The first run on Windows of everything written on the Macs (`315cc3d` and the fixes listed
below): Windows 11 Pro build 26300, two monitors (2560×1440 main and 1920×1080, 100 %), Claude
Code 2.1.353. The lists further down are the Mac's; what this run covered is said here.

**How it was run.** The release build from `target\release` (not an installed copy: it keeps no
hooks and never updates), started with `USERNAME=clawdytest` so it listens on a pipe of its own
and real sessions do not mix in, and with `--log`. Events came through the real helper (the
hook's JSON on stdin, the same `USERNAME`) or were written to the pipe with a `ts` in the past: a
session that "has waited 4 min 55 s" gets its 5 min reminder 5 s later. The user's own
`settings.json` files were not touched: hooks were installed into copies (`USERPROFILE` and
`CLAUDE_CONFIG_DIR` pointed at a test folder for that run).

| What | Result |
|---|---|
| Build | `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`: green in `windows/` (25 tests at the end of the day, and the 2 network tests of the updater with `--ignored`) and in `core/` (90). CI is green on `315cc3d`. The macOS app is checked from the PC too: `rustup target add aarch64-apple-darwin`, then `cargo clippy --target aarch64-apple-darwin --all-targets` in `macos/` |
| Release binaries | Product name, version and description are in both; the pet is embedded in the taskbar (the manifest works); New Year theme and snow are drawn. `clawdy-hook.exe` is 270 KB (0.1.6: 266 KB) |
| Helper | 8.2 ms median, 8.5 ms at the 90th percentile, process start included, with the app listening (7.8 and 8.1 ms after the day's changes to it, the same as the 0.1.6 helper measured beside it; 283 KB); under a `node.exe` parent (its command line read) the same time as the 0.1.6 helper; prints nothing, exit code 0 |
| Hooks | A copy of a real `settings.json` with the 13 hooks of 0.1.6, and a moved Claude folder whose file has a byte order mark and CRLF: both get 14 hooks (`PostCompact`), the user's own hooks stay, a second install gives the same bytes, uninstall removes ours from both, a backup is written, no temporary file is left |
| Interrupted turn | Typing 56 ms after `UserPromptSubmit`; idle 0.3–1.3 s after the marker is written. The next prompt keeps typing while the old marker is still the newest entry. A rejected permission request → idle. `/compact` at the prompt: `Compacting`, then idle on `PostCompact` |
| Away | No input for 7 min, then `StopFailure`: the clip, no bubble. The first input after it: the return greeting 50 ms later. With the user there: the "Error" bubble |
| Reminder | The 5 min one came 13 ms after it was due |
| Not seen | A window over the whole **main** monitor: Windows says `QUNS_BUSY`, the reminder waited and played within a second of the window closing. The same on the **second** monitor: Windows says `QUNS_ACCEPTS_NOTIFICATIONS` and the reminder came on time (33 ms). So the worry about a second monitor did not show here; the app now also asks that the window in front covers the main monitor (below) |
| Dead processes | A session whose process exited is dropped 1.6 s later. `PreToolUse` 11 min ago in a live process: typing; `PostToolUse` 10.5 min ago: not working |
| Bubble at the screen's edge | Pet on the left with centred icons: the body is held at the edge, the tail is over the pet and follows it as it walks; gone after 8 s. At 100 % only |
| Timer and snow | The 25 ms timer ticks every 31.8 ms here (16–48 ms). The snow's step was 65.5 ms on average; it is 60.0 ms now (below) |
| CPU and memory | With the New Year snow: 1.0 % of one core idle, 1.1 % typing; 21 MB working set (4.6 MB private). Found later that day: the snow and the tick are 0.1 % of it, the rest was the taskbar read every 1.5 s; 0.2–0.4 % after that was changed ("Checked later that evening" below). The `next_due` idea would now save under 0.1 % |

**Fixed on the PC that day** (found by a review of the Mac work; each has a test):
- A session whose Claude died in the middle of a tool was kept "working" for good when Windows
  gave its process number to another program (the 10 min rule does not apply to a running
  tool): `procs::Snapshot::pids` now holds only `claude.exe` and `node.exe`. Checked live: a
  session with the pid of `explorer.exe` and a tool running is dropped in 2.9 s.
- Claude Code under `node.exe` did not count as "Claude running", so the pet slept between its
  turns: a followed session's live process counts now (`Store::has_process`).
- "Not seen" also asks that the window in front covers the main monitor
  (`foreground_rect`, `covers` in `main.rs`): Presentation Settings alone, or a full-screen app
  Windows reports from another monitor, leave the taskbar in view. A bubble that is showing is
  hidden while the pet is not seen, as on macOS.
- A `settings.json` with a byte order mark was "not valid JSON" and silently never got the
  hooks. The temporary file has the process id in its name and is removed when the rename fails;
  one `ensure_hooks` pass runs at a time.
- An interruption marker older than the turn (a session resumed, or Clawdy started anew) could
  stop the new turn before Claude Code wrote the prompt: a marker more than 10 s older than the
  turn is ignored (PROTOCOL §1).
- A transcript on a network path (`\\server\…`, `\\wsl$\…`) is not read: the check runs on the
  UI thread and a server that does not answer would freeze the pet. Still on the UI thread: a
  transcript on a mapped network drive (`H:\…`).
- The snow's next step is due 60 ms after the last one was due, not after the tick that made it
  (`snow_step`).
- The bubble held at the screen's edge is drawn again without measuring its text again;
  `popup::close` no longer panics when it comes while the list is being changed.

**Still to check by hand** (they need the user or another setup):
- Win+L with the list or the menu open (both must be gone after unlock), and the snow after it.
- Esc in a real Claude Code turn, and a rejected tool call: the marker's format was read from
  real transcripts and the path through the helper works, but the real timing of Claude Code's
  writes was not watched. For that the hooks must point at the new helper (an installed build).
- The bubble at 150 % and 200 %, and beside a vertical taskbar; the contact shadow on a side
  taskbar; the beanie 3–6 min after the pet became idle.
- One real update from an older installed build.
- A per-user Claude Desktop install, Claude Code from an old npm release, Git Bash/mintty focus,
  language "Automatic" on a Ukrainian Windows (this PC's is English). (Not Windows 10: the
  installer asks for Windows 11.)

The owner's open decisions are unchanged: Claude Desktop chats (item 3 below), the widest-clip
rule for the sides, and the timer.

### The pet that did not show (found the same day)

The owner's report: the installed 0.1.6 "does not start". What was found on the PC:

- The app did start. Its process ran, the pipe listened, and the pet window existed, but as a
  top-most window of its own **under** the taskbar: nothing to see. It was not a child of
  `Shell_TrayWnd`.
- Cause: started from the **Start menu** (Win, type the name, Enter), `SetParent(pet,
  Shell_TrayWnd)` fails with error 87. Reproduced 3 times out of 3 with the installed 0.1.6;
  never in 14 starts from a shell, from Explorer or through the shell's own `ShellExecute`. The
  app tried once, and its stand-in window was put on top once: Windows puts the taskbar over
  it the next time the taskbar is used.
- Why `SetParent` fails (measured with `GetWindowBand`, and with `SetParent` from a separate
  process): while the Start menu is open Windows keeps the taskbar in a layer of windows above
  the ordinary ones (band 6; ordinarily 1). There it takes no child from any process, a walk
  through the top-level windows (`EnumWindows`, `GetWindow`) does not find it, and no window of
  ours can lie over it. Two cases after the app was started from the Start menu:
  - a window was in front before the Start menu opened (the Win key pressed in a terminal):
    the taskbar is back in band 1 as the Start menu closes, within a second;
  - the taskbar itself was in front (a click on it, on the Start button, on the pet): it
    stays in band 6, with `ApplicationManager_DesktopShellWindow` in front, for minutes, until
    the user's next real click anywhere. Putting the desktop or a window of the app in front
    from code does not end it (tried: `SetForegroundWindow` on the desktop and on a plain, a
    tool and an app window of the app's own; another process's new window in front neither).
- Why it had not shown before: with autostart the app is not started from the Start menu. The
  owner had turned autostart off in the pet's menu, so the app was started by hand.
- Fix (`Pet::keep_in_view`, `embed`, `below`, `among_ordinary_windows` in `main.rs`): a window
  the taskbar did not take asks again with a new window: at once when the taskbar is back
  among the ordinary windows (looked for every second) or another window comes to the front,
  and otherwise after 1 s, then 2, 4… up to a minute, for as long as it runs. Until then the
  stand-in stays in view where it can: raised when the taskbar is above it, hidden while a
  full-screen app covers the taskbar. The error code is logged once.
- What is left: in the second case above the pet is out of sight until the user's next click
  anywhere (nothing of an ordinary app can show over the taskbar then); it is in the taskbar
  0.3 s after that click.
- Checked live with the fixed build: 7 starts from the Start menu with a window in front
  before, each "error 87", then "the taskbar took the pet window now" within a second; the
  second case was reproduced 7 times, and with the final build the pet was in the taskbar
  340 ms after a click on the desktop (measured once). With `CLAWDY_DEBUG_NO_EMBED=1` (debug builds: the taskbar never takes the window) the
  stand-in stayed above the taskbar in 100 samples over 4 s, opened the list and the menu,
  hid under a full-screen window and came back.

**The interface, clicked through that day** (the release build, real mouse input, 100 %, dark
and light): the list (empty; with waiting, needs-approval and error rows; a second click and a
click elsewhere close it; a row click brought the session's Windows Terminal tab forward),
the bubble (a click on it opens the list), the menu and its three submenus in both languages,
position left and right (the list and the bubble held at the screen's edge on the left), the
three themes, autostart on and off (the `Run` value written and removed), "Check for updates"
("Clawdy is up to date"), Quit, a second copy ("already running", exit 0), left-aligned icons
(`TaskbarAl` 0: the zone grows, "Left of the icons" greyed out), a light taskbar (darker snow,
light menu and list).

**Fixed after a review of the whole code that day** (three independent reviews; each fix has
a test where it is logic):
- The reminder ladder went back to an older wait when the newest one went away (Esc in the
  newer session) and played that one's reminders again at once (PROTOCOL §5.3).
- A bubble stayed on the screen for good when the pet's window went away while it showed
  (Explorer restarting, no room on the taskbar).
- An automatic update whose download failed was tried again a day later, not in 15 min.
- Deadlines counted on the wall clock (transcripts, hooks, updates, the taskbar retry) waited
  for as long as the clock had been set back; `due` in `main.rs`.
- `installed_copy` took any path with `\target\` in it for a development build (a user named
  "target"): now only a `target` folder of a Cargo workspace.
- The theme switch (`WM_SETTINGCHANGE`, a sent message) could be skipped when it came in the
  middle of a call that held the app: it is posted to the controller now.
- Claude Desktop chat tracking gave up for good when the notification database was busy at
  the start (the app starts with Windows): it asks again every 30 s.
- The helper: the event's time is read first (two hooks a few ms apart keep their order), a
  panic exits with 0, and 500 ms is the most a run can take, as on macOS.
- `settings.json` is on the disk before it is renamed into place; on macOS it keeps its access
  rights. One `ensure_hooks` pass is freed also when it panics.
- A `claude_pid` too big for a process id is none (it wrapped to another id); a chat's title is
  not written to the log; a host without a name reads as a terminal; the return greeting does
  not count one chat ("1 chats"); the second pet's window is made anew once the taskbar takes
  the pet's.
- CI lints `core/` too (it is not a member of either workspace).

**Known, not changed** (each needs the owner or more than a fix):
- A permission prompt replaced by typing while two tools **of the main agent** run at once and
  one of them asks: Claude Code gives `PermissionRequest` no `tool_use_id`, so the other
  tool's end cannot be told from the answer. (For subagents this is fixed, below.)
  **Changed on 2026-12-22** (the owner's decision): the helpers send a hash of the tool's name
  and input (`tool`), the same for a call's `PreToolUse`, its `PermissionRequest` and its
  `PostToolUse`. To check on the PC: the list at the end of "To check on the Windows PC".
- A session that goes on without a prompt (a background task wakes Claude) and stops again:
  by the hooks reference `UserPromptSubmit` "also fires on turns Claude Code starts on its
  own", so the session works and then waits anew, as after a typed prompt. Not watched live;
  if some Claude Code version sends no `UserPromptSubmit` there, the tool events of that
  stretch are ignored (the session is `waiting`) and the old wait time stays.
- A client that opens the pipe and never writes holds one of the 16 reader threads for good
  (only a process of the same user can).
- The installer is checked by size and SHA-256, then started by its path: another process of
  the user could change the file in between. The app quits as soon as the installer starts;
  if the installer then fails, the app is gone until the next sign-in.
- A `v*` tag now publishes the macOS files too (`macos.yml` has a release job), while the
  README says the macOS app is in testing with no release yet: the owner's call before the
  next tag. **Decided on 2026-12-22**: 0.2.0 is for both systems. (The two release jobs no longer run at the same time: one `concurrency` group.)
- A lock: the brain does not run while the screen is locked, so a return after Win+L is not
  greeted as a return, and updates wait (PROTOCOL §5.3 says only "everything paused").
  **Changed on 2026-12-22** (the owner's decision): a lock is an absence, the unlock is
  greeted as a return when something waits (`Brain::locked`). Updates still wait.
- With many taskbar icons and a big scale the chosen side can be narrower than the widest
  scene: at 200 % here the right zone was 104 px (the pet at ×2 fits exactly, cannot walk, and
  the needs-permission scene is 224 px wide) while the left one was 505 px. The pet stays on
  the chosen side as long as it has 24 px. The owner's open decision (the widest-clip rule).
  **Decided on 2026-12-22**: the pet takes the other side when the chosen one has no room for
  the widest scene and the other has; when neither has, it stays where it is; with no room
  at all there is no pet (PROTOCOL §5.4 "Side", `core::fit::takes_other_side`).

**Fixed that evening, the owner's decision: a permission prompt replaced by typing.** While
the main agent waited for an answer, a subagent working beside it in the same session sent
its tool events, and any of them made the session `working`: the needs-permission scene and
its reminders were gone with the dialog still open. Claude Code's hook input names the
subagent a hook runs in (`agent_id`; hooks reference, read 2026-12-21). The helpers pass it on
as `agent` (PROTOCOL §2), `attention` remembers who asked, and only that one's events end it
(PROTOCOL §4 "who asked"; `Session::asked_by` in `core::sessions`, two tests). Checked through
the real helper: the main agent asks, a subagent's `PreToolUse`, `PostToolUse` and
`SubagentStop` leave the pet guarding, the main agent's `PostToolUse` makes it type; the same
the other way round. A 0.1.6 helper (no `agent`) gives the old behaviour.

**The matrix, run that night** (the owner asked whether every taskbar and theme had been
tried; the new build on a pipe and settings of its own, real clicks only onto the pet's own
window, every shot looked at):
- *Taskbar positions*, dark, New Year: bottom (48 px), bottom small (32 px, the compact pet),
  top, top small, left and right (48 px wide, the compact pet at the bottom of its zone, facing
  the desktop). At each: idle, typing, the "Error" bubble, the list, the menu. All open away
  from the taskbar and stay on the screen; the bubble's tail points at the pet.
- *Every state*, taskbar at the bottom, in the four pairs of Windows dark/light and pet
  Default/New Year: idle, typing with 1 and 3 sessions, compacting, done (jump, confetti),
  waiting, the 5 min wave with "Waiting for you", walking, error with its bubble, the
  permission scene (the second pet walks in) with "Needs your approval", guarding, asleep at
  51 min, the list with waiting, needs-approval and error rows, the menu. Light taskbar: the
  darker snow and the pale colours' stand-ins.
- *Vertical taskbar*: on the left in the light theme with the Default pet (below the icons, a
  46 px zone: no room to hop), and on the left with the pet above the icons (a 185 px zone):
  the hops up and down the zone with the bubble following, the higher done jump, the
  permission scene with the second pet coming from the icons and ending on the pet's head.
- *Against 0.1.6*, the same states twice in a row with each build: the pictures are the same.
  One thing both do: a permission scene goes on to its end after its session went on (the
  second pet is still walking off while the pet types again).
- Found by it and fixed: the ladder fix of that day treated a wait that begins after a time
  with none, with an older time than the last one, as "the older one left" and skipped its
  reminder (the 5 min wave came without its bubble). `Brain::decide` forgets the last ladder
  when nobody waits; a test.
- Not in the matrix: Windows high-contrast themes (switching one on can cost the user's theme
  and wallpaper), a taskbar on a second monitor (the pet lives on the main one only).

**And what was still left, the same night** ("check all you can"):
- *Auto-hide* (`ABM_SETSTATE`, the cursor moved with real input): the taskbar slides to 2 px
  and back, and the pet, its child, goes with it. Found: a hidden taskbar was read whole at
  every look (its buttons are off the bar, the read is never whole, so it never counted as
  done): 0.55 % of a core for as long as it is hidden. Now a taskbar less than half on its
  screen is not read (`mostly_on`): 0.23 % for the whole app while hidden, and a new icon was
  in the layout 1.0 s after the taskbar came back.
- *The knock, as a picture* (debug build, `CLAWDY_DEBUG_HOME_AT_ICONS`): Notepad's icon on the
  pet at 0.8–1.0 s, the pet knocked away at 1.2 s (the beanie flies off), up again at 2.0 s,
  the beanie back at 2.5 s, then home.
- *175 % and 225 %*: the pet at ×2 stands whole between the icons and the tray (zones of 89
  and 119 px). Found: after a scale change the taskbar rearranges itself for seconds, and a
  layout read in the middle of it could stay for 10 s. Now a read that gives another layout
  than the one before keeps the reads at every look for 3 s: the right layout 4 s after going
  back to 100 %.
- *Focus* (`--focus-test`): a terminal tab by Claude's process id, VS Code (an empty window
  started for the test), Claude Desktop from the Store as `desktop-code` and `desktop-chat`:
  each came to the front. With neither app running: "no window", exit 1.
- *A real Claude Code session with a subagent* (`claude -p` under a settings file of its own,
  whose hooks noted the input's fields and passed it through the new helper to a test pet):
  the subagent's `PreToolUse`, `PostToolUse`, `SubagentStart` and `SubagentStop` carry
  `agent_id` and `agent_type`, the main agent's events do not, all under one `session_id`.
  The pet went idle, working, waiting, idle. So "who asked" stands on what Claude Code
  really sends (2.1.353).
- *The pipe under abuse*: lines that are not JSON, not UTF-8, 70 KB long, nested 3000 deep,
  with a time a year ahead, 300 sessions in a row, 20 clients that connect and say nothing:
  the app lived, logged all 300, and took the next event.
- *A read-only `settings.json`* (a copy): exit code 1, "Access is denied", the file as it
  was, the backup written, no temporary file left.
- Both test suites also pass in release mode.
- *The beanie*: the pet left idle; the beanie fell once in 400 s, 289 s after the start
  (the rule: 3–6 min), lay beside the pet for 0.8 s and was back on its head at 1.0 s.
- *Eight minutes of events* (154 rounds of prompt, tools, a stop, an error, a permission
  request or a compaction; 1386 events): 227 handles, 2 GDI and 9 USER objects, 4.2 MB private
  from the second minute to the last; 0.51 % of a core; nothing in the log.
- *The released installer, run as an update runs it* (`Clawdy-Setup-0.1.6.exe` from GitHub,
  size and SHA-256 equal to the published digest, `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART
  /LAUNCH=1 /MERGETASKS=!autostart`, over the installed 0.1.6): the running pet stopped, a new
  one was started by the installer and was a child of the taskbar; autostart stayed off;
  13 hooks, none doubled; the user's `settings.json` kept its content (the installer wrote our
  entries again, `async` before `timeout`). A note for scripts: PowerShell's `Start-Process
  -Wait` waits for the pet the installer starts, so it does not return.
- Not done: Windows high-contrast themes, a real Win+L (the lock was simulated), an update
  between two different published versions, Esc pressed in a live terminal session.

**Checked later that evening** (the owner asked for everything that was left):
- *Load, against the installed 0.1.6* (each on a pipe and settings of its own, 30–60 s
  samples; % of one core). 0.1.6 and the build before the change above used the same: 0.8–1.3 %
  idle, with or without the snow, asleep too. By thread: the UI thread (tick, animation, snow)
  0.08–0.13 %, the taskbar worker 0.55 % (a whole read 8 ms, a process list 2 ms). After the
  change (`layout_read_due`), 40 s samples, nobody switching windows:

  | Theme | idle | typing | asleep | memory |
  |---|---|---|---|---|
  | New Year (snow) | 0.43 % | 0.35 % | 0.39 % | 20 MB working set, 4.1 MB private |
  | Default | 0.16 % | 0.31 % | 0.27 % | the same |

  What is left, roughly: the tick and the drawing 0.1 %, the process list every 3 s 0.07 %,
  the whole taskbar read every 10 s 0.08 %, the notification store every 3 s 0.03 %. While
  the user switches windows every few seconds the taskbar is read as often as before.
- *Leaks*: the list opened and closed, the menu opened with two submenus and closed, 30
  times: handles 260–263, GDI objects 12, USER objects 21, private bytes 4.6 MB from the 5th
  round to the 30th. Nothing grows.
- *Lock* (the session-change message posted to the app; a real Win+L needs the password): the
  list and the menu close, the picture stands still while locked and moves again after
  unlock, the list opens again.
- *Explorer restarted* (stopped; Windows starts it again): the taskbar was back in 0.5 s with
  a new window, the pet's own window was dead without a message. Before the fix the app drew
  into it for 2.5 s (41 errors in the log); now `tick` drops it at once, and the pet was a
  child of the new taskbar at the next look. Twice.
- *150 % and 200 %* (the main monitor's scaling switched live and back): the taskbar is 72
  and 96 px high, the pet is drawn at ×2 and sharp at both, the list, the menu and the bubble
  are scaled and stand where they should; back at 100 % the zone is as before. The zones
  were narrow (155 and 104 px on the right): see the widest-clip item above.
- *A new taskbar icon*: with the reads made on demand the new layout came 1.2 s after
  Notepad's icon appeared and 1.1 s after it went.

## Task for the next Windows session (written on the Mac, 2026-12-18)

The macOS work changed a lot of shared code and some Windows code. It ran on the PC on
2026-12-21 (the section above): steps 1 and 2 are done as far as that section says, step 3 is
still the owner's to decide. The plan as it was written on the Mac:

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
- The Windows helper now depends on `clawdy-core` (measured on the PC: 8.2 ms).

## Task for the Windows PC: before 0.2.0 (written on the Mac, 2026-12-22)

`git fetch && git switch release/0.2.0 && git pull`, read this list, do it top to bottom, tick the items
with what was seen, commit fixes and results to this branch. Do **not** tag, merge into `main` or
publish: the owner says when. Demo sessions only on screenshots.

**Changed on the Mac since the PC's last run**, compiled and linted for Windows there, never run on one:
- `core::procs::is_claude_desktop_code` (new, used by the helper): Claude Code from npm
  (`…\npm\node_modules\@anthropic-ai\claude-code\…`) was reported as Claude Desktop, because that
  path has a `claude-code` folder too.
- The helper reads up to 16 MiB of stdin (1 MiB before: a bigger event was cut and lost).
- `core::hooks_install`: hooks written again or removed keep the order of the user's keys.
- `core::sessions`: a compaction right after a refused request goes back to working, not to idle.
- `windows.yml`: the installer's version comes from `windows/Cargo.toml`; no file, no release.

**Must pass (the release waits for them)**. Run on the PC on 2026-12-22, results in italics.
- [x] `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, `cargo test --locked` in
      `windows/`, `cargo test --locked -p clawdy-core`, and the ignored network tests
      (`cargo test -- --ignored update_check download`). *All green: 24 + 103 tests, 2 network ones.*
- [x] The helper: exit code 0, no output, under 20 ms for a normal event, for garbage and for a 5 MB
      event (the Mac: 4.5 ms and 10.6 ms, medians). *CI's build, 60 runs each: 8.0 ms (0.1.6: 8.0),
      garbage 5.0, 5 MB 18.6 (95 % under 19.4, one run 20.9). Always 0, nothing printed. The 5 MB
      event arrives; 0.1.6 lost it.*
- [x] **Claude Code from npm** in Windows Terminal (`npm i -g @anthropic-ai/claude-code`): the list says
      "Terminal", a click raises that tab. A session in Claude Desktop's Code tab still says
      "Claude · Code". Write both `claude.exe` paths down: the Desktop one in the test of
      `is_claude_desktop_code` is a guess, put the real one there. *npm 2.1.355, installed with a
      prefix of its own: `…\node_modules\@anthropic-ai\claude-code\bin\claude.exe`; the list says
      "Terminal", a real click raised its window and chose its tab (the other tab was in front).
      Claude Desktop 19.39161 (the Store package) runs
      `%LOCALAPPDATA%\Claude-Data\claude_pzs8sxrjxfjjc\claude-code\2.1.354\3c0bcad9fa80\claude.exe`,
      a child of its own `Claude.exe`: the real path is in the test now, the rule holds for it.
      The owner saw "Claude · Code" in the list.*
- [x] **The silent update over an installed 0.1.6**, with CI's installer of the last commit:
      `Clawdy-Setup-0.2.0.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LAUNCH=1 /MERGETASKS=!autostart`
      while a Claude session works. The old pet stops, the new one is in the taskbar, Settings → Apps
      says 0.2.0; autostart, side, theme and language kept; `settings.json` has 14 Clawdy hooks, none
      twice, the user's own unchanged and all keys in their order. Again with `/MERGETASKS=autostart`.
      *Both as written, with the installer of `f74b708`: 13 hooks became 14, the rest of the file
      equal with its order, `Run` absent and then set. The side, theme and language were the
      defaults: their file was not touched.*
- [x] **A clean install and uninstall by the README**, SmartScreen included. After it our hooks and the
      `Run` value are gone, the user's stay. Again with `CLAUDE_CONFIG_DIR` set as a user variable:
      both settings files get the hooks and lose them.
      *Silent installs and uninstalls: all as written, in both files (the variable was given to the
      installer's process, not saved for the user). An old `clawdy.log` made by `--log` stays in the
      folder. The wizard by hand: done by the owner.
      SmartScreen showed nothing on this PC, so its warning was not seen; the owner closed the item.*
- [x] Esc in a live turn: typing stops within about 2 s, no reminders; a new prompt at once: it types. A
      refused tool call: idle. *Esc in the middle of the text: idle
      1.1 s later (the marker, no `Stop`); the next prompt
      typed; a refused `Write`: gone from the list. An open list follows an interruption with the
      next look at the processes, up to 5 s after it (the pet itself: 2 s). **Esc before the first
      word of the answer** (also after 20 s of thinking) is not seen, and cannot be: PROTOCOL §1.*
- [x] A real Win+L with a chat waiting for a few minutes: a greeting with the time after the unlock;
      nothing when none waits. The list or the menu open before the lock: gone after it.
      *Checked by the owner.*
- [x] A start from the Start menu: the pet shows at the next click at the latest. *Typed in the real
      Start menu: in the taskbar 1.2 s after Enter.*
- [x] 200 % with many taskbar icons: the pet takes the other side when its own has no room for the
      widest scene, and comes back. *Right zone 104 px of the 224 needed: on the left (506 px); with 6
      more buttons neither held the scene: it stayed on the left (123 px); with 8 no left zone: on
      the right; buttons closed: left; back at 100 %: right.*
- [x] `python tools/social_preview.py` (needs Segoe UI): its text says "next to your Mac's Dock" now, the
      two pictures in `docs/media` still have the old one. Look at both, commit them.

**After the release is published**
- [ ] A PC with 0.1.6: right-click → Check for updates → Update to 0.2.0. The first real update from
      0.1.6, so at once when the installer is on the release page.

The list below is older; its open items are good to check but do not hold the release.

## To check on the Windows PC (changes made on the Mac, 2026-12-17)

The macOS work moved shared code into `core/` and changed it. These were checked on the Mac only
(`cargo check`/`clippy --target x86_64-pc-windows-msvc`, `core` tests). The PC run of 2026-12-21
(above) covered the ticked items; a note says where only a part was done. The others are open.

- [x] `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` in `windows/`,
      and `cargo test -p clawdy-core` (the moved modules' tests); CI runs the same (new `core/` steps
      in `.github/workflows/windows.yml`).
- [x] Release build still embeds the icon, version info and manifest: `build.rs` now embeds them
      only when the host is Windows (`cfg!(windows)`). Check Explorer → Properties → Details of
      `clawdy.exe` and `clawdy-hook.exe`, and that the pet still sits in the taskbar (manifest).
- [ ] Language "Automatic" still picks Ukrainian on a Ukrainian Windows (the system call moved to
      `system_is_ukrainian` in `main.rs`; `Language` now lives in `core::i18n`, re-exported by
      `settings`). Settings save and load as before.
- [x] Hooks: `--install-hooks` / `--uninstall-hooks` and the installer still merge and remove ours
      in `%USERPROFILE%\.claude\settings.json` (`hooks_install` moved to `core`; the settings path now
      picks `USERPROFILE` on Windows and `HOME` elsewhere). (Done on copies with the two
      commands; the installer itself was not run.)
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
      real update from an older installed build. (The two tests pass; the real update is open.)
- [ ] `core::anim::WIDEST` (widest clip, 112/84 cells) is new, with a test against the atlases.
      On the Mac a place is offered only when its zone fits it (the user's rule: no place without
      room for every animation); consider the same for the Windows taskbar zones.
- [x] **Interrupted turns** (done with written transcripts; a real Esc is still to watch)
      (2026-12-18, PROTOCOL §1/§2): no hook runs when the user interrupts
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
      Claude Code from an old npm release under `node.exe` is found since 2026-12-21 (the
      helper reads its command line; the app counts its session's live process as "Claude
      running"). Not covered: Git Bash/mintty and other ConPTY hosts: does a click focus them?
- [x] **Shared code changed on 2026-12-19** (a review of everything written on the Macs; `core`
      tests cover each; all four ran on the PC on 2026-12-21):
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
      written on the Mac). Run on the PC on 2026-12-21: not seen, no "Error" bubble while away,
      the bubble on the screen at 100 %, the snow's step, the helper, the hooks. Open: the
      beanie, the lock with the list or the menu open, 150 % and 200 %.
      - *Not seen* (`App::covered`, `SHQueryUserNotificationState` asked once a second:
        `QUNS_BUSY` or `QUNS_RUNNING_D3D_FULL_SCREEN`, and since 2026-12-21 the window in front
        must cover the main monitor): with a session waiting, keep a video in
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
        were. The snow's step was measured: 65.5 ms on average with a step at the first tick
        after 60 ms; it is due 60 ms after the last one was due now (`snow_step`): 60.0 ms.
      - *Lock*: the list open, Win+L, unlock: the list is gone; the same with the menu.
      - *Helper*: `"tmux"` is in the message (null outside tmux); Claude Code from an old npm
        release under `node.exe` gets its `claude_pid` (`NtQueryInformationProcess`, class 60,
        on a handle with `PROCESS_QUERY_LIMITED_INFORMATION`); the helper still takes < 20 ms
        with a `node.exe` ancestor; the release build links (`ntdll` through `windows-sys`
        `Wdk_System_Threading`) and starts on Windows 11 (the installer refuses older).
      - *Hooks*: after the app starts, `settings.json` has 14 Clawdy hooks (`PostCompact` is
        new; an older install's 13 are written again). `/compact` at the prompt of a session
        that is not waiting: "compacting" while it runs, then idle, not typing on.
      - Not done, the owner's open decision: Claude Desktop chats as on macOS (not cleared
        when the window comes to the front). Windows only sees the toasts, so it cannot know
        the user answered a chat; it needs the window read through UI Automation first.

- [ ] **Changed on the Mac the night of 2026-12-21** (the Mac's run of everything the PC wrote
      that day: docs/macos.md §10.1). Little of it reaches Windows, and nothing needs the PC
      beyond a green CI run:
      - `core::hooks_install`: the backup `settings.json.clawdy-bak` gets the settings file's
        access rights (`private_like`). On Windows nothing changes: a new file takes the
        folder's rights, as before.
      - `core::procs`: a comment and a test for Claude Code's new place on macOS (a bundle of
        its own since 2.1.353). To look at once on the PC: does the native installer put
        `claude.exe` somewhere new there too? `is_claude_code` knows `claude.exe` by its name
        wherever it lies, so nothing is expected to break.
      - PROTOCOL §5.3: the hooks pass goes on while the screen is locked. Windows already
        did; macOS does now. §4: the process must still be Claude Code on macOS too (Windows'
        rule of that day). §2: the macOS helper sends three `term` fields fewer.
      - Seen on the Mac with a real session, the same on both systems: the main agent's
        `Stop` ended "needs permission" while a background subagent's dialog was still open.
        Decided and changed the next day (the item below).

- [x] **The owner's four decisions of 2026-12-22** (run on the PC the same day, results below; built on the Mac, PROTOCOL §2, §4, §5.3,
      §5.4; the logic is in `core` with tests, the Windows side only type-checked and linted
      from the Mac: none of this has run on Windows):
      - *Side*: at 200 % with many icons (the right zone under 224 px, the left one wider),
        "Right of the icons" chosen: the pet must be on the left, the log line says
        `widest scene=224`. Close windows until the right zone holds the scene: it goes back
        to the right. With both zones too narrow it stays where it is; start the app in that
        state: it is on the chosen side. A vertical taskbar: as before (the pet's own frame
        is what must fit there).
      - *Lock*: a session waiting for a few minutes, Win+L, unlock: a wave and "Waiting for
        you N min" (the return greeting), then idle. With nothing waiting: nothing.
      - *Helper*: the line has `"tool"` (16 hex digits) for `PreToolUse`, `PostToolUse`,
        `PostToolUseFailure` and `PermissionRequest`, null for the others; the run time is
        what it was (on the Mac 4.45 ms against 4.40, and 6.2 against 5.8 with a 210 KB tool
        input).
      - *Two tools at once*: through the helper, as on the Mac: `PreToolUse` of two tools of
        one session, `PermissionRequest` of the second, `PostToolUse` of the first: the pet
        goes on guarding; `PostToolUse` of the second: it types.
      - *A background subagent asks, the main agent finishes*: in a real session ask for a
        background subagent that runs a command needing a permission, and let the main agent
        stop: the scene and the guard stay while the dialog is open; after the answer the
        session waits (docs/macos.md §10.2 has what was seen on the Mac).

      **Run on the PC on 2026-12-22** (100 %, Claude Code 2.1.355, the release build on a pipe of
      its own; real interactive sessions whose hooks went through the real helper):
      - *Side*: the taskbar filled with 21 buttons: the right zone fell to 51 px, the pet went
        to the left one (278 px), and back to the right when the buttons were gone. Not run:
        200 %, both zones too narrow (unit tests only).
      - *Lock* (the session-change message, not a real Win+L): with a session waiting 3 min the
        unlock gives the return greeting, each time; with nothing waiting nothing. It needs
        input after the unlock (a real one has it): with none for 5 min the user is still away.
      - *Helper*: 7.9 ms median, 8.0 ms with a 210 KB tool input; 0.1.6 beside it 7.8 and 8.0.
      - *A background subagent*: guarding through the main agent's `Stop`, waiting after the
        answer.
      - *Two tools at once* failed in a real session, and so did a question; both fixed in
        `core::sessions` (PROTOCOL §4), with tests made of the recorded events:
        - Claude Code starts the calls of one message one after another, so the next call's
          `PreToolUse` came 0.1-0.25 s **after** the `PermissionRequest` and was taken for
          "refused, it went on". Within 2 s of the request it is not taken so now.
        - `AskUserQuestion`: the `tool_input` of its `PostToolUse` also has `answers` and
          `annotations`, so its `tool` is another one than the request's, and the pet went on
          guarding after the answer. An end of a call nobody started ends the request now.
        - A long tool of the main agent beside a short one that ended counted as "nothing
          runs" after 10 min; the calls still running count now.
      - A refusal with a word to Claude sends no event of its own: only the next `PreToolUse`.
      - Two copies of the pipe's name (app and helper) are one now, `core::pipe`, and the time
        in Unix ms is `core::unix_ms`. The macOS side of this is only linted from the PC: run
        its tests on the Mac.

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
| `main` | Windows, message loop, the pet window (a child of `Shell_TrayWnd`; until the taskbar takes it, a top-most popup kept in view; per-pixel alpha via `UpdateLayeredWindow`), layout and size choice, menu commands, the second pet's window; reads the system language for `core::i18n` |
| `taskbar` | Find `Shell_TrayWnd`, read the buttons with UI Automation, compute the free zones and the icon list |
| `ipc` | Named pipe server `\\.\pipe\clawdy-<USERNAME>` (one thread per client) |
| `desktop_toasts` | Claude Desktop chat notifications from the Windows notification database (PROTOCOL §6) |
| `procs` | Is Claude running (any `claude.exe` or Claude Desktop), which `claude.exe` and `node.exe` processes exist (polled every 3 s; a followed session's live process also counts as "Claude running", `main`) |
| `bubble`, `popup`, `menu` | The speech bubble, the waiting list and the right-click menu (own windows, system light/dark theme) |
| `focus` | Bring a session's existing window or terminal tab to the front |
| `gfx` | Drawing and window helpers: DIB surfaces, rounded shapes, text, the system theme, the main monitor's size, the look of our own windows |
| `settings` | Saved settings and autostart |
| `update` | Updates from GitHub Releases (PROTOCOL §7): the download and the install (the release reading is `core::release`) |
| `clawdy-hook` (crate) | The hook helper: reads the hook JSON, sends one line to the pipe, always exits 0 |

Shared modules (`core/src/`, no Win32 or AppKit: files, the clock and environment variables only):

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
- A zone narrower than 24 px is no room. The pet uses the side the user picked when it has room
  for the widest scene (the needs-permission scene at the pet's scale: 112 px at 100 %, 224 px
  at 200 %); else the other side when that one has; when neither has, it stays where it is; it
  hides only when neither has 24 px (PROTOCOL §5.4 "Side"; until 2026-12-22 the chosen side was
  kept as long as it had 24 px).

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
menu open away from the taskbar (above, below or beside it), and all three are kept on the
screen (`popup::place`, `menu.rs`, `bubble::origin`). The bubble is centred on the pet; near the
screen's edge only its body shifts and the tail stays at the pet, so it is drawn again on every
step of a pet walking there (with the text's size as measured the first time).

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
pet and knocked it away within one layout poll (≤ 1.5 s; since 2026-12-21 that holds for a
window that comes to the front, an app started in the background is seen within 10 s).

Auto-hide: `SHAppBarMessage(ABM_SETSTATE, ABS_AUTOHIDE)` is accepted, but in automated tests the taskbar
never slid away (synthetic mouse moves do not trigger it): verify by hand.

Re-layout: a worker thread looks at the taskbar every 1.5 s. The look itself is cheap: the
window, its rectangle, edge and scale, and `TaskbarAl`. The whole read (every button, through UI
Automation) costs about 8 ms of CPU, and made at every look it was three quarters of all the
app used (0.54 % of a core out of 0.70 %, measured 2026-12-21, as in 0.1.6). So it is made
only when the taskbar may have changed (`layout_read_due` in `main.rs`):
- the app asks (`LAYOUT_WANTED`: a side picked in the menu, the pet's window gone);
- the look found the taskbar moved, resized, rescaled, another window (Explorer restarted) or
  its icons aligned another way;
- a window came to the front in the last 3 s (apps opening and closing are what changes the
  buttons): measured, the new layout came 1.2 s after a new app's icon appeared and 1.1 s
  after it went;
- the last read gave another layout than the one before: the taskbar is still changing (its
  own animation, another scale), so every look reads for 3 s more;
- every 10 s anyway, for what none of these shows (a new tray icon, a button switched on in
  Settings, an app started in the background).
Never while the taskbar is auto-hidden (less than half of it on its screen, `mostly_on`): its
buttons are off the bar then, and the pet is out of sight with it.
A layout is applied when it differs from the last one. No `TaskbarCreated`, `WM_DISPLAYCHANGE`
or `WM_DPICHANGED` handler exists (`WM_SETTINGCHANGE` is read for the light/dark switch only).
An Explorer restart: the pet's window, a child of the old taskbar, dies with it and no message
says so; `tick` sees the dead window (`IsWindow`) and drops the pet, and the next layout, with
the new `Shell_TrayWnd`, makes a new one (checked 2026-12-21: the taskbar was back in 0.5 s and
the pet in it at the next look). UIA structure-changed events would be quicker still.

## PoC 1 result (2026-12-16)
- The pet window embeds as a child of `Shell_TrayWnd` (`GetParent` confirms) and draws with per-pixel
  alpha on Windows 11 (build 26300). (Not always at the first try: Embedding, below.)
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
Windows 8+ `supportedOS` entry in the app manifest (embedded by `build.rs`).

`SetParent` can fail. While the Start menu is open, and after an app was started from it until
the user's next click when the taskbar was in front before, Windows keeps the taskbar in a
layer of windows above the ordinary ones (window band 6, not 1; measured 2026-12-21, build
26300, "The pet that did not show" above): `SetParent` returns error 87, from any process. An
Explorer update may also break it for good. Then the pet is a `WS_EX_TOPMOST |
WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` popup at the same screen position, and
`Pet::keep_in_view` (every tick):
- asks the taskbar again with a new window: at once when a walk through the top-level windows
  finds the taskbar again (looked for every second) or another window comes to the front
  (`WM_APP_FOREGROUND`), and otherwise after 1 s, then 2, 4… up to a minute; when it agrees,
  the new window replaces the popup;
- raises the popup when the taskbar is above it (Windows puts the taskbar over a top-most
  window whenever the taskbar is used; put on top once, the popup was hidden for good);
- hides it while a full-screen app covers the taskbar, as an embedded window is.
The second pet's window follows: one made while the taskbar refused is made anew once the
taskbar has taken the pet's. Not handled for the popup: an auto-hidden taskbar. While the
taskbar is in the higher layer the popup cannot show over it: the pet is out of sight.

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
