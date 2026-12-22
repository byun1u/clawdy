//! Session model (docs/PROTOCOL.md §4–5), shared by both apps. The `Store` is pure logic: the
//! apps feed it events and the time. Two things here read the system: `InterruptWatch` reads the
//! end of transcript files, and `Event::parse` reads the clock (`future_limit`).

use std::collections::HashMap;

use serde_json::Value;

/// A session that says "working" but sent nothing for this long is treated as not working: an
/// interrupted turn (Esc) sends no `Stop`.
pub const STALE_WORKING_MS: u64 = 10 * 60 * 1000;
/// A turn at least this long earns the "done" celebration when it ends.
pub const DONE_MIN_WORK_MS: u64 = 2 * 60 * 1000;

/// One helper → app message (PROTOCOL §2).
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub event: String,
    pub session_id: String,
    pub cwd: Option<String>,
    pub notification_type: Option<String>,
    pub host: String,
    pub claude_pid: Option<u32>,
    /// The subagent the hook ran in (PROTOCOL §2 `agent`); None: the main agent.
    pub agent: Option<String>,
    /// Which tool call a tool event or a permission request is about (PROTOCOL §2 `tool`).
    pub tool: Option<String>,
    /// The session's transcript file (PROTOCOL §2), to notice an interrupted turn.
    pub transcript: Option<String>,
    /// The terminal pane the session runs in (PROTOCOL §2 `term`), to bring it forward.
    pub term: Term,
    pub ts: u64,
}

/// Where a session's terminal pane is (PROTOCOL §2 `term`); empty fields: unknown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Term {
    pub tty: Option<String>,
    pub tmux_pane: Option<String>,
    /// `TMUX`: the tmux server's socket, its pid and the session (`/tmp/tmux-501/default,123,0`).
    pub tmux: Option<String>,
    pub wezterm_pane: Option<String>,
    pub kitty_window_id: Option<String>,
    pub kitty_listen_on: Option<String>,
    pub wt_session: Option<String>,
}

impl Term {
    fn parse(v: &Value) -> Term {
        let s = |k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty() && s.len() < 512)
                .map(str::to_owned)
        };
        Term {
            tty: s("tty"),
            tmux_pane: s("tmux_pane"),
            tmux: s("tmux"),
            wezterm_pane: s("wezterm_pane"),
            kitty_window_id: s("kitty_window_id"),
            kitty_listen_on: s("kitty_listen_on"),
            wt_session: s("wt_session"),
        }
    }

    fn is_empty(&self) -> bool {
        *self == Term::default()
    }
}

impl Event {
    pub fn parse(line: &str) -> Option<Event> {
        let v: Value = serde_json::from_str(line).ok()?;
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        Some(Event {
            event: s("event")?,
            session_id: s("session_id")?,
            cwd: s("cwd"),
            notification_type: s("notification_type"),
            host: s("host").unwrap_or_else(|| "cli".into()),
            // a number too big for a process id is none, not another process's id
            claude_pid: v
                .get("claude_pid")
                .and_then(Value::as_u64)
                .and_then(|p| u32::try_from(p).ok()),
            agent: s("agent").filter(|a| !a.is_empty() && a.len() < 128),
            tool: s("tool").filter(|t| !t.is_empty() && t.len() <= 32),
            transcript: s("transcript").filter(|t| transcript_allowed(t)),
            term: v.get("term").map(Term::parse).unwrap_or_default(),
            // a time from the future would make every real event after it look old
            ts: v.get("ts").and_then(Value::as_u64)?.min(future_limit()),
        })
    }
}

/// The `tool` of a tool event or a permission request (PROTOCOL §2), made by the hook helpers
/// from the hook's input: 16 hex digits, a hash of its `tool_name` and `tool_input`. Claude
/// Code gives a `PermissionRequest` no id of its tool call, but the same name and input as that
/// call's `PreToolUse` and `PostToolUse` (checked, 2.1.354): the same `tool`. Except when the
/// answer changes the input (`AskUserQuestion`, 2.1.355): see `beside_the_request`. None when
/// the input names no tool. Nothing of the input can be read back from it.
pub fn tool_key(hook: &Value) -> Option<String> {
    let name = hook.get("tool_name").and_then(Value::as_str)?;
    let input = hook.get("tool_input").map_or(0, value_hash);
    let h = fnv(fnv(FNV_START, name.as_bytes()), &input.to_le_bytes());
    Some(format!("{h:016x}"))
}

/// FNV-1a, 64 bits.
const FNV_START: u64 = 0xcbf2_9ce4_8422_2325;

