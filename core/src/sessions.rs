//! Session model (docs/PROTOCOL.md §4–5). Pure logic, no Win32.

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
            claude_pid: v
                .get("claude_pid")
                .and_then(Value::as_u64)
                .map(|p| p as u32),
            transcript: s("transcript").filter(|t| transcript_allowed(t)),
            term: v.get("term").map(Term::parse).unwrap_or_default(),
            // a time from the future would make every real event after it look old
            ts: v.get("ts").and_then(Value::as_u64)?.min(future_limit()),
        })
    }
}

/// A transcript path the app may read (PROTOCOL §2): a `.jsonl` file in a project folder of a
/// Claude `projects` folder (`…/projects/<project>/<session>.jsonl`, wherever Claude's folder is:
/// `~/.claude` or `CLAUDE_CONFIG_DIR`), absolute, with no `..`, so whatever writes to the pipe
/// cannot make the app read other files.
pub fn transcript_allowed(path: &str) -> bool {
    let p = path.replace('\\', "/");
    let parts: Vec<&str> = p.split('/').collect();
    let absolute = p.starts_with('/') || p.get(1..3) == Some(":/");
    absolute
        && p.ends_with(".jsonl")
        && parts.len() >= 3
        && parts[parts.len() - 3] == "projects"
        && !parts.contains(&"..")
}

/// The marker Claude Code writes as a user entry when the user interrupts a turn.
const INTERRUPTED: &str = "[Request interrupted by user";

/// Whether the newest user entry in the end of a transcript (JSON lines; the first may be cut)
/// is the interruption marker: the turn was stopped by the user and no hook said so
/// (PROTOCOL §1). Tool results and meta entries are not the user's.
pub fn interrupted(tail: &str) -> bool {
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
        return text.starts_with(INTERRUPTED);
    }
    false
}

/// How much of a transcript's end is read to find the newest user entry.
const TRANSCRIPT_TAIL: u64 = 16 * 1024;

/// Notices interrupted turns (PROTOCOL §1): call `check` every 2 s. A transcript is read only
/// when it changed since the last look, and only its last 16 KB; nothing of it is kept.
#[derive(Default)]
pub struct InterruptWatch {
    seen: HashMap<String, std::time::SystemTime>,
}

impl InterruptWatch {
    pub fn check(&mut self, store: &mut Store) {
        let working = store.working_transcripts();
        self.seen
            .retain(|id, _| working.iter().any(|(w, _)| w == id));
        for (id, path) in working {
            let Some(modified) = std::fs::metadata(&path).and_then(|m| m.modified()).ok() else {
                continue;
            };
            if self.seen.insert(id.clone(), modified) == Some(modified) {
                continue;
            }
            if read_tail(&path).is_some_and(|t| interrupted(&t)) {
                store.interrupt(&id);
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
    last_ts: u64,
    /// The transcript file, to notice an interrupted turn (PROTOCOL §1).
    transcript: Option<String>,
    /// The terminal pane, as the latest event said.
    pub term: Term,
    /// A tool is running: `PreToolUse` came and no event since.
    tool_running: bool,
}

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

    fn is_working(&self, now: u64) -> bool {
        // a tool in flight (a long build or test run sends nothing until it ends) keeps it
        // working while its process lives (dead ones are dropped by `retain_alive`)
        self.state == SessionState::Working
            && (now.saturating_sub(self.last_ts) < STALE_WORKING_MS
                || self.tool_running && self.pid.is_some())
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
        let current = self.sessions.get(&e.session_id).map(|s| s.state);
        let next = match e.event.as_str() {
            "SessionStart" => None,
            // Only a new prompt starts a new turn.
            "UserPromptSubmit" => Some(SessionState::Working),
            // Tool and subagent activity keeps a turn going, but must not wake a session that is
            // already waiting for the user: background subagents and late async hooks can still
            // report after `Stop`.
            "PreToolUse" | "PostToolUse" | "PostToolUseFailure" | "SubagentStart"
            | "SubagentStop" | "PreCompact" | "PostCompact" => match current {
                Some(SessionState::Waiting) => None,
                _ => Some(SessionState::Working),
            },
            "PermissionRequest" => Some(SessionState::Attention),
            "Notification" => match e.notification_type.as_deref() {
                Some("permission_prompt" | "elicitation_dialog") => Some(SessionState::Attention),
                _ => return None,
            },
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
                last_ts: 0,
                transcript: None,
                term: Term::default(),
                tool_running: false,
            });
        if e.ts < s.last_ts {
            return None; // hooks run asynchronously: ignore a late, older event
        }
        s.last_ts = e.ts;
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

        let state = next?;
        let mut shot = None;
        match state {
            SessionState::Working => {
                if s.state != SessionState::Working {
                    s.working_since = Some(e.ts);
                }
                s.error = false;
                s.compacting = e.event == "PreCompact";
            }
            SessionState::Waiting | SessionState::Attention => {
                let was_waiting =
                    matches!(s.state, SessionState::Waiting | SessionState::Attention);
                let escalated =
                    state == SessionState::Attention && s.state == SessionState::Waiting;
                if !was_waiting || escalated {
                    s.since = e.ts;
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
            SessionState::Idle => {}
        }
        s.state = state;
        shot
    }

    /// Working sessions and their transcripts: the app looks for an interruption in them
    /// (PROTOCOL §1).
    pub fn working_transcripts(&self) -> Vec<(String, String)> {
        self.sessions
            .iter()
            .filter(|(_, s)| s.state == SessionState::Working)
            .filter_map(|(id, s)| Some((id.clone(), s.transcript.clone()?)))
            .collect()
    }

    /// The user interrupted the session's turn: it is idle (no reminders, PROTOCOL §1).
    pub fn interrupt(&mut self, session_id: &str) {
        if let Some(s) = self
            .sessions
            .get_mut(session_id)
            .filter(|s| s.state == SessionState::Working)
        {
            s.state = SessionState::Idle;
            s.working_since = None;
            s.compacting = false;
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

    fn ev(event: &str, sid: &str, ts: u64) -> Event {
        Event {
            event: event.into(),
            session_id: sid.into(),
            cwd: Some(r"D:\Work\proj".into()),
            notification_type: None,
            host: "cli".into(),
            claude_pid: Some(42),
            transcript: None,
            term: Term::default(),
            ts,
        }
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
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_interrupted_session_is_idle_not_waiting() {
        let mut st = Store::default();
        let mut e = ev("UserPromptSubmit", "a", 10);
        e.transcript = Some("/u/.claude/projects/p/a.jsonl".into());
        st.apply(&e);
        assert_eq!(
            st.working_transcripts(),
            vec![("a".into(), "/u/.claude/projects/p/a.jsonl".into())]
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
}
