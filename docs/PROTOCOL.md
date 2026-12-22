# Clawdy event protocol (v1)

The contract shared by the Windows app and the macOS app (both Rust; shared logic in `core/`).
Both platforms MUST follow this document; change it first, then the code.

## 1. Where the events come from

Clawdy registers **Claude Code hooks** in the user's `~/.claude/settings.json`
(on Windows `%USERPROFILE%\.claude\settings.json`) and, when Claude's folder was moved, in
`$CLAUDE_CONFIG_DIR/settings.json` (macOS reads the variable from the app's environment or
`launchctl getenv`). Claude Code runs these hooks in every host that uses it: the terminal CLI,
the VS Code extension (and editors built on it) and the **Code** tab of Claude Desktop.

The app keeps them there by itself (`core::hooks_install::ensure_file`): at its start, when Claude
starts and every 10 min. It adds them when there are none (Claude Code installed after Clawdy);
it points them at its own helper when they point at a helper that no longer exists (the app was
moved); it leaves the hooks of another copy whose helper exists (a development build). Never from
a development build or a macOS copy that cannot stay where it is (translocated, opened straight from
a download, or run from the disk image, a read-only volume: the menu then asks to move Clawdy to
Applications).

Each hook runs the small helper binary `clawdy-hook` (Windows: `clawdy-hook.exe`,
macOS: `Clawdy.app/Contents/MacOS/clawdy-hook`). It reads the hook's JSON on stdin and
forwards one event line to the running Clawdy app.

### Registered events

| Claude Code event | Matcher | Meaning for Clawdy |
|---|---|---|
| `SessionStart` | — | session appears (state `idle`) |
| `UserPromptSubmit` | — | → `working` |
| `PreToolUse`, `PostToolUse`, `PostToolUseFailure` | `*` | still `working` (heartbeat); a session that is `waiting` stays so, and one in `attention` goes on working only on an event of the one who asked (§4) |
| `SubagentStart`, `SubagentStop`, `PreCompact` | — | still `working`, with the same two exceptions |
| `PostCompact` | — | the compaction is over: a session that was `working` before it goes on working; one that was not in a turn (`/compact` at the prompt) is `idle` again |
| `PermissionRequest` | `*` | → `attention` (Claude needs an approval) |
| `Notification` | — | `notification_type` = `permission_prompt` / `elicitation_dialog` → `attention`; other types ignored |
| `Stop` | — | → `waiting` (Claude finished and waits for the user); start the waiting clock. A background subagent's request for a permission stands (§4): the session stays `attention` |
| `StopFailure` | — | → `waiting` |
| `SessionEnd` | — | session removed |

`idle_prompt` notifications are ignored: they repeat `Stop` about 60 s later.

**Interrupted turns.** When the user interrupts Claude (Esc, or rejecting a tool call), no hook runs:
not `Stop`, not `idle_prompt` (checked 2026-12-18, Claude Code 2.1). Claude Code then writes a user
entry `[Request interrupted by user…]` to the session's transcript at once. So while a session is
`working` or `needs-permission` (the user may reject the tool call it asks about), the app looks at its
transcript (§2 `transcript`) every 2 s: only when the file changed, it reads the last 16 KB; when the
newest user entry that is not a tool result is that marker, the session → `idle` (no reminders: the
user stopped it). One marker stops one turn: the app remembers which marker it acted on for each
session, so the same one read again (the next prompt or a `/compact` made the session `working` before
Claude Code wrote anything new) does not stop the new turn. A marker written more than 10 s before
the session began to work (or to ask) is an older turn's and stops nothing: a session resumed, or
the app started anew, finds such a marker as the newest entry until Claude Code writes the new
prompt (the marker's `timestamp` against the event's `ts`; a marker without one counts as new).
Only the marker's id is kept, nothing else of the transcript, and nothing is logged.

Not seen: Esc **before the first word of the answer** (also after a long time of thinking). Claude Code
puts the prompt back into the input box and writes no marker, and no hook ran in the next 66 s
(checked 2026-12-22, Claude Code 2.1.355). The session stays `working` until its next event, or until
it has been silent for 10 min (§5.1).

