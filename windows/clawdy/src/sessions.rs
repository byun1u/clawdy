//! Session model and mascot state (docs/PROTOCOL.md §4–5). Pure logic, no Win32.

use std::collections::HashMap;

use serde_json::Value;

pub const REMIND_INTERVAL_MS: u64 = 5 * 60 * 1000;
pub const BUBBLE_MS: u64 = 8 * 1000;
/// A session that says "working" but sent nothing for this long is treated as idle: an
/// interrupted turn (Esc) sends no `Stop`.
pub const STALE_WORKING_MS: u64 = 10 * 60 * 1000;

/// One helper → app message (PROTOCOL §2).
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub event: String,
    pub session_id: String,
    pub cwd: Option<String>,
    pub notification_type: Option<String>,
    pub host: String,
    pub claude_pid: Option<u32>,
    pub wt_session: Option<String>,
    pub ts: u64,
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
            claude_pid: v.get("claude_pid").and_then(Value::as_u64).map(|p| p as u32),
            wt_session: v.pointer("/term/wt_session").and_then(Value::as_str).map(str::to_owned),
            ts: v.get("ts").and_then(Value::as_u64)?,
        })
    }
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
    pub wt_session: Option<String>,
    pub state: SessionState,
    /// When the session started waiting for the user (Waiting / Attention).
    pub since: u64,
    last_ts: u64,
}

