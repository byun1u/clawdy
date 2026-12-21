//! Claude Desktop chats (PROTOCOL §6, docs/macos.md §6; needs Accessibility): Claude Desktop's
//! web content joins the accessibility tree once `AXManualAccessibility` is set on its app
//! element. Every 2 s, only while Claude Desktop runs, this thread reads the open chat: a reply is
//! in progress while the composer shows the "Stop response" button; the title is the label of the
//! "‹title›, rename session" button, in whatever language Claude Desktop shows: the labels come
//! from its own translations. Only changes go to the main thread. Titles stay in memory.
//!
//! The tree has ~300 nodes: the toolbar with the composer's buttons and the one with the title
//! are found once by a walk and then read alone (a handful of calls); a walk again when they stop
//! answering.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use objc2_application_services::AXUIElement;
use objc2_core_foundation::{CFArray, CFBoolean, CFRetained, CFString, CFType, Type};

use crate::ax;

const EVERY: Duration = Duration::from_secs(2);
/// After the attribute is set, Chromium builds the tree (about 2 s on the M1).
const SETTLE: Duration = Duration::from_secs(2);
/// A reply still in progress is reported again this often (see `run`).
const STILL_WORKING: Duration = Duration::from_secs(300);
/// A window that shows no chat is walked again at least this often (`NoChat`).
const WALK_AGAIN: Duration = Duration::from_secs(10);
/// A walk stops after this many nodes (a page of the size seen has ~300).
const MAX_NODES: usize = 4000;

/// Claude Desktop's own message ids for the labels read here (its UI is localised: the labels
/// in every language it ships are read from its bundle, `Labels::load`). Two ids each for the
/// stop and dictate buttons (two composers in its code).
const STOP_IDS: [&str; 2] = ["9PawskFnw4", "RANC4/S/j1"];
const DICTATE_IDS: [&str; 2] = ["WBSQGo9+Wa", "WdjaDoXgUM"];
/// "{name}, rename session".
const RENAME_ID: &str = "Z444Es4IIr";
/// Claude Desktop's bundle id: found by it, not by the app's folder name (a renamed or beta copy).
const BUNDLE_ID: &str = "com.anthropic.claudefordesktop";

/// The labels in every language Claude Desktop ships (English when its bundle cannot be read).
struct Labels {
    stop: Vec<String>,
    dictate: Vec<String>,
    /// The rename button's label around the title: (before, after).
    rename: Vec<(String, String)>,
}

impl Labels {
    fn english() -> Labels {
        Labels {
            stop: vec!["Stop response".into()],
            dictate: vec!["Dictate".into()],
            rename: vec![(String::new(), ", rename session".into())],
        }
    }

    /// Reads `Contents/Resources/ion-dist.asar` of the app at `app` (its `i18n/*.json`).
    fn load(app: &std::path::Path) -> Labels {
        let mut l = Labels::english();
        let files = asar_files(&app.join("Contents/Resources/ion-dist.asar"), "i18n");
        for text in files {
            let Ok(serde_json::Value::Object(map)) = serde_json::from_str(&text) else {
                continue;
            };
            let get = |id: &str| map.get(id).and_then(|v| v.as_str()).map(str::to_owned);
            l.stop.extend(STOP_IDS.iter().filter_map(|i| get(i)));
            l.dictate.extend(DICTATE_IDS.iter().filter_map(|i| get(i)));
            if let Some((a, b)) = get(RENAME_ID).and_then(|t| {
                t.split_once("{name}")
                    .map(|(a, b)| (a.to_owned(), b.to_owned()))
            }) {
                l.rename.push((a, b));
            }
        }
        for v in [&mut l.stop, &mut l.dictate] {
            v.sort();
            v.dedup();
        }
        l.rename.sort();
        l.rename.dedup();
        l
    }

    /// "‹title›, rename session" (in any language) → the title.
    fn title_of(&self, label: &str) -> Option<String> {
        self.rename.iter().find_map(|(a, b)| {
            label
                .strip_prefix(a.as_str())?
                .strip_suffix(b.as_str())
                .filter(|t| !t.trim().is_empty())
                .map(str::to_owned)
        })
    }
}