### settings.json entry (written by the installer / first run)

```json
{
  "hooks": {
    "Stop": [
      { "hooks": [ { "type": "command", "command": "\"C:/Users/me/AppData/Local/Programs/Clawdy/clawdy-hook.exe\"", "async": true, "timeout": 5 } ] }
    ]
  }
}
```

Rules for editing `settings.json` (both platforms):
- **Merge, never overwrite.** Users have their own hooks. Parse JSON, add ours, keep everything else
  (keep key order, 2-space indent).
- Our entries are recognised **only** by the command containing `clawdy-hook`. Re-running the
  installer replaces our entries (no duplicates); uninstall removes only them.
- Write a backup `settings.json.clawdy-bak` before the first change. On macOS it gets the file's
  access rights, as the new file does (below).
- If `~/.claude` does not exist yet, do nothing. The app looks again at its start, when Claude
  starts and every 10 min, one pass at a time (installed copies only, not dev builds).
- If the file is not valid JSON, or valid JSON of another shape (root not an object, `hooks` not an
  object of arrays), do not touch it (the app logs it with `--log`; the installer goes on silently).
  A byte order mark before the JSON (Notepad, Windows PowerShell 5) is not an error: the file is
  read without it and written back without it.
- The new file is written beside the old one under a name of the writing process's own
  (`settings.json.clawdy-tmp-<pid>`), all of it on the disk before it is renamed into place; if
  that fails, the temporary file is removed and the next pass tries again. On macOS the new file
  gets the old one's access rights first: a file only its owner may read stays so.
- A symlinked `settings.json` (dotfiles sync) keeps its link: the file it points to is written.

## 2. Helper → app message

One UTF-8 JSON object per line, terminated by `\n`. Unknown fields must be ignored.

```json
{
  "v": 1,
  "event": "Stop",
  "session_id": "6f1c…",
  "cwd": "D:\\Work\\Projects\\foo",
  "notification_type": null,
  "host": "cli",
  "claude_pid": 12345,
  "agent": null,
  "tool": "9c1f6a0e53b2d477",
  "term": { "wt_session": "…", "tmux_pane": null, "tmux": null, "wezterm_pane": null, "kitty_window_id": null, "kitty_listen_on": null, "tty": null },
  "transcript": "C:\\Users\\me\\.claude\\projects\\D--Work-Projects-foo\\6f1c….jsonl",
  "ts": 1765843200000
}
```