fn fnv(mut h: u64, bytes: &[u8]) -> u64 {
    for b in bytes {
        h = (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// A hash of a JSON value. An object's entries count in any order (their hashes are added):
/// the same input written with its keys in another order is the same input.
fn value_hash(v: &Value) -> u64 {
    let part = |h: u64, x: &Value| fnv(h, &value_hash(x).to_le_bytes());
    match v {
        Value::Null => fnv(FNV_START, b"n"),
        Value::Bool(b) => fnv(FNV_START, if *b { b"t" } else { b"f" }),
        Value::Number(n) => fnv(fnv(FNV_START, b"#"), n.to_string().as_bytes()),
        Value::String(s) => fnv(fnv(FNV_START, b"\""), s.as_bytes()),
        Value::Array(a) => a.iter().fold(fnv(FNV_START, b"["), part),
        Value::Object(o) => {
            let sum = o.iter().fold(0u64, |sum, (k, x)| {
                sum.wrapping_add(part(fnv(FNV_START, k.as_bytes()), x))
            });
            fnv(fnv(FNV_START, b"{"), &sum.to_le_bytes())
        }
    }
}

/// A transcript path the app may read (PROTOCOL §2): a `.jsonl` file in a project folder of a
/// Claude `projects` folder (`…/projects/<project>/<session>.jsonl`, wherever Claude's folder is:
/// `~/.claude` or `CLAUDE_CONFIG_DIR`), absolute, on this computer, with no `..`, so whatever
/// writes to the pipe cannot make the app read other files.
pub fn transcript_allowed(path: &str) -> bool {
    let p = path.replace('\\', "/");
    let parts: Vec<&str> = p.split('/').collect();
    // a local path only: a network one (`\\server\share\…`, `\\wsl$\…`, `\\?\UNC\…`) can keep
    // the app's own thread waiting for a server that does not answer
    let absolute = p.starts_with('/') && !p.starts_with("//")
        || p.get(1..3) == Some(":/") && p.as_bytes()[0].is_ascii_alphabetic();
    absolute
        && p.ends_with(".jsonl")
        && parts.len() >= 3
        && parts[parts.len() - 3] == "projects"
        && !parts.contains(&"..")
}

/// The marker Claude Code writes as a user entry when the user interrupts a turn.
const INTERRUPTED: &str = "[Request interrupted by user";

/// An interruption marker found in a transcript.
struct Mark {
    /// Its own name: its `uuid`, else its `timestamp`, else its text. The same marker read
    /// twice is one interruption (`InterruptWatch`).
    name: String,
    /// When Claude Code wrote it (its `timestamp`, Unix ms), if it says.
    at: Option<u64>,
}

/// The interruption marker, when it is the newest user entry in `tail`, the end of a transcript
/// (JSON lines; the first may be cut): the turn was stopped by the user and no hook said so
/// (PROTOCOL §1). Tool results and meta entries are not the user's. None otherwise.
fn interruption(tail: &str) -> Option<Mark> {
    for line in tail.lines().rev() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v.get("type").and_then(Value::as_str) != Some("user")
            || v.get("isMeta").and_then(Value::as_bool) == Some(true)
        {
            continue;
        }
        let content = v.get("message").and_then(|m| m.get("content"));
        let text = match content {
            Some(Value::String(s)) => s.as_str(),
            Some(Value::Array(items)) => {
                if items
                    .iter()
                    .any(|i| i.get("type").and_then(Value::as_str) == Some("tool_result"))
                {
                    continue;
                }
                items
                    .iter()
                    .find_map(|i| i.get("text").and_then(Value::as_str))
                    .unwrap_or("")
            }
            _ => continue,
        };
        if !text.starts_with(INTERRUPTED) {
            return None;
        }
        let name = ["uuid", "timestamp"]
            .iter()
            .find_map(|k| v.get(*k).and_then(Value::as_str));
        return Some(Mark {
            name: name.unwrap_or(text).to_owned(),
            at: v.get("timestamp").and_then(Value::as_str).and_then(iso_ms),
        });
    }
    None
}

/// Unix ms of a UTC time as Claude Code writes it in a transcript (`2026-12-17T09:55:33.304Z`).
fn iso_ms(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() < 20
        || !s.ends_with('Z')
        || (b[4], b[7], b[10], b[13], b[16]) != (b'-', b'-', b'T', b':', b':')
    {
        return None;
    }
    let number = |digits: &str| -> Option<i64> {
        let all_digits = !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit());
        all_digits.then(|| digits.parse().ok())?
    };
    let n = |r: std::ops::Range<usize>| number(s.get(r)?);
    let (y, mo, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let (h, mi, sec) = (n(11..13)?, n(14..16)?, n(17..19)?);
    if y < 1970
        || !(1..=12).contains(&mo)
        || !(1..=31).contains(&d)
        || h > 23
        || mi > 59
        || sec > 60
    {
        return None;
    }
    // the fraction of a second, however many digits it has: its first three are the ms
    let ms = match s.get(19..s.len() - 1)? {
        "" => 0,
        fraction => {
            let digits = fraction.strip_prefix('.')?;
            number(digits)?;
            let first: String = digits.chars().chain("00".chars()).take(3).collect();
            number(&first)?
        }
    };
    // days since 1970-01-01, the year counted from March (the leap day falls at its end)
    let (y, m) = if mo <= 2 {
        (y - 1, mo + 9)
    } else {
        (y, mo - 3)
    };
    let (era, yoe) = (y / 400, y % 400);
    let doy = (153 * m + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    u64::try_from(((days * 24 + h) * 60 + mi) * 60_000 + sec * 1000 + ms).ok()
}

/// How much of a transcript's end is read to find the newest user entry.
const TRANSCRIPT_TAIL: u64 = 16 * 1024;

/// Notices interrupted turns (PROTOCOL §1): call `check` every 2 s. A transcript is read only
/// when it changed since the last look (`seen`: its modification time), and only its last 16 KB.
/// Nothing of it is kept but the name of the marker a session was stopped for (`handled`).
#[derive(Default)]
pub struct InterruptWatch {
    seen: HashMap<String, std::time::SystemTime>,
    /// The marker each session was last stopped for (`interruption`), until the session is
    /// gone. At the next prompt (or a `/compact`) the session works again while that marker is
    /// still the newest user entry on disk: read again, it is not a new interruption, and the
    /// turn that just started is not stopped.
    handled: HashMap<String, String>,
}

/// A marker written this long before the session began to work or to ask is an old one: of an
/// earlier turn, found again in a session resumed, or after the app was started anew (nothing
/// is in `handled` then). The margin is for a hook event that comes a moment after the marker
/// it belongs to (hooks run on their own).
const OLD_MARK_MS: u64 = 10_000;

impl InterruptWatch {
    pub fn check(&mut self, store: &mut Store) {
        let working = store.working_transcripts();
        self.seen
            .retain(|id, _| working.iter().any(|(w, _, _)| w == id));
        self.handled.retain(|id, _| store.knows(id));
        for (id, path, since) in working {
            let Some(modified) = std::fs::metadata(&path).and_then(|m| m.modified()).ok() else {
                continue;
            };
            if self.seen.insert(id.clone(), modified) == Some(modified) {
                continue;
            }
            if let Some(mark) = read_tail(&path).and_then(|t| interruption(&t))
                && self.handled.get(&id) != Some(&mark.name)
                && mark.at.is_none_or(|at| at + OLD_MARK_MS >= since)
            {
                store.interrupt(&id);
                self.handled.insert(id, mark.name);
            }
        }
    }
}

fn read_tail(path: &str) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(TRANSCRIPT_TAIL)))
        .ok()?;
    let mut buf = Vec::with_capacity(TRANSCRIPT_TAIL as usize);
    f.take(TRANSCRIPT_TAIL).read_to_end(&mut buf).ok()?;
    // the cut may fall inside a character: keep what decodes
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// The latest event time accepted: now plus a little clock skew.
fn future_limit() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(u64::MAX, |d| d.as_millis() as u64 + 5_000)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionState {
    Idle,
    Working,
    Waiting,
    Attention,
}

#[derive(Clone, Debug)]
pub struct Session {
    pub cwd: Option<String>,
    pub host: String,
    pub pid: Option<u32>,
    pub state: SessionState,
    /// When the session started waiting for the user (Waiting / Attention).
    pub since: u64,
    /// The turn ended with an error (`StopFailure`); the session counts as waiting.
    pub error: bool,
    /// Claude is compacting the conversation (`PreCompact` until the next event).
    pub compacting: bool,
    /// Start of the current working stretch (for the "done" celebration).
    working_since: Option<u64>,
    /// The compaction going on began outside a turn (`PreCompact` in an idle session):
    /// `PostCompact` ends it there. After a refused request (`Attention`) the turn goes on.
    idle_before_compact: bool,
    last_ts: u64,
    /// The transcript file, to notice an interrupted turn (PROTOCOL §1).
    transcript: Option<String>,
    /// The terminal pane, as the latest event said.
    pub term: Term,
    /// A tool is running: `PreToolUse` came and no event since.
    tool_running: bool,
    /// Who asked, while the session waits for an answer (`Attention`): a subagent's id, or
    /// None for the main agent (PROTOCOL §4 "who asked").
    asked_by: Option<String>,
    /// The tool call the request is about (PROTOCOL §2 `tool`), when the helper says.
    asked_tool: Option<String>,
    /// When the latest request came.
    asked_at: u64,
    /// The one who asked is a subagent in the background: its request stands when the main
    /// agent's turn ends (PROTOCOL §4).
    asked_in_background: bool,
    /// The main agent's turn is over while a subagent's request stands: since when the session
    /// waits for the user. It waits since then again when the request ends.
    waits_since: Option<u64>,
    /// The tool calls running now: who runs it (None: the main agent), its `tool`, and when its
    /// `PreToolUse` came. Only from helpers that send `tool`.
    flight: Vec<(Option<String>, String, u64)>,
    /// When each subagent was first heard of, until its `SubagentStop`.
    heard: Vec<(String, u64)>,
}

/// At most this many running tool calls and subagents are remembered for a session.
const MAX_FLIGHT: usize = 64;
const MAX_HEARD: usize = 32;
/// A tool call started this soon after a request, by the one who asked, is of the same message
/// (Claude Code starts them one after another, 0.1-0.25 s apart), not what it does after a
/// refusal: that takes the user's answer and a new reply of the model (PROTOCOL §4).
const SAME_MESSAGE_MS: u64 = 2_000;

impl Session {
    /// Short display name: the last folder of `cwd`.
    pub fn title(&self) -> String {
        if self.host == "desktop-chat" {
            // a Claude Desktop chat: `cwd` holds the chat's title, slashes and all
            if let Some(t) = self.cwd.as_deref().filter(|t| !t.is_empty()) {
                return t.to_owned();
            }
        }
        self.cwd
            .as_deref()
            .and_then(|c| c.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next())
            .filter(|s| !s.is_empty())
            .unwrap_or("Claude")
            .to_owned()
    }

    /// The event is no answer to the request the session waits for (`Attention`): it comes
    /// from someone else, or it is about another tool call of the one who asked (several at
    /// once, PROTOCOL §4).
    fn beside_the_request(&self, e: &Event) -> bool {
        if self.asked_by != e.agent {
            return true;
        }
        let (Some(asked), Some(tool)) = (&self.asked_tool, &e.tool) else {
            return false;
        };
        let same_message = e.ts.saturating_sub(self.asked_at) < SAME_MESSAGE_MS;
        match e.event.as_str() {
            "PreToolUse" => same_message,
            // A call nobody started is the asked one, its input changed by the answer. Not so
            // soon after the request: the end of a quick call can come before its own start
            // (each hook is a process of its own), and that start is then dropped as late.
            "PostToolUse" | "PostToolUseFailure" => {
                asked != tool && (same_message || self.running(&e.agent, tool).is_some())
            }
            _ => false,
        }
    }

    /// Where in `flight` the call `tool` of `agent` is.
    fn running(&self, agent: &Option<String>, tool: &str) -> Option<usize> {
        self.flight
            .iter()
            .position(|(who, what, _)| who == agent && what == tool)
    }

    /// The call is over: it is not in `flight` any more.
    fn ended(&mut self, agent: &Option<String>, tool: &str) {
        if let Some(i) = self.running(agent, tool) {
            self.flight.remove(i);
        }
    }

    /// Keeps `flight` and `heard` up to date.
    fn note(&mut self, e: &Event) {
        if let Some(agent) = &e.agent
            && !self.heard.iter().any(|(a, _)| a == agent)
        {
            if self.heard.len() >= MAX_HEARD {
                self.heard.remove(0);
            }
            self.heard.push((agent.clone(), e.ts));
        }
        match (e.event.as_str(), &e.tool) {
            ("PreToolUse", Some(tool)) => {
                if self.flight.len() >= MAX_FLIGHT {
                    self.flight.remove(0);
                }
                self.flight.push((e.agent.clone(), tool.clone(), e.ts));
            }
            ("PostToolUse" | "PostToolUseFailure", Some(tool)) => {
                self.ended(&e.agent, tool);
            }
            ("SubagentStop", _) => {
                if let Some(agent) = &e.agent {
                    self.heard.retain(|(a, _)| a != agent);
                    self.flight.retain(|f| f.0.as_ref() != Some(agent));
                }
            }
            // the main agent's turn began or ended: none of its calls is running
            ("UserPromptSubmit" | "Stop" | "StopFailure", _) if e.agent.is_none() => {
                self.flight.retain(|f| f.0.is_some());
            }
            _ => {}
        }
    }

    /// The subagent runs in the background: no tool call of the main agent has been running
    /// since before it was first heard of. One the main agent waits for runs inside such a
    /// call (PROTOCOL §4).
    fn in_background(&self, agent: &str) -> bool {
        let first = self.heard.iter().find(|(a, _)| a == agent).map(|h| h.1);
        !self
            .flight
            .iter()
            .any(|f| f.0.is_none() && first.is_none_or(|first| f.2 < first))
    }

    fn is_working(&self, now: u64) -> bool {
        // a tool in flight (a long build or test run sends nothing until it ends) keeps it
        // working while its process lives (dead ones are dropped by `retain_alive`)
        self.state == SessionState::Working
            && (now.saturating_sub(self.last_ts) < STALE_WORKING_MS
                || self.pid.is_some()
                    && (self.tool_running || self.flight.iter().any(|f| f.0.is_none())))
    }
}

/// Played once when an event happens (PROTOCOL §5.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OneShot {
    Done,
    Error,
}