/// The text files of one folder in an Electron archive (`.asar`: a JSON index after a 16-byte
/// header, then the files; nothing is extracted to disk).
fn asar_files(path: &std::path::Path, folder: &str) -> Vec<String> {
    use std::io::{Read, Seek, SeekFrom};
    let read = || -> Option<Vec<String>> {
        let mut f = std::fs::File::open(path).ok()?;
        let mut head = [0u8; 16];
        f.read_exact(&mut head).ok()?;
        let u32_at =
            |i: usize| u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
        let (header_size, json_len) = (u32_at(4) as u64, u32_at(12) as usize);
        if json_len > 64 << 20 {
            return None;
        }
        let mut json = vec![0u8; json_len];
        f.read_exact(&mut json).ok()?;
        let index: serde_json::Value = serde_json::from_slice(&json).ok()?;
        let base = 8 + header_size;
        let entries = index.get("files")?.get(folder)?.get("files")?.as_object()?;
        let mut out = Vec::new();
        for (name, e) in entries {
            let offset = e
                .get("offset")
                .and_then(|o| o.as_str()?.parse::<u64>().ok());
            let size = e.get("size").and_then(|s| s.as_u64());
            let (Some(offset), Some(size)) = (offset, size) else {
                continue;
            };
            if !name.ends_with(".json") || size > 16 << 20 {
                continue;
            }
            let mut buf = vec![0u8; size as usize];
            if f.seek(SeekFrom::Start(base + offset)).is_ok() && f.read_exact(&mut buf).is_ok() {
                out.push(String::from_utf8_lossy(&buf).into_owned());
            }
        }
        Some(out)
    };
    read().unwrap_or_default()
}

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
    let mut labels = Labels::english();
    // the chats whose reply is in progress, by title, and when the app was last told so
    let mut working: HashMap<String, Instant> = HashMap::new();
    // processes looked at that are not Claude Desktop (their Info.plist is not read again)
    let mut others: HashMap<i32, u64> = HashMap::new();
    let mut logged = false;
    loop {
        if pid.is_none_or(|p| unsafe { libc::kill(p, 0) } != 0) {
            let found = find_pid(&mut others);
            let found_pid = found.as_ref().map(|f| f.0);
            if found_pid != pid {
                reader = Reader::default();
                if pid.is_some() {
                    working.clear();
                    on_chat(Chat::Quit);
                }
                if let Some((p, app)) = &found {
                    let p = *p;
                    labels = Labels::load(app);
                    let app = unsafe { AXUIElement::new_application(p) };
                    let yes = CFBoolean::new(true);
                    let key = CFString::from_static_str("AXManualAccessibility");
                    unsafe { app.set_attribute_value(&key, yes) };
                    std::thread::sleep(SETTLE);
                }
            }
            pid = found_pid;
        }
        // every window's open chat (title → a reply in progress); None: no answer this time
        if let Some(shown) = pid.and_then(|p| reader.read(p, &labels)) {
            if std::env::var_os("CLAWDY_LOG").is_some() && !logged {
                // counts only: titles are never logged
                eprintln!(
                    "clawdy desktop: {} window(s), {} chat(s) read",
                    reader.windows.len(),
                    shown.len()
                );
                logged = true;
            }
            for (title, &stop) in &shown {
                // said again now and then: a session that says nothing for 10 min counts as
                // no longer working (`sessions::STALE_WORKING_MS`), and a long reply says
                // nothing else
                if stop
                    && working
                        .get(title)
                        .is_none_or(|t| t.elapsed() >= STILL_WORKING)
                {
                    working.insert(title.clone(), Instant::now());
                    on_chat(Chat::Working(title.clone()));
                }
            }
            working.retain(|w, _| match shown.get(w) {
                Some(true) => true,
                Some(false) => {
                    on_chat(Chat::Finished(w.clone()));
                    false
                }
                // its window shows another chat now (or a new chat got its title) mid-reply
                None => {
                    on_chat(Chat::Gone(w.clone()));
                    false
                }
            });
        }
        std::thread::sleep(EVERY);
    }
}