| Field | Source |
|---|---|
| `event`, `session_id`, `cwd`, `notification_type` | copied from the hook stdin JSON (`hook_event_name` → `event`) |
| `host` | from the ancestor processes of the helper: Claude Desktop → `desktop-code`; VS Code → `vscode`; otherwise `cli`. The list names a host it does not know as a terminal. macOS: Claude Desktop is an app whose executable is named `Claude`, as written. Claude Code's own bundle (`claude.app/Contents/MacOS/claude`, below) is not it, though a volume that ignores case answers for that name |
| `claude_pid` | the nearest ancestor Claude Code process (`core::procs`: the native installer's binary, on macOS since 2.1.353 inside a bundle of its own, `…/claude/versions/bundles/<version>@…/claude.app/Contents/MacOS/claude`; npm's `bin/claude.exe` or its platform package's `claude`, Windows `claude.exe`, an old npm release under Node by its command line): used to drop the session when the process dies and to find its terminal window |
| `agent` | `agent_id` from the hook stdin JSON: Claude Code sets it when the hook runs inside a subagent (an id it makes up, like `agent-abc123`); absent or null for the main agent. Only to tell who asks for a permission from who merely works on (§4). A value of 128 characters or more is dropped |
| `tool` | for `PreToolUse`, `PostToolUse`, `PostToolUseFailure` and `PermissionRequest`: 16 hex digits, a 64-bit hash of the hook's `tool_name` and `tool_input` (`core::sessions::tool_key`; the order of an object's keys does not matter). Claude Code gives a `PermissionRequest` no id of its tool call, but the same name and input as that call's `PreToolUse` and (unless the answer changes the input, §4) `PostToolUse`: so the app can tell the call a request is about from the others that run beside it (§4). Null for other events and from a helper that does not send it (0.1.6). Kept in memory only, never logged |
| `term` | env vars that identify the terminal tab: Windows `WT_SESSION`; macOS `WEZTERM_PANE`, `KITTY_WINDOW_ID`, `KITTY_LISTEN_ON`; any `TMUX_PANE` and `TMUX` (the server's socket). A value of 512 characters or more is dropped. macOS also `tty`: the controlling terminal of `claude_pid` (`/dev/ttys003`), which Terminal.app and iTerm2 can find a tab by. The app keeps the latest per session to bring that pane forward (tmux `select-pane`, `wezterm cli activate-pane`, `kitten @ focus-window`) |
| `transcript` | `transcript_path` from the hook stdin JSON: to notice an interrupted turn (§1). The app reads only an absolute path of the form `…/projects/<project>/<session>.jsonl` with no `..` in it (Claude's folder is `~/.claude` or wherever `CLAUDE_CONFIG_DIR` points), so another process that writes to the pipe cannot make it read other kinds of files; and only a path on this computer, not a network one (`\\server\share\…`, `\\wsl$\…`): a server that does not answer would hold the app. A session with such a path is followed without the interruption check |
| `ts` | Unix time, milliseconds: when the helper started (read before anything else, so two hooks of one session a few ms apart keep their order). The app ignores an event older than the session's last one, and takes a time more than 5 s ahead of its own clock as that limit |

Never forward prompt text, tool input or tool output. Privacy: only the fields above (tool names
and a subagent's kind are not sent: the app does not need them; of a tool call only the hash
`tool` leaves the helper, and it only says "the same call" or "another"). The transcript's text never leaves the app's memory.

## 3. Transport

| Platform | Endpoint |
|---|---|
| Windows | named pipe `\\.\pipe\clawdy-<USERNAME>` (byte mode; the app is the server). `<USERNAME>` keeps only `A-Z a-z 0-9 - _`; when any other character was dropped (a Cyrillic name, say), `-<8 hex digits>` follows: the 32-bit FNV-1a hash of the UTF-16 username, so two such users never share a name |
| macOS | Unix domain socket `clawdy.sock` (stream) in the user's own temporary folder, `confstr(_CS_DARWIN_USER_TEMP_DIR)` (`/var/folders/…/T/`, mode 0700, per user; both sides read it from the system, not from `TMPDIR`, which a host may not pass on) |

Only the user's own processes may use the endpoint:
- Windows: the pipe's DACL grants access to the current user and SYSTEM only; the app creates the
  first instance with `FILE_FLAG_FIRST_PIPE_INSTANCE` (a name already taken by someone else is
  refused, never joined); local clients only. The helper sends only if the pipe's server process
  runs as the same user, and connects with identification-level impersonation.
- macOS: socket mode 0600 in that per-user folder; the app reads only clients whose `getpeereid` uid is its own. A second Clawdy finds the socket answering and does not start; a socket file nobody answers on is stale and replaced.
- At most 16 clients are read at once and 64 KB per client; the app keeps at most 256 sessions.

Helper rules — **the helper must never slow Claude Code down or change its behaviour**:
- It gives up quickly: on Windows four tries to open the pipe (a 4 ms wait when it is busy, a 2 ms
  pause when it is not there yet); on macOS a 200 ms limit on the write. On both, 500 ms for
  the whole run, whatever blocks. If the app is not running or the write fails, exit silently.
- Reads at most 16 MiB of stdin (a tool event carries the tool's whole input and answer); a longer event is dropped.
- **Always exit 0**, also after a panic. **Never write to stdout or stderr** (Claude Code feeds some hook stdout into the conversation).
- No network, no files, no config reads. Target run time < 20 ms.

## 4. Session model in the app

```
idle ──UserPromptSubmit──▶ working ──Stop──▶ waiting ──UserPromptSubmit──▶ working
  ▲                          │  ▲               │
  │                          ▼  │               ▼
  └──────────── SessionEnd / process gone ◀── attention (PermissionRequest / Notification)
```

- `waiting_since` = `ts` of the `Stop` (or of the first `attention` event). Shown as "waiting 5 min".
- **Who asked.** A session holds the main agent and its subagents, and they work side by side:
  while one waits for the user's answer to a permission request, the others go on sending tool
  events. So `attention` remembers who asked (`agent` of the `PermissionRequest`, or of the
  `Notification` that began it) and about which tool call (`tool` of the `PermissionRequest`),
  and only that one's own events end it:
  - the end of the call it asked about (`PostToolUse` or `PostToolUseFailure`): allowed, it
    ran. The end of **another** call of the same agent (two tools at once, one of them asks)
    changes nothing. Another call is one whose `PreToolUse` with that `tool` was seen and which
    has not ended: an end with a `tool` nobody started is the asked call's own, its input
    changed by the answer (`AskUserQuestion` comes back with the answers in `tool_input`; seen
    with Claude Code 2.1.355). In the first 2 s after the request it is not taken so: hooks are
    processes of their own, and the end of a quick call can reach the app before its start.
    Without a `tool` on either side (a helper that sends none, a request known only from its
    `Notification`) any tool end of that agent ends it, as before;
  - its next `PreToolUse`: refused, it went on with something else (Claude Code sends no event
    for the refusal itself). Not one that comes within 2 s of the request: the calls of one
    message start one after another while the first already asks (0.1–0.25 s later, measured),
    and going on after a refusal takes the user's answer and a new reply of the model;
  - its `SubagentStop`: it is over (refused);
  - the others' events change nothing.
- **A request and the end of the turn.** `UserPromptSubmit`, an interruption and `SessionEnd`
  end a request as always. `Stop` and `StopFailure` come from the main agent, and what they
  say depends on where the one who asked runs:
  - the main agent itself, or a subagent the main agent waits for (it runs inside a call of
    the main agent: when it was first heard of, a tool call of the main agent was running and
    still is when it asks): the main agent cannot finish before it, so `Stop` says the
    request is over → `waiting`;
  - a subagent in the background: its permission dialog stays on the screen after the main
    agent finished, so the request stands and the session stays `attention` (the scene, the
    guard, "Needs your approval"). The app remembers that the turn is over: when the request
    ends by that subagent's own event, the session is `waiting` since the `Stop`, not
    `working` (a background subagent does not wake a session that waits for the user). The
    same when a background subagent asks in a session that already waits: after the answer
    the session waits again since when it did. Seen with Claude Code 2.1.354: a refused
    background subagent sends `SubagentStop`, and Claude Code then starts a turn of its own
    (`UserPromptSubmit`), so a request does not stay for good.
  Which of the two a subagent is can be told only from a helper that sends `tool`; without it
  every `Stop` ends the request, as before. A helper that sends no `agent` (0.1.6) makes
  everyone the main agent.
- A session is dropped on `SessionEnd`, or when `claude_pid` no longer exists (checked every 3 s).
  A process number is given to another program later (on Windows soon, on macOS after the
  numbers went round), so the process must also still be one the helper can name: Windows
  `claude.exe` or `node.exe`; macOS a Claude Code executable (`core::procs`) or `node`.
- The app keeps sessions in memory only.

## 5. Mascot behaviour (approved 2026-12-16)

Sprites: `shared/sprites/clawdy.json` (clips, 1 cell = 1 px at 100 % scale, integer upscaling on
high-DPI). The pet faces left; it is mirrored to face right. When the pet lives on the **left** side,
the laptop clips and the permission scene are mirrored as a whole.

### 5.1 Base state (first matching row wins)

| # | State | When | Clip |
|---|---|---|---|
| 1 | **working** | ≥ 1 session working (silent > 10 min counts as not working, unless a tool is running: `PreToolUse` with nothing after it, or a call of the main agent that has not ended while another did, in a session whose process is alive) | `typing`; frame time by number of working sessions 1/2/3/4/≥5: 83/66/53/45/39 ms (83 ms × 1, 0.8, 0.65, 0.55, 0.48, cut to whole ms). If every working session is compacting: `compacting` |
| 2 | **needs permission** | nobody working, ≥ 1 session waiting for an approval or an answer | ladder below |
| 3 | **waiting** | nobody working, ≥ 1 session waiting (also after an error) | ladder below |
| 4 | **idle** | Claude running, nothing working or waiting, activity in the last 10 min | `idle` |
| 5 | **sleeping** | Claude not running; **or** no activity for 10 min (stays asleep until something starts; the user coming back does not wake it); **or** the ladder reached sleep | `lie_down` → `sleep` |

"Activity" = any hook event, or Claude being started. "Claude running" = a Claude Code or Claude
Desktop process exists, or a followed session's process is alive (on Windows that is how Claude
Code from an old npm release, which runs under `node.exe`, is seen between its turns). While
another session works, a needs-permission reminder still shows its bubble (no scene).

### 5.2 One-shot events (played once, then back to the base state)

- **done**: a session sends `Stop` after working ≥ 2 min without a pause → `done` (jump + confetti), no bubble.
- **error**: `StopFailure` → `error` + bubble "Error" for 8 s; the session then counts as waiting and
  the list shows "error".

### 5.3 Reminder ladder (waiting and needs permission)

Clock = time since the **newest** reply (a new reply restarts the ladder). When the newest wait
goes away (answered, interrupted, its session ended) and an older one is left, the clock is that
one's: its steps already past are not played again, so no reminder comes right after the user's
Esc.

| Time | waiting | needs permission |
|---|---|---|
| 0 | stands, blinks | reminder: `attention_scene` + bubble |
| 5, 10, 20 min | reminder: `wave` + bubble, then walks left↔right (turning at the edges) | reminder: `attention_scene` + bubble, then guards the laptop (`attention_guard`) |
| 35 min | reminder, then walks home → idle | reminder, then puts the laptop away → idle |
| 50 min | `lie_down` → sleep | same |

Modifiers:
- **seen**: opening the list snoozes reminders for 15 min (sessions stay in the list).
- **away**: no keyboard/mouse input for 5 min → no reminders, no walking, no bubbles (the "Error"
  bubble too: nobody is there to read it; the `error` clip still plays); the ladder clock keeps
  running. On return, if something waits: wake up if asleep, wave, bubble
  "Waiting for you 25 min · 2 chats" (longest wait, count), then idle for 15 min, then sleep.
  If nothing waits, a sleeping pet keeps sleeping.
- **not seen**: a full-screen app covers the bar the pet lives on (Windows: the taskbar, which is
  on the main monitor: Windows reports a full-screen app and the window in front covers that
  whole monitor, so one on another monitor does not count; macOS: §1.1 of docs/macos.md) → a
  reminder that is due waits, and the newest one due plays once when the pet is seen again (a
  return that happened meanwhile is greeted then too); a bubble that is showing is hidden and
  comes back for the rest of its 8 s; the ladder clock keeps running, and the base state follows
  the sessions as always.
- **Do Not Disturb** (Windows notifications off / quiet hours / presentation; macOS: a Focus, where
  the app can tell, docs/macos.md §1.2): no bubbles.
- **locked screen**: everything paused, the list and the menu closed; re-evaluated on unlock. The
  sessions are still followed, and the hooks are still looked after every 10 min (§1): what
  keeps the sessions followed must not wait for the unlock. A lock is an absence, however
  short (the owner's decision, 2026-12-22): at the unlock the user is back, as after "away":
  if something waits, the return greeting; if nothing does, nothing.
- Bubble: 8 s. Opening the list ends it (seen); the menu only hides it while it is open.

### 5.4 Taskbar position, size and icons (Windows)
The taskbar can be on any edge and small or default size. Bubbles and the list always open away
from the taskbar, and are kept on the screen. Beside a vertical bar the bubble's tail points at
the pet two thirds of the frame down from its top. In the open list "waiting N min" is brought up
to date every 30 s and when a session changes; a click on a row brings that session forward, a
click beside the rows does nothing, Esc or a click elsewhere closes the list.

**Side** (the owner's decision, 2026-12-22). The pet lives left or right of the icons (the
user's setting; "left" exists only with centred icons). Which zone it takes, first that holds:
1. the chosen side, when it has room for the widest scene (the needs-permission scene: 112
   cells of the full pet, 84 of the compact one, at the pet's scale; on a vertical taskbar,
   where that scene is played over the icons, the pet's own frame along the taskbar);
2. the other side, when that one has;
3. neither has: the pet stays where it is (on the chosen side when it is not placed yet), as
   long as that zone is 24 px or more;
4. else the side that still has 24 px;
5. no zone of 24 px on either side: no pet (it comes back when there is room).

**Size.** There are two pets with the same clips: full (52×38 frame) and compact (39×28, made from
the full one by `tools/compact_atlas.py`). The app picks the biggest that fits the taskbar's
thickness, at the largest integer scale up to the UI scale (1 at 100 %, 2 at 150–249 %):
- horizontal taskbar: the frame's height minus 3 empty rows above the head fits the height (default
  48 px → full; small 32 px → compact);
- vertical taskbar: the frame's whole width plus 4 px on each side fits the width (48 px → compact).

**Vertical taskbar** (left or right). The pet faces the desktop and stands at the bottom of its
zone (above or below the icons). Instead of walking it **hops** up and down the zone (crouch, arc,
land; ~0.8 frame heights per hop), and goes home the same way. `done` jumps higher (the room above
is used). In **needs permission** the second pet comes out of the taskbar icons:
1. the three icons nearest to the pet on the side of the nearest one (fewer if there are fewer);
2. it rises from behind the farthest of them, hops from icon to icon (standing on each), and the
   last hop goes from the nearest icon onto the pet's head; with no icons it drops in from the end
   of the taskbar;
3. both squash at the impact, the laptop is gone; the pet looks around (`error` frames) with the
   second pet standing on its head, a contact shadow under its feet (shade colours);
4. the second pet hops back up the same icons and goes behind the first one.
Icon positions come from the taskbar each time, so the path follows however many icons there are.
The second pet is drawn in its own click-through window over the icons.

**Knocked away.** When a new taskbar icon takes the pet's place (the taskbar has more buttons than
before and the pet's zone shrinks from the icon side only, by at most four frame lengths, past a
quarter of the frame), the icon knocks it away:
the `knocked` clip (hit, tumbles away from the icon, lands on its side, lies a moment, sits up,
stands, shakes the dust off; ~1.6 s, per-frame offsets `dx` along the taskbar). It interrupts
whatever was playing, the laptop is gone, and the pet then carries on with its state (back to work:
`working_intro`, then `typing`). A whole re-layout (the taskbar moving) never knocks. On a vertical
taskbar it tumbles in place. A scene in progress stops when the taskbar turns horizontal or the
pet's size changes.

**macOS** uses the same rules where its bar behaves like the taskbar: the Dock is the taskbar and its
icons are the taskbar icons (walking or hopping, knocked away, the needs-permission scene); the top
bar's status items act as icons. Places and sizes: docs/macos.md §1–4.

### 5.5 Pet themes
Setting: **Default**, **New Year** or **Automatic** (New Year from 15 December to 15 January).
New Year uses its own atlas with the same clips, each dressed in a knitted beanie and a red-green
striped scarf, plus:
- `hat_fall`: in the idle state only, 3–6 min (random) after the pet became idle and every 3–6 min
  while it stays idle: the beanie slides off, the pet looks at it, squats and puts it back on
  (~2.4 s).
- snow: a few pixels slowly falling around the pet all the time, whatever it does (drawn by the
  app, behind the pet; moved every 60 ms: 3–7 pet pixels a second down, now and then one device
  pixel sideways; after a pause it goes on from where it stopped): white `#F2F2F2` on a dark taskbar; on a light one (Windows light mode)
  two blue-greys at 2×2 pet pixels, `#6F87A8` for far flakes and `#4F6A8F` for near (faster)
  ones, so they show (a light taskbar is about `#DADDD6`).
- on a light taskbar the pet's pale colours would vanish too, so they are swapped while drawing
  (the atlases do not change; a dark taskbar keeps the originals): white `#F2F2F2` (the pompom
  and the cuff) becomes `#DCE2E8` with a `#9AA3AD` outline where it meets the background, the
  pale grey `#E6E6E6` ("Zzz", dust) `#7A7A7A`, the yellow confetti `#F5C04A` `#D9A21B`.
- in `done` the beanie flies up with the jump; asleep it covers the eyes; it never covers an arm
  raised beside the head;
- in `knocked` the beanie flies off at the hit and lands beside the pet; the pet picks it up and
  puts it back on, and the scarf flutters while it tumbles and shakes (~2.1 s).

### 5.6 Transitions (always played to the end, ≤ ~1.4 s: `working_intro` is 1.33 s)

| From → to | Played in between |
|---|---|
| no laptop → working / needs permission | `working_intro` (pulls the laptop out) |
| working → needs permission | nothing: the scene starts from typing |
| needs permission → working (approved) | nothing: straight into `typing` |
| laptop held → anything without it | `working_outro` (puts it away) |
| awake → sleeping | `lie_down` |
| sleeping → awake | `wake_up` |
| away from home → state that stands still | walks home, turns to the front (hops on a side taskbar) |
| a new taskbar icon takes its place | `knocked`, then on with the current state |

### 5.7 Menu and start with the system
- **The menu's names are the same on both systems** (one key in `shared/i18n` for one thing): Position,
  Pet theme, Language, Start with the system, Check for updates, Quit. Only what one system alone has gets a
  name of its own (macOS: the Dock and the menu bar as positions, "Allow Accessibility…", "Move Clawdy to
  Applications…"). Decided 2026-12-22.
- **Start with the system is on by default** (decided 2026-12-22 for macOS too). Windows: the installer's
  ticked task; a silent update keeps the user's choice. macOS: the first start of an installed copy (not a
  development build, not from a download or the disk image, not a demo) switches the login item on once and
  remembers that. After that it is the user's: the app never switches it on again, and an item switched
  off in System Settings stays off.

## 6. Claude Desktop chats and Design (not Claude Code)

Claude Desktop does not expose chat state to other apps (its web content is not in the
accessibility tree unless a screen reader is on). Sources:
- **Windows (implemented):** Claude Desktop's toast notifications ("Task complete", "Questions",
  "Permission requests"; the user must keep them on in Claude → Settings → Notifications). Windows
  stores shown toasts in `%LOCALAPPDATA%\Microsoft\Windows\Notifications\wpndatabase.db` (SQLite,
  WAL). Clawdy opens it **read-only** through the system `winsqlite3.dll` every 3 s and reads only rows
  of the handler `Claude_<publisher>!Claude` (or `com.squirrel.AnthropicClaude.…`, a per-user
  install), newer than the last seen `ArrivalTime` (FILETIME).
  - Each new toast → a session `host = "desktop-chat"`, `session_id = "desktop-chat:<title>"`, state
    `waiting`, `since` = arrival time. Title = first `<text>` of the toast unless it is just "Claude",
    else the second `<text>` (shortened).
  - When the Claude Desktop window comes to the foreground, all `desktop-chat` sessions are cleared
    (the user has seen them). There is no `working` state for chats (toasts only arrive at the end).
  - Undocumented store: if the schema changes, the feature stays off silently. A store that is
    busy or not there yet (at sign-in) is asked again every 30 s; without `winsqlite3.dll` the
    feature is off for good. Titles stay in memory: never written to disk or logs.
  - `UserNotificationListener` was rejected: it needs package identity (MSIX / sparse package).
- **macOS (implemented 2026-12-18, needs the Accessibility permission):** Claude Desktop's web
  content joins the accessibility tree when Clawdy sets `AXManualAccessibility` on its app element
  (docs/macos.md §6). Every 2 s, only while Claude Desktop runs, a background thread reads the open
  chat: a reply is in progress while the composer shows the **"Stop response"** button; the title
  is the label of the "‹title›, rename session" button. The labels are matched in every language
  Claude Desktop ships: Clawdy reads them from Claude Desktop's own translations
  (`Contents/Resources/ion-dist.asar`, `i18n/*.json`, by Claude's message ids) when it starts.
  Claude Desktop is found by its exact bundle id, not its folder name (its nested helper apps have
  their own ids). Every Claude Desktop window is read (one chat each; windows on another Space,
  such as a full-screen one, come from the app's children, not `AXWindows`). The open chat only: Claude Desktop
  exposes nothing about the others (checked 2026-12-18: a reply running in a chat that is not open
  changes nothing in the tree, sidebar included).
  - "Stop response" appears → session `desktop-chat:<title>` → `working` (the pet types).
  - It goes away → `waiting` from now until the chat's next reply, as a console session after
    `Stop` (the user chose this over the Windows rule: a chat waits like a console does, even when
    Claude Desktop is in front, and is not cleared when it comes to the front).
  - Another chat opened while a reply runs → that session is dropped (its end is not seen).
  - Claude Desktop quits → its chats are dropped, as a console session whose process ended.
  - Titles stay in memory: never written to disk or logs.
- Possible fallback (not implemented): Claude Desktop process activity → aggregate `working`.

Opening: the Claude Desktop window is brought forward. (`claude://claude.ai/chat/{conversation-id}`
would open the chat itself; not built, since neither source gives the conversation's id.)

## 7. Updates
The apps update themselves from the project's GitHub Releases (`releases/latest`: no drafts, no
pre-releases). Only installed copies update; a development build never does.

- **When:** right after the app starts, then every 24 h while it runs (15 min after a check, or
  a download it started, that failed). A newer release found this way is downloaded and
  installed at once, without asking.
- **Menu:** "Check for updates" checks now. If a newer release exists the item becomes
  "Update to X.Y.Z" (installs on click); a bubble says the result: "Clawdy X.Y.Z is available",
  "Clawdy is up to date" or "Could not check for updates" (also when the download or the
  install failed). While a check or a download runs the item reads "Checking for updates…" and
  is disabled.
- **Version:** the release tag `vX.Y.Z` is the app's version (CI refuses a tag that differs from
  the version in the source). Newer = higher X.Y.Z.
- **Download:** the release asset named like the platform's installer (Windows:
  `Clawdy-Setup-X.Y.Z.exe` into the temp folder; macOS: `Clawdy-X.Y.Z-macOS.zip`, a `ditto` zip
  of `Clawdy.app`, into a new folder next to the app); its size and its SHA-256 (GitHub
  publishes one for every asset; without it no update) must match, else nothing is installed.
  The shared part (version, asset, URL check) is `core::release`.
- **Install (Windows):** the installer runs silently, stops the app, keeps the user's autostart
  choice, merges the hooks and starts the app again.
- **Install (macOS):** the zip is unpacked with `ditto`; the new `Clawdy.app` must pass
  `codesign --verify --deep --strict`, and when the running app has a team identifier
  (Developer ID) the new one must have the same. The running app and the new one change places
  in one step (same volume: `renamex_np` with `RENAME_SWAP`, so there is never a moment without
  an app), the new one is started with `open` and the old one quits; the next start deletes the folder. Login item,
  hooks (same helper path) and, with the same signing certificate, the Accessibility permission stay. The
  manual download is `Clawdy-X.Y.Z.dmg` (the app and a link to Applications).
- **Network:** one HTTPS request to `api.github.com` per check (no data about the user or Claude
  is sent); failures are silent apart from the bubble after a manual check.
