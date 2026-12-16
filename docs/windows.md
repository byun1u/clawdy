# Clawdy for Windows 11

## Build

Requirements: Rust stable (MSVC toolchain), Visual Studio Build Tools (C++ workload), Windows 11.

```powershell
cd windows
cargo build --release
# target\release\clawdy.exe, target\release\clawdy-hook.exe
cargo run -p clawdy -- --side right     # PoC: run from source
```

Installer: Inno Setup 6 (`winget install JRSoftware.InnoSetup`), then from the repo root:

```powershell
python tools/make_icon.py                      # only when the sprite changes
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" /DAppVersion=0.1.0 windows\installer\clawdy.iss
# -> windows\installer\Output\Clawdy-Setup-0.1.0.exe
```

CI (`.github/workflows/windows.yml`) runs the tests, builds the release binaries and the installer on
every push; a `v*` tag publishes a GitHub Release. Code signing (SignPath) is a placeholder step.

Useful flags: `--log <file>` (release builds have no console), `--fast-reminders` (20 s instead of
5 min), `--side left|right` (overrides the saved setting), `--focus-test <host> [pid]`,
`--install-hooks` / `--uninstall-hooks [--settings <path>]`, `CLAWDY_LANG=uk|en`.

Settings: `%APPDATA%\Clawdy\settings.json` (`side`, `language`); autostart is the `Clawdy` value in
`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.

## Architecture

| Module | Responsibility |
|---|---|
| `taskbar` | Find `Shell_TrayWnd`, read element bounds with UI Automation, compute the free zone |
| `host` | The pet window: a child of `Shell_TrayWnd` (fallback: top-most popup), per-pixel alpha via `UpdateLayeredWindow` |
| `sprite` | Pixel frames, scaled by integer factor with nearest-neighbour |
| `ipc` (next) | Named pipe server `\\.\pipe\clawdy-<USERNAME>` |
| `sessions` (next) | Session model and mascot state (PROTOCOL §4–5) |
| `popup`, `focus`, `settings`, `i18n`, `hooks_install` (next) | |

## Taskbar layout facts (Windows 11, verified 2026-12-16)

UI Automation tree under `Shell_TrayWnd` (36 elements, ~48 ms from PowerShell, much less natively):

| Element | ClassName | AutomationId |
|---|---|---|
| Start | `ToggleButton` | `StartButton` |
| App buttons | `Taskbar.TaskListButtonAutomationPeer` | `Appid: …` |
| Widgets / Search / Task View | buttons (present only when enabled) | to be verified |
| Tray area | pane `TrayNotifyWnd`; buttons `SystemTray.NormalButton`, `SystemTray.AccentButton`, `SystemTray.OmniButton*`, `SystemTray.ShowDesktopButton` | `SystemTrayIcon`, `NotifyItemIcon` |
| Ignore | `Taskbar.TaskbarFrameAutomationPeer`, `ReBarWindow32`, `MSTaskSwWClass` (legacy, wrong bounds) | |

Free zones = the gaps between the bounding boxes of all **buttons**, inside the taskbar rect:
- **Right zone** = from the right edge of the last non-tray button to the left edge of the first tray button.
- **Left zone** = from the taskbar's left edge (or the right edge of a left-side button such as Widgets)
  to the first button of the centered group. Only when `TaskbarAl` ≠ 0.

`HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarAl`: 0 = left, 1 or missing = center.

Re-layout triggers: `TaskbarCreated` (Explorer restart, re-embed), `WM_SETTINGCHANGE`, `WM_DISPLAYCHANGE`,
`WM_DPICHANGED`, taskbar button changes (PoC: polling every 2 s; next: UIA structure-changed events).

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
- `--install-hooks` on a copy of a real `settings.json`: the user's 3 hooks kept, 13 Clawdy hooks added,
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