impl Session {
    /// Short display name: the last folder of `cwd`.
    pub fn title(&self) -> String {
        self.cwd
            .as_deref()
            .and_then(|c| c.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next())
            .filter(|s| !s.is_empty())
            .unwrap_or("Claude")
            .to_owned()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mascot {
    Sleeping,
    Idle,
    Working,
    /// `since` = oldest waiting session.
    Waiting { since: u64 },
    Attention { since: u64 },
}

#[derive(Default)]
pub struct Store {
    sessions: HashMap<String, Session>,
}

impl Store {
    pub fn apply(&mut self, e: &Event) {
        if e.event == "SessionEnd" {
            self.sessions.remove(&e.session_id);
            return;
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
                _ => return,
            },
            "Stop" | "StopFailure" => Some(SessionState::Waiting),
            _ => return,
        };

        let s = self.sessions.entry(e.session_id.clone()).or_insert_with(|| Session {
            cwd: None,
            host: e.host.clone(),
            pid: None,
            wt_session: None,
            state: SessionState::Idle,
            since: e.ts,
            last_ts: 0,
        });
        if e.ts < s.last_ts {
            return; // hooks run asynchronously: ignore a late, older event
        }
        s.last_ts = e.ts;
        if e.cwd.is_some() {
            s.cwd.clone_from(&e.cwd);
        }
        if e.claude_pid.is_some() {
            s.pid = e.claude_pid;
        }
        if e.wt_session.is_some() {
            s.wt_session.clone_from(&e.wt_session);
        }
        s.host.clone_from(&e.host);

        if let Some(state) = next {
            let was_waiting = matches!(s.state, SessionState::Waiting | SessionState::Attention);
            let now_waiting = matches!(state, SessionState::Waiting | SessionState::Attention);
            let escalated = state == SessionState::Attention && s.state == SessionState::Waiting;
            if now_waiting && (!was_waiting || escalated) {
                s.since = e.ts;
            }
            s.state = state;
        }
    }

    /// Drops every session from `host` (e.g. Claude Desktop chats once the user looked at them).
    pub fn clear_host(&mut self, host: &str) {
        self.sessions.retain(|_, s| s.host != host);
    }

    /// Drops sessions whose Claude Code process is gone.
    pub fn retain_alive(&mut self, alive: impl Fn(u32) -> bool) {
        self.sessions.retain(|_, s| s.pid.is_none_or(&alive));
    }

    pub fn mascot(&self, claude_running: bool, now: u64) -> Mascot {
        let oldest = |state| {
            self.sessions.values().filter(|s| s.state == state).map(|s| s.since).min()
        };
        let working = self.sessions.values().any(|s| {
            s.state == SessionState::Working && now.saturating_sub(s.last_ts) < STALE_WORKING_MS
        });
        if let Some(since) = oldest(SessionState::Attention) {
            Mascot::Attention { since }
        } else if working {
            Mascot::Working
        } else if let Some(since) = oldest(SessionState::Waiting) {
            Mascot::Waiting { since }
        } else if claude_running || !self.sessions.is_empty() {
            Mascot::Idle
        } else {
            Mascot::Sleeping
        }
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

/// What the waiting reminder cycle shows right now (PROTOCOL §5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reminder {
    pub walking: bool,
    pub bubble: bool,
}

/// `interval` is `REMIND_INTERVAL_MS`, or shorter with `--fast-reminders` for testing.
pub fn reminder_every(now: u64, since: u64, attention: bool, interval: u64) -> Reminder {
    let elapsed = now.saturating_sub(since);
    let cycles = elapsed / interval;
    let in_cycle = elapsed % interval;
    let bubble = in_cycle < BUBBLE_MS && (cycles >= 1 || attention);
    Reminder { walking: cycles >= 1 && !bubble, bubble }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(event: &str, sid: &str, ts: u64) -> Event {
        Event {
            event: event.into(),
            session_id: sid.into(),
            cwd: Some(r"D:\Work\proj".into()),
            notification_type: None,
            host: "cli".into(),
            claude_pid: Some(42),
            wt_session: None,
            ts,
        }
    }

    #[test]
    fn parses_helper_line() {
        let line = r#"{"v":1,"event":"Stop","session_id":"s1","cwd":"D:\\a\\b","host":"desktop-code","claude_pid":7,"term":{"wt_session":"w"},"ts":5}"#;
        let e = Event::parse(line).unwrap();
        assert_eq!((e.event.as_str(), e.host.as_str(), e.claude_pid, e.ts), ("Stop", "desktop-code", Some(7), 5));
        assert_eq!(e.wt_session.as_deref(), Some("w"));
    }

    #[test]
    fn lifecycle_working_waiting_end() {
        let mut st = Store::default();
        assert_eq!(st.mascot(false, 0), Mascot::Sleeping);
        st.apply(&ev("UserPromptSubmit", "a", 10));
        assert_eq!(st.mascot(true, 0), Mascot::Working);
        st.apply(&ev("Stop", "a", 20));
        assert_eq!(st.mascot(true, 0), Mascot::Waiting { since: 20 });
        assert_eq!(st.waiting()[0].title(), "proj");
        st.apply(&ev("SessionEnd", "a", 30));
        assert_eq!(st.mascot(true, 0), Mascot::Idle);
    }

    #[test]
    fn attention_beats_working_and_late_events_are_ignored() {
        let mut st = Store::default();
        st.apply(&ev("UserPromptSubmit", "a", 10));
        st.apply(&ev("PermissionRequest", "b", 11));
        assert_eq!(st.mascot(true, 0), Mascot::Attention { since: 11 });
        st.apply(&ev("Stop", "a", 30));
        st.apply(&ev("PostToolUse", "a", 25)); // late
        assert_eq!(st.waiting().len(), 2);
    }

    #[test]
    fn idle_prompt_notification_does_not_reset_waiting_clock() {
        let mut st = Store::default();
        st.apply(&ev("Stop", "a", 100));
        let mut n = ev("Notification", "a", 60_100);
        n.notification_type = Some("idle_prompt".into());
        st.apply(&n);
        assert_eq!(st.mascot(true, 0), Mascot::Waiting { since: 100 });
    }

    #[test]
    fn background_activity_after_stop_keeps_waiting() {
        let mut st = Store::default();
        st.apply(&ev("UserPromptSubmit", "a", 10));
        st.apply(&ev("Stop", "a", 20));
        st.apply(&ev("SubagentStop", "a", 21));
        st.apply(&ev("PostToolUse", "a", 22));
        assert_eq!(st.mascot(true, 30), Mascot::Waiting { since: 20 });
        st.apply(&ev("UserPromptSubmit", "a", 40));
        assert_eq!(st.mascot(true, 41), Mascot::Working);
    }

    #[test]
    fn approval_resumes_work_and_stale_work_goes_idle() {
        let mut st = Store::default();
        st.apply(&ev("PermissionRequest", "a", 10));
        st.apply(&ev("PostToolUse", "a", 20));
        assert_eq!(st.mascot(true, 21), Mascot::Working);
        assert_eq!(st.mascot(true, 20 + STALE_WORKING_MS), Mascot::Idle);
    }

    #[test]
    fn dead_process_drops_session() {
        let mut st = Store::default();
        st.apply(&ev("Stop", "a", 1));
        st.retain_alive(|pid| pid != 42);
        assert_eq!(st.mascot(false, 0), Mascot::Sleeping);
    }

    #[test]
    fn reminder_cycle() {
        let m = 60_000;
        let reminder = |now, since, attention| reminder_every(now, since, attention, REMIND_INTERVAL_MS);
        assert_eq!(reminder(4 * m, 0, false), Reminder { walking: false, bubble: false });
        assert_eq!(reminder(5 * m + 1_000, 0, false), Reminder { walking: false, bubble: true });
        assert_eq!(reminder(6 * m, 0, false), Reminder { walking: true, bubble: false });
        assert_eq!(reminder(10 * m + 2_000, 0, false), Reminder { walking: false, bubble: true });
        assert_eq!(reminder(1_000, 0, true), Reminder { walking: false, bubble: true });
        assert_eq!(reminder(60_000, 0, true), Reminder { walking: false, bubble: false });
    }
}