/// Claude Desktop's process and its app folder: the main executable of an app whose bundle id
/// is Claude Desktop's, whatever the folder is called.
/// `others`: the processes already found to be something else (kept to those still running):
/// their `Info.plist` is not read again every 2 s while Claude Desktop is not running.
fn find_pid(others: &mut HashMap<i32, u64>) -> Option<(i32, std::path::PathBuf)> {
    let n = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    let mut pids = vec![0i32; (n.max(0) as usize) + 64];
    let n = unsafe {
        libc::proc_listallpids(
            pids.as_mut_ptr().cast(),
            (pids.len() * std::mem::size_of::<i32>()) as i32,
        )
    };
    pids.truncate(n.max(0) as usize);
    others.retain(|p, _| pids.contains(p));
    let mut buf = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    for p in pids.into_iter().filter(|&p| p > 0) {
        let len = unsafe { libc::proc_pidpath(p, buf.as_mut_ptr().cast(), buf.len() as u32) };
        // not readable now (it is starting, or it is not ours to look at): asked again
        let Some(path) = buf
            .get(..len.max(0) as usize)
            .filter(|b| !b.is_empty())
            .and_then(|b| std::str::from_utf8(b).ok())
        else {
            continue;
        };
        // looked at before, and still the same program (a process may become another one)
        let seen = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            path.hash(&mut h);
            h.finish()
        };
        if others.get(&p) == Some(&seen) {
            continue;
        }
        // the app's own executable (`X.app/Contents/MacOS/X`), not a helper inside it, nor a
        // helper app nested inside it (`Claude.app/Contents/Frameworks/Claude Helper.app`)
        let app = path
            .split_once(".app/Contents/MacOS/")
            .filter(|(app, exe)| !exe.contains('/') && !app.contains(".app/"))
            .map(|(app, _)| std::path::PathBuf::from(format!("{app}.app")));
        let Some(app) = app else {
            others.insert(p, seen);
            continue;
        };
        let Ok(plist) = std::fs::read(app.join("Contents/Info.plist")) else {
            continue;
        };
        // the exact id (a helper's is `….helper`)
        let id = format!(">{BUNDLE_ID}<");
        if plist.windows(id.len()).any(|w| w == id.as_bytes()) {
            return Some((p, app));
        }
        others.insert(p, seen);
    }
    None
}

/// Every window of Claude Desktop, each with its own toolbars (a chat per window).
#[derive(Default)]
struct Reader {
    windows: Vec<Parts>,
}

/// At most this many Claude Desktop windows are read.
const MAX_WINDOWS: usize = 8;

impl Reader {
    /// Each window's open chat: title → a reply in progress. None when the app does not answer.
    fn read(&mut self, pid: i32, l: &Labels) -> Option<HashMap<String, bool>> {
        let app = unsafe { AXUIElement::new_application(pid) };
        unsafe { app.set_messaging_timeout(0.5) };
        // the app's children, not `AXWindows`: that leaves out windows on another Space (a
        // full-screen Claude Desktop while the user is on a desktop)
        let kids = ax::attr(&app, "AXChildren")?;
        let kids = kids.downcast_ref::<CFArray>()?;
        let windows: Vec<_> = (0..kids.len())
            .filter_map(|i| ax::element(kids, i))
            .filter(|e| ax::text(e, "AXRole").as_deref() == Some("AXWindow"))
            .take(MAX_WINDOWS)
            .collect();
        if self.windows.len() != windows.len() {
            self.windows = windows.iter().map(|_| Parts::default()).collect();
        }
        // what has the keyboard: it changes when the user opens a chat (`Parts::read`)
        let focus = ax::attr(&app, "AXFocusedUIElement");
        let mut out = HashMap::new();
        for (parts, w) in self.windows.iter_mut().zip(&windows) {
            if let Some((stop, Some(title))) = parts.read(w, l, focus.as_deref()) {
                let s = out.entry(title).or_insert(false);
                *s |= stop;
            }
        }
        Some(out)
    }
}

/// One window's two toolbars, once found.
#[derive(Default)]
struct Parts {
    composer: Option<CFRetained<AXUIElement>>,
    header: Option<CFRetained<AXUIElement>>,
    /// The window showed no chat at the last walk (the home page, the Code tab, the settings).
    no_chat: Option<NoChat>,
}