/// The newest wait, which drives the reminder ladder (PROTOCOL §5.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wait {
    /// When the newest waiting/needs-permission session started waiting.
    pub newest: u64,
    /// When the longest-waiting session started waiting.
    pub oldest: u64,
    /// Any session needs a permission / an answer.
    pub attention: bool,
    pub count: usize,
}

/// At most this many sessions are kept (PROTOCOL §3).
const MAX_SESSIONS: usize = 256;
/// How long an ended session is remembered (late async hook events).
const ENDED_MEMORY_MS: u64 = 10 * 60 * 1000;

#[derive(Default)]
pub struct Store {
    sessions: HashMap<String, Session>,
    /// Sessions that ended, with the time: late events from them are ignored.
    ended: HashMap<String, u64>,
    /// Time of the last hook event of any kind ("activity", PROTOCOL §5.1).
    pub last_event: u64,
}

impl Store {
    /// Applies one event; returns a one-shot animation to play, if the event earns one.
    pub fn apply(&mut self, e: &Event) -> Option<OneShot> {
        self.last_event = self.last_event.max(e.ts);
        if e.event == "SessionEnd" {
            self.sessions.remove(&e.session_id);
            self.ended
                .retain(|_, t| e.ts.saturating_sub(*t) < ENDED_MEMORY_MS);
            if self.ended.len() < MAX_SESSIONS {
                self.ended.insert(e.session_id.clone(), e.ts);
            }
            return None;
        }
        if self.ended.get(&e.session_id).is_some_and(|&t| e.ts <= t) {
            return None; // a late event of a session that has already ended
        }
        let known = self.sessions.get(&e.session_id);
        let current = known.map(|s| s.state);
        let asking = known.filter(|s| s.state == SessionState::Attention);
        // The session waits for an answer to a request: someone else's work beside it (the
        // main agent's or another subagent's), and the end of another tool call of the one
        // who asked, are no answer (PROTOCOL §4 "who asked").
        let beside_a_request = asking.is_some_and(|s| s.beside_the_request(e));
        // The main agent's turn is over and a subagent's request stands: when it ends the
        // session waits for the user again, since when it did.
        let turn_over = asking.and_then(|s| s.waits_since);
        // A background subagent's request stands through the main agent's `Stop`.
        let stands = asking.is_some_and(|s| s.asked_by.is_some() && s.asked_in_background)
            && e.agent.is_none()
            && matches!(e.event.as_str(), "Stop" | "StopFailure");
        let next = match e.event.as_str() {
            "SessionStart" => None,
            // Only a new prompt starts a new turn.
            "UserPromptSubmit" => Some(SessionState::Working),
            // Tool and subagent activity keeps a turn going, but must not wake a session that is
            // already waiting for the user: background subagents and late async hooks can still
            // report after `Stop`.
            "PreToolUse" | "PostToolUse" | "PostToolUseFailure" | "SubagentStart"
            | "SubagentStop" | "PreCompact" => match current {
                Some(SessionState::Waiting) => None,
                _ if beside_a_request => None,
                _ if turn_over.is_some() => Some(SessionState::Waiting),
                _ => Some(SessionState::Working),
            },
            // The compaction is over. In the middle of a turn the turn goes on; one started at
            // the prompt (`/compact`) ends where it began, with nothing running.
            "PostCompact" => match current {
                Some(SessionState::Waiting) => None,
                _ if beside_a_request => None,
                _ if known.is_some_and(|s| s.idle_before_compact) => Some(SessionState::Idle),
                _ => Some(SessionState::Working),
            },
            "PermissionRequest" => Some(SessionState::Attention),
            "Notification" => match e.notification_type.as_deref() {
                Some("permission_prompt" | "elicitation_dialog") => Some(SessionState::Attention),
                _ => return None,
            },
            "Stop" | "StopFailure" if stands => None,
            "Stop" | "StopFailure" => Some(SessionState::Waiting),
            _ => return None,
        };

        if !self.sessions.contains_key(&e.session_id) && self.sessions.len() >= MAX_SESSIONS {
            // a flood of made-up sessions: forget the one quiet for longest (PROTOCOL §3)
            if let Some(oldest) = self
                .sessions
                .iter()
                .min_by_key(|(_, s)| s.last_ts)
                .map(|(id, _)| id.clone())
            {
                self.sessions.remove(&oldest);
            }
        }
        let s = self
            .sessions
            .entry(e.session_id.clone())
            .or_insert_with(|| Session {
                cwd: None,
                host: e.host.clone(),
                pid: None,
                state: SessionState::Idle,
                since: e.ts,
                error: false,
                compacting: false,
                working_since: None,
                idle_before_compact: false,
                last_ts: 0,
                transcript: None,
                term: Term::default(),
                tool_running: false,
                asked_by: None,
                asked_tool: None,
                asked_at: 0,
                asked_in_background: false,
                waits_since: None,
                flight: Vec::new(),
                heard: Vec::new(),
            });
        if e.ts < s.last_ts {
            return None; // hooks run asynchronously: ignore a late, older event
        }
        s.last_ts = e.ts;
        if s.state == SessionState::Attention
            && !beside_a_request
            && matches!(
                e.event.as_str(),
                "PreToolUse" | "PostToolUse" | "PostToolUseFailure"
            )
            && let Some(asked) = s.asked_tool.take()
        {
            // the request is answered: its call ran (under another `tool` when the answer
            // changed its input) or was refused, which no event says
            s.ended(&e.agent, &asked);
        }
        s.note(e);
        s.tool_running = e.event == "PreToolUse";
        if e.cwd.is_some() {
            s.cwd.clone_from(&e.cwd);
        }
        if e.claude_pid.is_some() {
            s.pid = e.claude_pid;
        }
        if e.transcript.is_some() {
            s.transcript.clone_from(&e.transcript);
        }
        if !e.term.is_empty() {
            s.term.clone_from(&e.term);
        }
        s.host.clone_from(&e.host);

        if stands {
            // the turn is over, the request is not: the session goes on asking, and waits for
            // the user since now once the request ends
            s.waits_since.get_or_insert(e.ts);
            s.compacting = false;
            s.working_since = None;
            s.error = e.event == "StopFailure";
            return s.error.then_some(OneShot::Error);
        }
        let state = next?;
        let mut shot = None;
        s.idle_before_compact = e.event == "PreCompact" && s.state == SessionState::Idle;
        match state {
            SessionState::Working => {
                if s.state != SessionState::Working {
                    s.working_since = Some(e.ts);
                }
                s.error = false;
                s.compacting = e.event == "PreCompact";
                s.waits_since = None;
            }
            SessionState::Waiting | SessionState::Attention => {
                let was_waiting =
                    matches!(s.state, SessionState::Waiting | SessionState::Attention);
                let escalated =
                    state == SessionState::Attention && s.state == SessionState::Waiting;
                // the session already waits for the user (its turn is over)
                let waited = (s.state == SessionState::Waiting).then_some(s.since);
                if !was_waiting || escalated {
                    s.since = e.ts;
                }
                // who asks, and about which tool call: the request itself says; a
                // notification about a request already known (it comes some 6 s later) names
                // nobody new
                if state == SessionState::Attention
                    && (e.event == "PermissionRequest" || s.state != SessionState::Attention)
                {
                    s.asked_by.clone_from(&e.agent);
                    s.asked_at = e.ts;
                    s.asked_tool = e.tool.clone().filter(|_| e.event == "PermissionRequest");
                    // told apart only with a helper that names tool calls (`flight`)
                    s.asked_in_background =
                        e.tool.is_some() && e.agent.as_deref().is_some_and(|a| s.in_background(a));
                    if s.state != SessionState::Attention {
                        // a subagent asks in a session whose turn is over: a background one
                        s.waits_since = waited.filter(|_| e.agent.is_some());
                    }
                }
                if state == SessionState::Waiting {
                    // a request that stood after the turn's end is over: waiting since then
                    if let Some(since) = turn_over.filter(|_| !e.event.starts_with("Stop")) {
                        s.since = since;
                    }
                    s.waits_since = None;
                }
                if e.event == "StopFailure" {
                    s.error = true;
                    shot = Some(OneShot::Error);
                } else if e.event == "Stop" {
                    s.error = false;
                    let worked = s.working_since.map_or(0, |w| e.ts.saturating_sub(w));
                    if s.state == SessionState::Working && worked >= DONE_MIN_WORK_MS {
                        shot = Some(OneShot::Done);
                    }
                }
                s.compacting = false;
                s.working_since = None;
            }
            SessionState::Idle => {
                s.compacting = false;
                s.working_since = None;
                s.waits_since = None;
            }
        }
        s.state = state;
        shot
    }

