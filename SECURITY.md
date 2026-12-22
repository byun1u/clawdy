# Security

Please report a vulnerability privately: on GitHub, **Security → Report a vulnerability** in this
repository. Do not open a public issue for it. You will get an answer within a few days.

What Clawdy touches, so you know where to look.

What it writes:
- `~/.claude/settings.json` (and the same file in `CLAUDE_CONFIG_DIR` when that is set): Clawdy
  adds its hooks, keeping everything else and writing a backup first (`settings.json.clawdy-bak`).
  On Windows the installer adds them and the uninstaller removes them; the app adds them again
  when they are missing. On macOS the app adds them; `Clawdy --uninstall-hooks` removes them, and
  so does the app when it finds itself in the Trash while running. Hooks left by a deleted
  macOS app do nothing: the command runs the helper only when it is there.

What it listens on:
- Windows: a named pipe `\\.\pipe\clawdy-<user>` on your machine, where the hook helper sends one
  line per Claude event.
- macOS: a Unix socket `clawdy.sock` in your user's own temporary folder (the folder is 0700,
  the socket 0600, and only clients running as the same user are read), for the same one line
  per Claude event.

What it reads:
- The end of a Claude Code transcript: while a session is working or asks for a permission, the last 16 KB of its
  transcript file, only when the file changed, to notice a turn you interrupted (no hook runs
  then). Only a `.jsonl` file inside a Claude `projects` folder is opened. Nothing of it is kept.
  (`core/src/sessions.rs`)
- The list of running processes (executable names and paths, and the command line of a
  `node` process, to tell an old npm install of Claude Code), to see whether Claude runs and
  whether a session's process is still alive.
- How long ago the last keyboard or mouse input was (not the input itself), to know that you
  are away.
- Windows: the Windows notification database
  (`%LOCALAPPDATA%\Microsoft\Windows\Notifications\wpndatabase.db`), read-only, through the
  system's own `winsqlite3.dll`: only Claude Desktop's notifications, for the title of a chat
  that has answered. (`windows/clawdy/src/desktop_toasts.rs`)
- macOS, only with the Accessibility permission (optional; a window explains it at every start until
  you allow it): the positions of
  the menu bar's menus and status items, the Dock's icon list (its frame and its tiles), the
  window titles of the app a waiting session runs in (to raise the right window), and Claude
  Desktop's open chat (whether a reply is in progress, and its title, kept in memory only). With
  the pet beside the Dock it also listens to mouse moves (a listen-only event tap; no keys, no
  clicks).
- macOS: the on-screen window list (sizes, levels and owners, no contents), to notice a
  full-screen app. No permission is needed for it.
- macOS: where the mouse is clicked (to close the list and the menu) and, while an app's
  full-screen Space is shown, where it moves (to follow the menu bar). Positions only. Keys are
  read only in Clawdy's own list and menu (Esc closes them).

What it runs on macOS to bring a session's tab forward: AppleScript for Terminal.app and iTerm2
(macOS asks you once per app), and the terminal's own command for tmux, WezTerm and kitty.

The network: only `api.github.com` (the update check) and GitHub's download of a new release
(on macOS through the system's `curl`).

Only the latest release gets fixes.