/// A window without a chat is not walked every 2 s: a walk asks Claude Desktop two or three
/// things for each of its ~300 elements, hundreds of questions a second for as long as it stays
/// so. It is walked again when the keyboard focus moved (the user opened a chat, clicked into
/// its composer), then once more at the next two reads (the chat's page takes a moment to
/// come), and every `WALK_AGAIN` in any case.
struct NoChat {
    at: Instant,
    focus: Option<CFRetained<CFType>>,
    /// Reads left at which it is walked anyway.
    soon: u8,
}

impl Parts {
    /// (a reply in progress, the window's chat title), or None when it does not answer.
    /// `focus`: what has the keyboard in Claude Desktop now.
    fn read(
        &mut self,
        window: &AXUIElement,
        l: &Labels,
        focus: Option<&CFType>,
    ) -> Option<(bool, Option<String>)> {
        // a chat was read here last time: when it is not found now (its header is drawn again
        // for a moment), the next two reads walk again
        let had_chat = self.composer.is_some() && self.header.is_some();
        if let (Some(c), Some(h)) = (&self.composer, &self.header) {
            let composer = labels(c);
            let title = labels(h).iter().find_map(|t| l.title_of(t));
            if composer.iter().any(|x| l.dictate.contains(x)) && title.is_some() {
                return Some((composer.iter().any(|x| l.stop.contains(x)), title));
            }
        }
        let mut soon = if had_chat { 2 } else { 0 };
        if let Some(n) = &self.no_chat {
            let moved = n.focus.as_deref() != focus;
            if !moved && n.soon == 0 && n.at.elapsed() < WALK_AGAIN {
                return Some((false, None));
            }
            soon = if moved { 2 } else { n.soon.saturating_sub(1) };
        }
        let found = self.walk(window, l);
        self.no_chat = matches!(found, Some((_, None))).then(|| NoChat {
            at: Instant::now(),
            focus: focus.map(|f| f.retain()),
            soon,
        });
        found
    }

    /// Finds the toolbars from the window down.
    fn walk(&mut self, window: &AXUIElement, l: &Labels) -> Option<(bool, Option<String>)> {
        self.composer = None;
        self.header = None;
        let mut stack = vec![window.retain()];
        let (mut nodes, mut stop, mut title, mut any) = (0, false, None, false);
        while let Some(e) = stack.pop() {
            nodes += 1;
            if nodes > MAX_NODES {
                break;
            }
            if ax::text(&e, "AXRole").as_deref() == Some("AXButton") {
                any = true;
                let label = ax::text(&e, "AXDescription").unwrap_or_default();
                if l.stop.contains(&label) {
                    stop = true;
                }
                let parent =
                    || ax::attr(&e, "AXParent").and_then(|p| p.downcast::<AXUIElement>().ok());
                if l.dictate.contains(&label) && self.composer.is_none() {
                    self.composer = parent();
                }
                if let Some(t) = l.title_of(&label)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_comes_from_the_rename_button() {
        let l = Labels::english();
        assert_eq!(
            l.title_of("Вірш на 20 рядків, rename session").as_deref(),
            Some("Вірш на 20 рядків")
        );
        assert_eq!(l.title_of("Send message"), None);
        assert_eq!(l.title_of(", rename session"), None);
    }

    /// Reads the installed Claude Desktop's translations (skipped when it is not installed).
    #[test]
    fn labels_come_in_every_language_claude_desktop_ships() {
        let app = std::path::Path::new("/Applications/Claude.app");
        if !app.exists() {
            return;
        }
        let l = Labels::load(app);
        assert!(
            l.stop.iter().any(|s| s == "Antwort stoppen"),
            "{:?}",
            l.stop
        );
        assert!(l.dictate.len() > 1);
        assert_eq!(
            l.title_of("Gedicht, Sitzung umbenennen").as_deref(),
            Some("Gedicht")
        );
        assert_eq!(
            l.title_of("Poème, renommer la session").as_deref(),
            Some("Poème")
        );
    }
}