    /// The sessions whose turn the user can stop with no hook saying so, each with its
    /// transcript (a session without one is left out): working ones (Esc) and those that ask
    /// for a permission (the tool call rejected). `InterruptWatch` looks for an interruption in
    /// them (PROTOCOL §1). The third value: when the session began to work, or to ask.
    pub fn working_transcripts(&self) -> Vec<(String, String, u64)> {
        self.sessions
            .iter()
            .filter(|(_, s)| matches!(s.state, SessionState::Working | SessionState::Attention))
            .filter_map(|(id, s)| {
                let since = match s.state {
                    SessionState::Working => s.working_since.unwrap_or(s.last_ts),
                    _ => s.since,
                };
                Some((id.clone(), s.transcript.clone()?, since))
            })
            .collect()
    }

    /// A followed session has a Claude Code process (alive as of the last `retain_alive`).
    pub fn has_process(&self) -> bool {
        self.sessions.values().any(|s| s.pid.is_some())
    }

    /// A session with this id is followed.
    pub fn knows(&self, session_id: &str) -> bool {
        self.sessions.contains_key(session_id)
    }

    /// The user interrupted the session's turn: a session that works or asks for a permission
    /// becomes idle (no reminders, PROTOCOL §1). Any other session stays as it is.
    pub fn interrupt(&mut self, session_id: &str) {
        if let Some(s) = self
            .sessions
            .get_mut(session_id)
            .filter(|s| matches!(s.state, SessionState::Working | SessionState::Attention))
        {
            s.state = SessionState::Idle;
            s.working_since = None;
            // `/compact` came before the interruption was seen: no turn goes on after it
            s.idle_before_compact = s.compacting;
            s.compacting = false;
            s.waits_since = None;
        }
    }

    /// Drops every session from `host` (e.g. Claude Desktop chats once the user looked at them).
    pub fn clear_host(&mut self, host: &str) {
        self.sessions.retain(|_, s| s.host != host);
    }

    /// Drops sessions whose Claude process is gone. `taken` is when the process list was read:
    /// a session heard from since then may belong to a process that list does not show yet.
    pub fn retain_alive(&mut self, alive: impl Fn(u32) -> bool, taken: u64) {
        self.sessions
            .retain(|_, s| s.last_ts >= taken || s.pid.is_none_or(&alive));
    }

    /// Number of sessions working right now (stale ones excluded).
    pub fn working_count(&self, now: u64) -> usize {
        self.sessions.values().filter(|s| s.is_working(now)).count()
    }

    /// True when every working session is compacting (and at least one works).
    pub fn all_compacting(&self, now: u64) -> bool {
        let working: Vec<&Session> = self
            .sessions
            .values()
            .filter(|s| s.is_working(now))
            .collect();
        !working.is_empty() && working.iter().all(|s| s.compacting)
    }

    /// The newest wait among waiting / needs-permission sessions.
    pub fn wait(&self) -> Option<Wait> {
        let waiting: Vec<&Session> = self
            .sessions
            .values()
            .filter(|s| matches!(s.state, SessionState::Waiting | SessionState::Attention))
            .collect();
        if waiting.is_empty() {
            return None;
        }
        Some(Wait {
            newest: waiting.iter().map(|s| s.since).max().unwrap_or(0),
            oldest: waiting.iter().map(|s| s.since).min().unwrap_or(0),
            attention: waiting.iter().any(|s| s.state == SessionState::Attention),
            count: waiting.len(),
        })
    }

