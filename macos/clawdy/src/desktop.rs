//! Claude Desktop chats (PROTOCOL §6, docs/macos.md §6; needs Accessibility): Claude Desktop's
//! web content joins the accessibility tree once `AXManualAccessibility` is set on its app
//! element. Every 2 s, only while Claude Desktop runs, this thread reads the open chat: a reply is
//! in progress while the composer shows the "Stop response" button; the title is the label of the
//! "‹title›, rename session" button. Only changes go to the main thread. Titles stay in memory.
//!
//! The tree has ~300 nodes: the toolbar with the composer's buttons and the one with the title
//! are found once by a walk and then read alone (a handful of calls); a walk again when they stop
//! answering.

use std::time::Duration;

use objc2_application_services::AXUIElement;
use objc2_core_foundation::{CFArray, CFBoolean, CFRetained, CFString};

use crate::ax;

const EVERY: Duration = Duration::from_secs(2);
/// After the attribute is set, Chromium builds the tree (about 2 s on the M1).
const SETTLE: Duration = Duration::from_secs(2);
/// A walk stops after this many nodes (a page of the size seen has ~300).
const MAX_NODES: usize = 4000;

const STOP: &str = "Stop response";
const DICTATE: &str = "Dictate";
const RENAME: &str = ", rename session";

/// What the main thread hears about the open chat.
pub enum Chat {
    /// A reply started in the chat with this title.
    Working(String),
    /// The reply in this chat ended (waiting or idle: the main thread decides).
    Finished(String),
    /// This chat is no longer followed: another chat opened mid-reply.
    Gone(String),
    /// Claude Desktop quit: its chats go.
    Quit,
}

/// Starts the thread (once; only with the Accessibility permission).
pub fn watch(on_chat: impl Fn(Chat) + Send + 'static) {
    let _ = std::thread::Builder::new()
        .name("clawdy-desktop".into())
        .spawn(move || run(on_chat));
}

fn run(on_chat: impl Fn(Chat)) {
    let mut pid: Option<i32> = None;
    let mut reader = Reader::default();
    let mut working: Option<String> = None;
    loop {
        if pid.is_none_or(|p| unsafe { libc::kill(p, 0) } != 0) {
            let found = find_pid();
            if found != pid {
                reader = Reader::default();
                if pid.is_some() {
                    working = None;
                    on_chat(Chat::Quit);
                }
                if let Some(p) = found {
                    let app = unsafe { AXUIElement::new_application(p) };
                    let yes = CFBoolean::new(true);
                    let key = CFString::from_static_str("AXManualAccessibility");
                    unsafe { app.set_attribute_value(&key, yes) };
                    std::thread::sleep(SETTLE);
                }
            }
            pid = found;
        }
        let read = pid.and_then(|p| reader.read(p));
        match (working.take(), read) {
            (None, Some((true, Some(t)))) => {
                on_chat(Chat::Working(t.clone()));
                working = Some(t);
            }
            (Some(w), Some((true, Some(t)))) if t != w => {
                // renamed (a new chat gets its title) or another chat opened mid-reply
                on_chat(Chat::Gone(w));
                on_chat(Chat::Working(t.clone()));
                working = Some(t);
            }
            (Some(w), Some((false, Some(t)))) if t == w => on_chat(Chat::Finished(w)),
            (Some(w), Some((false, _))) => on_chat(Chat::Gone(w)),
            // unchanged, or the tree did not answer this time
            (w, _) => working = w,
        }
        std::thread::sleep(EVERY);
    }
}

/// Claude Desktop's process (its executable inside `Claude.app`).
fn find_pid() -> Option<i32> {
    let n = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    let mut pids = vec![0i32; (n.max(0) as usize) + 64];
    let n = unsafe {
        libc::proc_listallpids(
            pids.as_mut_ptr().cast(),
            (pids.len() * std::mem::size_of::<i32>()) as i32,
        )
    };
    pids.truncate(n.max(0) as usize);
    let mut buf = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    pids.into_iter().filter(|&p| p > 0).find(|&p| {
        let len = unsafe { libc::proc_pidpath(p, buf.as_mut_ptr().cast(), buf.len() as u32) };
        len > 0 && buf[..len as usize].ends_with(b"/Claude.app/Contents/MacOS/Claude")
    })
}

/// The two toolbars, once found.
#[derive(Default)]
struct Reader {
    composer: Option<CFRetained<AXUIElement>>,
    header: Option<CFRetained<AXUIElement>>,
}

impl Reader {
    /// (a reply in progress, the open chat's title), or None when the tree does not answer.
    fn read(&mut self, pid: i32) -> Option<(bool, Option<String>)> {
        if let (Some(c), Some(h)) = (&self.composer, &self.header) {
            let composer = labels(c);
            let title = labels(h).iter().find_map(|l| title_of(l));
            if composer.iter().any(|l| l == DICTATE) && title.is_some() {
                return Some((composer.iter().any(|l| l == STOP), title));
            }
        }
        self.walk(pid)
    }

    /// Finds the toolbars from the app element down.
    fn walk(&mut self, pid: i32) -> Option<(bool, Option<String>)> {
        self.composer = None;
        self.header = None;
        let app = unsafe { AXUIElement::new_application(pid) };
        unsafe { app.set_messaging_timeout(0.5) };
        let mut stack = vec![app];
        let (mut nodes, mut stop, mut title, mut any) = (0, false, None, false);
        while let Some(e) = stack.pop() {
            nodes += 1;
            if nodes > MAX_NODES {
                break;
            }
            if ax::text(&e, "AXRole").as_deref() == Some("AXButton") {
                any = true;
                let label = ax::text(&e, "AXDescription").unwrap_or_default();
                if label == STOP {
                    stop = true;
                }
                let parent =
                    || ax::attr(&e, "AXParent").and_then(|p| p.downcast::<AXUIElement>().ok());
                if label == DICTATE && self.composer.is_none() {
                    self.composer = parent();
                }
                if let Some(t) = title_of(&label)
                    && title.is_none()
                {
                    title = Some(t);
                    self.header = parent();
                }
            }
            if let Some(kids) = ax::attr(&e, "AXChildren")
                && let Some(kids) = kids.downcast_ref::<CFArray>()
            {
                stack.extend((0..kids.len()).filter_map(|i| ax::element(kids, i)));
            }
        }
        any.then_some((stop, title))
    }
}

/// The labels of an element's child buttons.
fn labels(parent: &AXUIElement) -> Vec<String> {
    let Some(kids) = ax::attr(parent, "AXChildren") else {
        return Vec::new();
    };
    let Some(kids) = kids.downcast_ref::<CFArray>() else {
        return Vec::new();
    };
    (0..kids.len())
        .filter_map(|i| ax::element(kids, i))
        .filter_map(|k| ax::text(&k, "AXDescription"))
        .collect()
}

/// "‹title›, rename session" → the title.
fn title_of(label: &str) -> Option<String> {
    label
        .strip_suffix(RENAME)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_comes_from_the_rename_button() {
        assert_eq!(
            title_of("Вірш на 20 рядків, rename session").as_deref(),
            Some("Вірш на 20 рядків")
        );
        assert_eq!(title_of("Send message"), None);
        assert_eq!(title_of(", rename session"), None);
    }
}