    /// Sessions waiting for the user, longest-waiting first.
    pub fn waiting(&self) -> Vec<&Session> {
        let mut v: Vec<&Session> = self
            .sessions
            .values()
            .filter(|s| matches!(s.state, SessionState::Waiting | SessionState::Attention))
            .collect();
        v.sort_by_key(|s| s.since);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 60_000;

    #[test]
    fn a_compact_typed_before_the_interruption_is_seen_ends_idle() {
        let mut s = Store::default();
        s.apply(&ev("UserPromptSubmit", "a", 0));
        s.apply(&ev("PermissionRequest", "a", 1_000));
        // Esc on the request, and `/compact` before the transcript is looked at
        s.apply(&ev("PreCompact", "a", 2_000));
        s.interrupt("a");
        s.apply(&ev("PostCompact", "a", 9_000));
        assert_eq!(s.working_count(10_000), 0);
        assert!(s.wait().is_none());
    }

    fn ev(event: &str, sid: &str, ts: u64) -> Event {
        Event {
            event: event.into(),
            session_id: sid.into(),
            cwd: Some(r"D:\Work\proj".into()),
            notification_type: None,
            host: "cli".into(),
            claude_pid: Some(42),
            agent: None,
            tool: None,
            transcript: None,
            term: Term::default(),
            ts,
        }
    }

    /// `ev`, from inside the subagent `agent`.
    fn sub(event: &str, sid: &str, ts: u64, agent: &str) -> Event {
        Event {
            agent: Some(agent.into()),
            ..ev(event, sid, ts)
        }
    }

    #[test]
    fn work_beside_a_permission_request_does_not_answer_it() {
        let asks = |s: &Store| s.wait().is_some_and(|w| w.attention);
        // the main agent asks while a subagent goes on working
        let mut s = Store::default();
        s.apply(&ev("UserPromptSubmit", "a", 1_000));
        s.apply(&sub("SubagentStart", "a", 2_000, "agent-1"));
        s.apply(&ev("PermissionRequest", "a", 3_000));
        for (i, event) in [
            "PreToolUse",
            "PostToolUse",
            "PostToolUseFailure",
            "SubagentStop",
        ]
        .iter()
        .enumerate()
        {
            s.apply(&sub(event, "a", 4_000 + i as u64, "agent-1"));
            assert!(
                asks(&s),
                "{event} of a subagent ended the main agent's request"
            );
        }
        assert_eq!(s.working_count(5_000), 0);
        // allowed: the main agent's tool ran
        s.apply(&ev("PostToolUse", "a", 6_000));
        assert!(!asks(&s));
        assert_eq!(s.working_count(6_000), 1);

        // a subagent asks while the main agent and another subagent go on working
        s.apply(&sub("PermissionRequest", "a", 7_000, "agent-2"));
        s.apply(&ev("PreToolUse", "a", 7_100));
        s.apply(&sub("PostToolUse", "a", 7_200, "agent-3"));
        // the notification about the same request, without a name, changes nothing
        let mut note = ev("Notification", "a", 7_300);
        note.notification_type = Some("permission_prompt".into());
        s.apply(&note);
        s.apply(&ev("PostToolUse", "a", 7_400));
        assert!(asks(&s));
        // the one who asked goes on (allowed), or ends (refused)
        s.apply(&sub("SubagentStop", "a", 8_000, "agent-2"));
        assert!(!asks(&s));

        // the end of the turn and a new prompt end a request whoever asked
        s.apply(&sub("PermissionRequest", "a", 9_000, "agent-2"));
        s.apply(&ev("Stop", "a", 9_500));
        assert!(!asks(&s) && s.wait().is_some());
        s.apply(&sub("PermissionRequest", "a", 10_000, "agent-2"));
        s.apply(&ev("UserPromptSubmit", "a", 10_500));
        assert_eq!((asks(&s), s.working_count(10_500)), (false, 1));
    }

    #[test]
    fn a_helper_that_names_no_agent_is_the_main_agent() {
        // 0.1.6's helper: every event without `agent`, so a tool event still ends a request
        let line = |event: &str, ts: u64| {
            Event::parse(&format!(
                r#"{{"v":1,"event":"{event}","session_id":"s","host":"cli","ts":{ts}}}"#
            ))
            .unwrap()
        };
        let mut s = Store::default();
        s.apply(&line("PermissionRequest", 1_000));
        assert!(s.wait().is_some_and(|w| w.attention));
        s.apply(&line("PostToolUse", 2_000));
        assert_eq!(s.wait(), None);
        // and the field as the new helper sends it
        let named =
            r#"{"v":1,"event":"PreToolUse","session_id":"s","agent":"agent-abc123","ts":3}"#;
        assert_eq!(
            Event::parse(named).unwrap().agent.as_deref(),
            Some("agent-abc123")
        );
        let null = r#"{"v":1,"event":"PreToolUse","session_id":"s","agent":null,"ts":3}"#;
        assert_eq!(Event::parse(null).unwrap().agent, None);
    }

    #[test]
    fn transcript_paths_outside_claude_projects_are_refused() {
        assert!(transcript_allowed(
            "/Users/me/.claude/projects/-Users-me-foo/6f1c.jsonl"
        ));
        assert!(transcript_allowed(
            r"C:\Users\me\.claude\projects\D--foo\6f1c.jsonl"
        ));
        assert!(!transcript_allowed("/Users/me/.ssh/id_rsa"));
        assert!(!transcript_allowed(
            "/Users/me/.claude/projects/../secrets.jsonl"
        ));
        assert!(!transcript_allowed(
            "/Users/me/.claude/projects/x/notes.txt"
        ));
        // a network path is not read: a server that does not answer would hold the app
        for network in [
            r"\\server\share\.claude\projects\p\a.jsonl",
            r"\\wsl$\Ubuntu\home\me\.claude\projects\p\a.jsonl",
            r"\\?\UNC\server\share\.claude\projects\p\a.jsonl",
            "//server/share/.claude/projects/p/a.jsonl",
            r"1:\.claude\projects\p\a.jsonl",
        ] {
            assert!(!transcript_allowed(network), "{network}");
        }
        assert!(transcript_allowed(r"d:\claude\projects\p\a.jsonl"));
        let line = r#"{"v":1,"event":"UserPromptSubmit","session_id":"s","ts":1,"transcript":"/etc/passwd"}"#;
        assert_eq!(Event::parse(line).unwrap().transcript, None);
    }

    #[test]
    fn an_interrupted_turn_is_seen_in_the_transcript_end() {
        let prompt = r#"{"type":"user","message":{"role":"user","content":"write an essay"}}"#;
        let reply = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Sure"}]}}"#;
        let tool = r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"The user doesn't want to proceed"}]}}"#;
        let stop = r#"{"type":"user","message":{"content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]}}"#;
        let meta = r#"{"type":"user","isMeta":true,"message":{"content":"<caveat>"}}"#;
        let cut = r#"t":"half a line"}"#;
        let t = |lines: &[&str]| lines.join("\n");
        let interrupted = |tail: &str| interruption(tail).is_some();
        assert!(!interrupted(&t(&[cut, prompt, reply])));
        assert!(!interrupted(&t(&[prompt, reply, tool])));
        assert!(interrupted(&t(&[cut, prompt, reply, tool, stop])));
        assert!(interrupted(&t(&[prompt, stop, meta, r#"{"type":"mode"}"#])));
        let plain = r#"{"type":"user","message":{"content":"[Request interrupted by user]"}}"#;
        assert!(interrupted(&t(&[prompt, plain])));
        // a new prompt after the interruption: working again
        assert!(!interrupted(&t(&[stop, prompt])));
        assert!(!interrupted(""));
    }

    #[test]
    fn a_process_id_too_big_is_no_process_id() {
        let event = |pid: &str| {
            Event::parse(&format!(
                r#"{{"v":1,"event":"Stop","session_id":"s","claude_pid":{pid},"ts":1}}"#
            ))
            .unwrap()
            .claude_pid
        };
        assert_eq!(event("4242"), Some(4242));
        // 2^32 + 4242 must not come out as process 4242
        assert_eq!(event("4294971538"), None);
        assert_eq!(event("-1"), None);
    }

    #[test]
    fn the_watch_reads_a_changed_transcript_and_stops_the_turn() {
        let dir = std::env::temp_dir().join(format!(
            ".claude/projects/clawdy-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.jsonl");
        let prompt = r#"{"type":"user","message":{"content":"go"}}"#;
        std::fs::write(&path, format!("{prompt}\n")).unwrap();
        let path_s = path.to_string_lossy().into_owned();
        let mut st = Store::default();
        let mut e = ev("UserPromptSubmit", "a", 10);
        e.transcript = Some(path_s);
        st.apply(&e);
        let mut w = InterruptWatch::default();
        w.check(&mut st);
        assert_eq!(st.working_count(20), 1);
        let stop = r#"{"type":"user","message":{"content":"[Request interrupted by user]"}}"#;
        std::fs::write(&path, format!("{prompt}\n{stop}\n")).unwrap();
        // a changed time stamp, even within the file system's resolution
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(later)
            .unwrap();
        w.check(&mut st);
        assert_eq!(st.working_count(20), 0);
        // the next prompt: working again while that marker is still the newest entry on disk
        // (Claude Code has not written the prompt yet); the file is touched meanwhile
        st.apply(&ev("UserPromptSubmit", "a", 30));
        let touch = |secs: u64| {
            let t = std::time::SystemTime::now() + std::time::Duration::from_secs(secs);
            let f = std::fs::File::options().write(true).open(&path).unwrap();
            f.set_modified(t).unwrap();
        };
        touch(10);
        w.check(&mut st);
        assert_eq!(
            st.working_count(40),
            1,
            "the old marker stopped the new turn"
        );
        // the prompt arrives, then that turn is interrupted too: a new marker, stopped again
        let stop2 =
            r#"{"type":"user","uuid":"m-2","message":{"content":"[Request interrupted by user]"}}"#;
        std::fs::write(&path, format!("{prompt}\n{stop}\n{prompt}\n{stop2}\n")).unwrap();
        touch(15);
        w.check(&mut st);
        assert_eq!(st.working_count(40), 0);
        // once the session is gone its marker is forgotten
        assert_eq!(w.handled.len(), 1);
        st = Store::default();
        w.check(&mut st);
        assert!(w.handled.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_marker_older_than_the_turn_does_not_stop_it() {
        let dir = std::env::temp_dir().join(format!(
            ".claude/projects/clawdy-test-old-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.jsonl");
        let marker = |time: &str| {
            format!(
                r#"{{"type":"user","uuid":"m-{time}","timestamp":"{time}","message":{{"content":"[Request interrupted by user]"}}}}"#
            )
        };
        // a session interrupted a minute ago is resumed, or the app was started anew: the first
        // look finds that marker still the newest entry (the new prompt is not written yet)
        let turn = 1_797_501_400_000; // 2026-12-17T09:56:40Z
        std::fs::write(&path, marker("2026-12-17T09:55:33.304Z") + "\n").unwrap();
        let mut st = Store::default();
        let mut e = ev("UserPromptSubmit", "a", turn);
        e.transcript = Some(path.to_string_lossy().into_owned());
        st.apply(&e);
        let mut w = InterruptWatch::default();
        w.check(&mut st);
        assert_eq!(st.working_count(turn + 1000), 1, "an old marker stopped it");
        // a marker written a moment before the event that made the session work is this
        // turn's (a hook event can come after the marker it belongs to)
        std::fs::write(&path, marker("2026-12-17T09:56:35.000Z") + "\n").unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        let f = std::fs::File::options().write(true).open(&path).unwrap();
        f.set_modified(later).unwrap();
        w.check(&mut st);
        assert_eq!(st.working_count(turn + 1000), 0);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_rejected_tool_call_ends_the_wait_for_a_permission() {
        let mut st = Store::default();
        let mut e = ev("UserPromptSubmit", "a", 10);
        e.transcript = Some("/u/.claude/projects/p/a.jsonl".into());
        st.apply(&e);
        st.apply(&ev("PermissionRequest", "a", 20));
        assert!(st.wait().is_some_and(|w| w.attention));
        // still watched while it asks: the user may say no, and no hook runs then
        assert_eq!(st.working_transcripts().len(), 1);
        st.interrupt("a");
        assert!(st.wait().is_none());
        assert_eq!(st.working_count(30), 0);
        // a session that only waits for the next prompt is not watched, and not stopped
        st.apply(&ev("UserPromptSubmit", "a", 40));
        st.apply(&ev("Stop", "a", 50));
        assert!(st.working_transcripts().is_empty());
        st.interrupt("a");
        assert!(st.wait().is_some());
    }

    #[test]
    fn a_compaction_ends_with_post_compact() {
        let mut st = Store::default();
        // in the middle of a turn (auto-compaction): compacting, then the turn goes on
        st.apply(&ev("UserPromptSubmit", "a", 10));
        st.apply(&ev("PreCompact", "a", 20));
        assert!(st.all_compacting(25));
        st.apply(&ev("PostCompact", "a", 30));
        assert!(!st.all_compacting(35));
        assert_eq!(st.working_count(35), 1);
        st.apply(&ev("Stop", "a", 40));
        assert!(st.wait().is_some());
        // waiting for the user: `/compact` changes nothing (as a tool event does not)
        st.apply(&ev("PreCompact", "a", 50));
        st.apply(&ev("PostCompact", "a", 60));
        assert!(st.wait().is_some());
        assert_eq!(st.working_count(65), 0);
        // at the prompt of an idle session (`/compact` after an interrupted turn, or the first
        // thing heard of a session): compacting while it runs, then idle, not typing on
        let mut st = Store::default();
        st.apply(&ev("SessionStart", "b", 10));
        st.apply(&ev("PreCompact", "b", 20));
        assert!(st.all_compacting(25));
        assert_eq!(st.working_count(25), 1);
        st.apply(&ev("PostCompact", "b", 30));
        assert_eq!(st.working_count(35), 0);
        assert!(st.wait().is_none());
        // and a prompt after it is a turn as any other
        st.apply(&ev("UserPromptSubmit", "b", 40));
        st.apply(&ev("PreCompact", "b", 50));
        st.apply(&ev("PostCompact", "b", 60));
        assert_eq!(st.working_count(65), 1);
    }

    #[test]
    fn an_interruption_has_a_name_of_its_own() {
        let a = r#"{"type":"user","uuid":"u-1","timestamp":"2026-12-07T11:13:36.512Z","message":{"content":"[Request interrupted by user]"}}"#;
        let b = r#"{"type":"user","timestamp":"2026-12-07T11:20:00.000Z","message":{"content":"[Request interrupted by user]"}}"#;
        let c =
            r#"{"type":"user","message":{"content":"[Request interrupted by user for tool use]"}}"#;
        let name = |line: &str| interruption(line).map(|m| m.name);
        assert_eq!(name(a).as_deref(), Some("u-1"));
        assert_eq!(name(b).as_deref(), Some("2026-12-07T11:20:00.000Z"));
        assert_eq!(
            name(c).as_deref(),
            Some("[Request interrupted by user for tool use]")
        );
        assert_eq!(name(r#"{"type":"user","message":{"content":"go"}}"#), None);
        // and the time Claude Code wrote it, when it says
        assert_eq!(interruption(a).unwrap().at, Some(1_796_642_016_512));
        assert_eq!(interruption(c).unwrap().at, None);
    }

    #[test]
    fn a_transcript_time_is_read_as_unix_ms() {
        assert_eq!(iso_ms("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(iso_ms("2026-12-17T09:55:33.304Z"), Some(1_797_501_333_304));
        // a leap day, no fraction; one digit of a fraction; more than three
        assert_eq!(iso_ms("2000-02-29T23:59:59Z"), Some(951_868_799_000));
        assert_eq!(iso_ms("2026-03-01T00:00:00.5Z"), Some(1_772_323_200_500));
        assert_eq!(
            iso_ms("2026-03-01T00:00:00.500999Z"),
            Some(1_772_323_200_500)
        );
        for bad in [
            "",
            "2026-12-17",
            "2026-12-17T09:55:33.304",
            "2026-12-17 09:55:33.304Z",
            "2026-13-17T09:55:33.304Z",
            "2026-12-17T09:55:33.Z",
            "2026-12-17T09:55:33,304Z",
            "2026-12-17T+9:55:33.304Z",
            "ще-не-час-T09:55:33Z",
        ] {
            assert_eq!(iso_ms(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_followed_process_says_claude_runs() {
        let mut st = Store::default();
        assert!(!st.has_process());
        let mut chat = ev("Stop", "desktop-chat:x", 1);
        chat.claude_pid = None;
        st.apply(&chat);
        assert!(!st.has_process());
        st.apply(&ev("SessionStart", "a", 2));
        assert!(st.has_process());
        st.retain_alive(|_| false, u64::MAX);
        assert!(!st.has_process());
    }

    #[test]
    fn an_interrupted_session_is_idle_not_waiting() {
        let mut st = Store::default();
        let mut e = ev("UserPromptSubmit", "a", 10);
        e.transcript = Some("/u/.claude/projects/p/a.jsonl".into());
        st.apply(&e);
        assert_eq!(
            st.working_transcripts(),
            vec![("a".into(), "/u/.claude/projects/p/a.jsonl".into(), 10)]
        );
        st.interrupt("a");
        assert_eq!(st.working_count(20), 0);
        assert!(st.wait().is_none());
        assert!(st.working_transcripts().is_empty());
        // the next prompt works again
        st.apply(&ev("UserPromptSubmit", "a", 30));
        assert_eq!(st.working_count(40), 1);
    }

    #[test]
    fn parses_helper_line() {
        let line = r#"{"v":1,"event":"Stop","session_id":"s1","cwd":"D:\\a\\b","host":"desktop-code","claude_pid":7,"term":{"wt_session":"w"},"ts":5}"#;
        let e = Event::parse(line).unwrap();
        assert_eq!(
            (e.event.as_str(), e.host.as_str(), e.claude_pid, e.ts),
            ("Stop", "desktop-code", Some(7), 5)
        );
        assert_eq!(e.term.wt_session.as_deref(), Some("w"));
    }

    #[test]
    fn lifecycle_and_counts() {
        let mut st = Store::default();
        st.apply(&ev("UserPromptSubmit", "a", 10));
        st.apply(&ev("UserPromptSubmit", "b", 11));
        assert_eq!(st.working_count(12), 2);
        st.apply(&ev("Stop", "a", 20));
        assert_eq!(st.working_count(21), 1);
        let w = st.wait().unwrap();
        assert_eq!((w.newest, w.count, w.attention), (20, 1, false));
        assert_eq!(st.waiting()[0].title(), "proj");
        st.apply(&ev("SessionEnd", "a", 30));
        assert!(st.wait().is_none());
        assert_eq!(st.last_event, 30);
    }

    #[test]
    fn newest_wait_drives_the_ladder() {
        let mut st = Store::default();
        st.apply(&ev("Stop", "a", 100));
        st.apply(&ev("PermissionRequest", "b", 500));
        let w = st.wait().unwrap();
        assert_eq!(
            (w.newest, w.oldest, w.attention, w.count),
            (500, 100, true, 2)
        );
    }

    #[test]
    fn background_activity_after_stop_keeps_waiting() {
        let mut st = Store::default();
        st.apply(&ev("UserPromptSubmit", "a", 10));
        st.apply(&ev("Stop", "a", 20));
        st.apply(&ev("SubagentStop", "a", 21));
        st.apply(&ev("PostToolUse", "a", 22));
        assert_eq!(st.working_count(30), 0);
        assert_eq!(st.wait().unwrap().newest, 20);
    }

    #[test]
    fn approval_resumes_work_and_stale_work_stops_counting() {
        let mut st = Store::default();
        st.apply(&ev("PermissionRequest", "a", 10));
        st.apply(&ev("PostToolUse", "a", 20));
        assert_eq!(st.working_count(21), 1);
        assert_eq!(st.working_count(20 + STALE_WORKING_MS), 0);
        // a long tool run keeps it working while its process lives
        st.apply(&ev("UserPromptSubmit", "t", 100));
        st.apply(&ev("PreToolUse", "t", 110));
        assert_eq!(st.working_count(110 + 3 * STALE_WORKING_MS), 1);
        st.apply(&ev("PostToolUse", "t", 120));
        assert_eq!(st.working_count(120 + STALE_WORKING_MS), 0);
    }

    #[test]
    fn done_only_after_a_long_turn() {
        let mut st = Store::default();
        st.apply(&ev("UserPromptSubmit", "a", 0));
        assert_eq!(st.apply(&ev("Stop", "a", MIN)), None);
        st.apply(&ev("UserPromptSubmit", "a", 2 * MIN));
        st.apply(&ev("PostToolUse", "a", 3 * MIN));
        assert_eq!(st.apply(&ev("Stop", "a", 5 * MIN)), Some(OneShot::Done));
    }

    #[test]
    fn error_marks_the_session() {
        let mut st = Store::default();
        st.apply(&ev("UserPromptSubmit", "a", 0));
        assert_eq!(st.apply(&ev("StopFailure", "a", 10)), Some(OneShot::Error));
        assert!(st.waiting()[0].error);
        st.apply(&ev("UserPromptSubmit", "a", 20));
        assert!(!st.sessions["a"].error);
    }

    #[test]
    fn compacting_until_the_next_event() {
        let mut st = Store::default();
        st.apply(&ev("UserPromptSubmit", "a", 0));
        st.apply(&ev("PreCompact", "a", 1));
        assert!(st.all_compacting(2));
        st.apply(&ev("PostToolUse", "a", 3));
        assert!(!st.all_compacting(4));
    }

    #[test]
    fn idle_prompt_notification_does_not_reset_waiting_clock() {
        let mut st = Store::default();
        st.apply(&ev("Stop", "a", 100));
        let mut n = ev("Notification", "a", 60_100);
        n.notification_type = Some("idle_prompt".into());
        st.apply(&n);
        assert_eq!(st.wait().unwrap().newest, 100);
    }

    #[test]
    fn dead_process_drops_session() {
        let mut st = Store::default();
        st.apply(&ev("Stop", "a", 1));
        st.retain_alive(|pid| pid != 42, u64::MAX);
        assert!(st.wait().is_none());
    }

    #[test]
    fn keeps_at_most_256_sessions() {
        let mut store = Store::default();
        for i in 0..300u64 {
            let line = format!(
                r#"{{"v":1,"event":"UserPromptSubmit","session_id":"s{i}","host":"cli","ts":{i}}}"#
            );
            store.apply(&Event::parse(&line).unwrap());
        }
        assert_eq!(store.sessions.len(), MAX_SESSIONS);
        assert!(store.sessions.contains_key("s299"));
        assert!(!store.sessions.contains_key("s0"));
    }

    #[test]
    fn a_desktop_chat_title_keeps_its_slashes() {
        let mut store = Store::default();
        let line = r#"{"v":1,"event":"Stop","session_id":"c1","cwd":"Fix auth/login flow","host":"desktop-chat","ts":5}"#;
        store.apply(&Event::parse(line).unwrap());
        assert_eq!(store.sessions["c1"].title(), "Fix auth/login flow");
    }

    #[test]
    fn a_late_event_does_not_bring_an_ended_session_back() {
        let mut store = Store::default();
        let ev = |name: &str, ts: u64| {
            Event::parse(&format!(
                r#"{{"v":1,"event":"{name}","session_id":"s","host":"cli","ts":{ts}}}"#
            ))
            .unwrap()
        };
        store.apply(&ev("UserPromptSubmit", 10));
        store.apply(&ev("SessionEnd", 20));
        store.apply(&ev("PostToolUse", 15)); // sent before the end, arrived after it
        assert!(store.sessions.is_empty());
        store.apply(&ev("UserPromptSubmit", 30)); // the same id used again later
        assert_eq!(store.sessions.len(), 1);
    }

    #[test]
    fn a_session_newer_than_the_process_list_is_kept() {
        let mut store = Store::default();
        let line = r#"{"v":1,"event":"PermissionRequest","session_id":"s","host":"cli","claude_pid":77,"ts":1000}"#;
        store.apply(&Event::parse(line).unwrap());
        store.retain_alive(|_| false, 900); // the list was read just before Claude started
        assert_eq!(store.sessions.len(), 1);
        store.retain_alive(|_| false, 2000);
        assert!(store.sessions.is_empty());
    }

    /// An event about the tool call `key` (PROTOCOL §2 `tool`).
    fn call(mut e: Event, key: &str) -> Event {
        e.tool = Some(key.into());
        e
    }

    #[test]
    fn the_tool_key_is_the_same_for_a_call_and_its_request() {
        let hook = |event: &str, input: &str| -> Value {
            serde_json::from_str(&format!(
                r#"{{"hook_event_name":"{event}","tool_name":"Bash","tool_input":{input}}}"#
            ))
            .unwrap()
        };
        let pre = tool_key(&hook("PreToolUse", r#"{"command":"touch a","timeout":5}"#)).unwrap();
        assert_eq!(pre.len(), 16);
        // the request and the end of the same call, the keys of the input in another order
        let asked = hook("PermissionRequest", r#"{"timeout":5,"command":"touch a"}"#);
        assert_eq!(tool_key(&asked).as_deref(), Some(pre.as_str()));
        // another input, another tool, nested values
        let other = hook("PreToolUse", r#"{"command":"touch b","timeout":5}"#);
        assert_ne!(tool_key(&other).unwrap(), pre);
        let read: Value = serde_json::from_str(
            r#"{"tool_name":"Read","tool_input":{"command":"touch a","timeout":5}}"#,
        )
        .unwrap();
        assert_ne!(tool_key(&read).unwrap(), pre);
        let nested = |list: &str| hook("PreToolUse", &format!(r#"{{"a":[{list}],"b":null}}"#));
        assert_ne!(tool_key(&nested("1,2")), tool_key(&nested("2,1")));
        // no tool: no key; and the app reads it back from the line
        let stop: Value = serde_json::from_str(r#"{"hook_event_name":"Stop"}"#).unwrap();
        assert_eq!(tool_key(&stop), None);
        let line = format!(r#"{{"event":"PreToolUse","session_id":"s","tool":"{pre}","ts":3}}"#);
        assert_eq!(
            Event::parse(&line).unwrap().tool.as_deref(),
            Some(pre.as_str())
        );
    }

    #[test]
    fn the_end_of_another_tool_call_does_not_answer_a_request() {
        let asks = |s: &Store| s.wait().is_some_and(|w| w.attention);
        // the main agent runs two tools at once, one of them asks
        let mut s = Store::default();
        s.apply(&ev("UserPromptSubmit", "a", 1_000));
        s.apply(&call(ev("PreToolUse", "a", 2_000), "read"));
        s.apply(&call(ev("PreToolUse", "a", 2_001), "fetch"));
        s.apply(&call(ev("PermissionRequest", "a", 2_010), "fetch"));
        s.apply(&call(ev("PostToolUse", "a", 2_500), "read"));
        assert!(
            asks(&s),
            "the other tool's end took the request for answered"
        );
        assert_eq!(s.working_count(2_500), 0);
        // allowed: the tool it asked about ran
        s.apply(&call(ev("PostToolUse", "a", 9_000), "fetch"));
        assert_eq!((asks(&s), s.working_count(9_000)), (false, 1));

        // refused with a word to Claude: it goes on with another tool
        s.apply(&call(ev("PreToolUse", "a", 10_000), "write"));
        s.apply(&call(ev("PermissionRequest", "a", 10_010), "write"));
        s.apply(&call(ev("PreToolUse", "a", 15_000), "read"));
        assert_eq!((asks(&s), s.working_count(15_000)), (false, 1));

        // a request known only from its notification has no tool: any end of a tool of the
        // one who asked ends it, as before
        let mut note = ev("Notification", "a", 16_000);
        note.notification_type = Some("permission_prompt".into());
        s.apply(&note);
        assert!(asks(&s));
        s.apply(&call(ev("PostToolUse", "a", 17_000), "read"));
        assert!(!asks(&s));
    }

    #[test]
    fn a_background_subagents_request_stands_when_the_turn_ends() {
        let asks = |s: &Store| s.wait().is_some_and(|w| w.attention);
        let waits_since = |s: &Store| s.wait().map(|w| (w.attention, w.newest));
        // the main agent starts a subagent in the background (the Agent call returns at
        // once), works on, and finishes while the subagent's dialog is still open
        let begin = |s: &mut Store| {
            s.apply(&ev("UserPromptSubmit", "a", 1_000));
            s.apply(&call(ev("PreToolUse", "a", 2_000), "agent"));
            s.apply(&call(ev("PostToolUse", "a", 2_010), "agent"));
            s.apply(&sub("SubagentStart", "a", 2_020, "x"));
            s.apply(&call(ev("PreToolUse", "a", 2_500), "sleep"));
            s.apply(&call(sub("PreToolUse", "a", 3_000, "x"), "touch"));
            s.apply(&call(sub("PermissionRequest", "a", 3_010, "x"), "touch"));
            s.apply(&call(ev("PostToolUse", "a", 6_000), "sleep"));
            assert_eq!(s.apply(&ev("Stop", "a", 7_000)), None);
        };
        let mut s = Store::default();
        begin(&mut s);
        assert_eq!(
            waits_since(&s),
            Some((true, 3_010)),
            "Stop ended the request"
        );
        assert_eq!(s.working_count(7_000), 0);
        // allowed: the subagent's tool ran. The turn is over: the session waits since the Stop
        s.apply(&call(sub("PostToolUse", "a", 20_000, "x"), "touch"));
        assert_eq!(waits_since(&s), Some((false, 7_000)));
        assert_eq!(s.working_count(20_000), 0);
        // the subagent working on does not wake the session
        s.apply(&call(sub("PreToolUse", "a", 21_000, "x"), "other"));
        assert_eq!(waits_since(&s), Some((false, 7_000)));

        // refused: the subagent is over
        let mut s = Store::default();
        begin(&mut s);
        s.apply(&sub("SubagentStop", "a", 20_000, "x"));
        assert_eq!(waits_since(&s), Some((false, 7_000)));
        // Claude Code then starts a turn of its own
        s.apply(&ev("UserPromptSubmit", "a", 20_100));
        assert_eq!((s.wait(), s.working_count(20_100)), (None, 1));

        // an error ends the turn under a request that stands: said once, the request stays
        let mut s = Store::default();
        s.apply(&ev("UserPromptSubmit", "a", 1_000));
        s.apply(&sub("SubagentStart", "a", 2_020, "x"));
        s.apply(&call(sub("PreToolUse", "a", 3_000, "x"), "touch"));
        s.apply(&call(sub("PermissionRequest", "a", 3_010, "x"), "touch"));
        assert_eq!(
            s.apply(&ev("StopFailure", "a", 7_000)),
            Some(OneShot::Error)
        );
        assert!(asks(&s));
        s.apply(&call(sub("PostToolUse", "a", 9_000, "x"), "touch"));
        assert!(!asks(&s) && s.waiting()[0].error);

        // the other way round: the turn is over, then a background subagent asks
        let mut s = Store::default();
        s.apply(&ev("UserPromptSubmit", "a", 1_000));
        s.apply(&sub("SubagentStart", "a", 2_020, "x"));
        s.apply(&ev("Stop", "a", 5_000));
        s.apply(&call(sub("PreToolUse", "a", 6_000, "x"), "touch"));
        assert_eq!(waits_since(&s), Some((false, 5_000)));
        s.apply(&call(sub("PermissionRequest", "a", 6_010, "x"), "touch"));
        assert_eq!(waits_since(&s), Some((true, 6_010)));
        // another Stop (Claude Code sends two now and then) leaves it standing
        s.apply(&ev("Stop", "a", 6_500));
        assert!(asks(&s));
        s.apply(&call(sub("PostToolUse", "a", 9_000, "x"), "touch"));
        assert_eq!(waits_since(&s), Some((false, 5_000)));
    }

    #[test]
    fn a_request_of_a_subagent_the_main_agent_waits_for_ends_with_the_turn() {
        let asks = |s: &Store| s.wait().is_some_and(|w| w.attention);
        // the subagent runs inside the main agent's Agent call, asks and is refused: it says
        // nothing more, the call ends, the main agent goes on and finishes
        let mut s = Store::default();
        s.apply(&ev("UserPromptSubmit", "a", 1_000));
        s.apply(&call(ev("PreToolUse", "a", 2_000), "agent"));
        s.apply(&call(sub("PreToolUse", "a", 3_000, "x"), "fetch"));
        s.apply(&call(sub("PermissionRequest", "a", 3_010, "x"), "fetch"));
        s.apply(&call(ev("PostToolUse", "a", 9_000), "agent"));
        assert!(asks(&s));
        s.apply(&ev("Stop", "a", 10_000));
        assert_eq!(
            s.wait().map(|w| (w.attention, w.newest)),
            Some((false, 3_010))
        );

        // a helper that names no tool calls cannot tell the two apart: Stop ends the request
        let mut s = Store::default();
        s.apply(&ev("UserPromptSubmit", "a", 1_000));
        s.apply(&sub("SubagentStart", "a", 2_000, "x"));
        s.apply(&sub("PermissionRequest", "a", 3_000, "x"));
        s.apply(&ev("Stop", "a", 4_000));
        assert!(!asks(&s) && s.wait().is_some());
    }

    #[test]
    fn a_tool_started_beside_a_request_does_not_answer_it() {
        let asks = |s: &Store| s.wait().is_some_and(|w| w.attention);
        // three Read calls in one message, as Claude Code 2.1.355 sent them: the first two ask,
        // and each next `PreToolUse` comes after the request before it (times as measured)
        let mut s = Store::default();
        s.apply(&ev("UserPromptSubmit", "a", 183_499));
        s.apply(&call(ev("PreToolUse", "a", 185_052), "win"));
        s.apply(&call(ev("PermissionRequest", "a", 185_065), "win"));
        s.apply(&call(ev("PreToolUse", "a", 185_174), "system"));
        assert!(asks(&s), "the next call of the same message took it away");
        s.apply(&call(ev("PermissionRequest", "a", 185_184), "system"));
        s.apply(&call(ev("PreToolUse", "a", 185_392), "a.txt"));
        // its notification comes some 6 s after a request and names no tool
        let mut note = ev("Notification", "a", 186_000);
        note.notification_type = Some("permission_prompt".into());
        s.apply(&note);
        s.apply(&call(ev("PostToolUse", "a", 186_100), "a.txt"));
        assert!(asks(&s));
        // the first is allowed, the second still asks; then it is allowed too
        s.apply(&call(ev("PostToolUse", "a", 189_092), "win"));
        assert!(asks(&s));
        s.apply(&call(ev("PostToolUse", "a", 194_243), "system"));
        assert_eq!((asks(&s), s.working_count(194_243)), (false, 1));

        // a background subagent's pair, after the main agent's turn is over
        let mut s = Store::default();
        s.apply(&ev("UserPromptSubmit", "a", 184_237));
        s.apply(&sub("SubagentStart", "a", 186_582, "x"));
        s.apply(&ev("Stop", "a", 187_398));
        s.apply(&call(sub("PreToolUse", "a", 187_454, "x"), "win"));
        s.apply(&call(sub("PermissionRequest", "a", 187_470, "x"), "win"));
        s.apply(&call(sub("PreToolUse", "a", 187_668, "x"), "a.txt"));
        s.apply(&call(sub("PostToolUse", "a", 187_690, "x"), "a.txt"));
        assert!(asks(&s));
        s.apply(&call(sub("PostToolUse", "a", 196_510, "x"), "win"));
        assert_eq!(
            s.wait().map(|w| (w.attention, w.newest)),
            Some((false, 187_398))
        );
    }

    #[test]
    fn an_answer_that_changes_the_input_ends_the_request() {
        let asks = |s: &Store| s.wait().is_some_and(|w| w.attention);
        // AskUserQuestion: its `PostToolUse` has the answers in `tool_input`, so another `tool`
        // than its request (seen with Claude Code 2.1.355)
        let mut s = Store::default();
        s.apply(&ev("UserPromptSubmit", "a", 1_000));
        s.apply(&call(ev("PreToolUse", "a", 2_000), "question"));
        s.apply(&call(ev("PermissionRequest", "a", 2_006), "question"));
        s.apply(&call(ev("PostToolUse", "a", 5_000), "question+answers"));
        assert_eq!((asks(&s), s.working_count(5_000)), (false, 1));
        // and that call is over: nothing of the main agent's runs any more
        assert!(s.sessions["a"].flight.is_empty());

        // the end of a quick call beside a request, come before its own start (seen, 16 ms)
        let mut q = Store::default();
        q.apply(&call(ev("PreToolUse", "a", 2_000), "win"));
        q.apply(&call(ev("PermissionRequest", "a", 2_010), "win"));
        q.apply(&call(ev("PostToolUse", "a", 2_216), "a.txt"));
        q.apply(&call(ev("PreToolUse", "a", 2_200), "a.txt"));
        assert!(asks(&q));
    }

    #[test]
    fn a_long_tool_keeps_the_session_working_when_another_ends() {
        // two at once: the short one ends, the long one runs for 15 minutes
        let mut s = Store::default();
        s.apply(&call(ev("PreToolUse", "a", 1_000), "build"));
        s.apply(&call(ev("PreToolUse", "a", 1_100), "read"));
        s.apply(&call(ev("PostToolUse", "a", 1_200), "read"));
        assert_eq!(s.working_count(15 * MIN), 1);
        s.apply(&call(ev("PostToolUse", "a", 15 * MIN), "build"));
        assert_eq!(s.working_count(26 * MIN), 0);
    }
}
