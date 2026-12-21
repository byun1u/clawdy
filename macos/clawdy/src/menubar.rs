//! The menu bar's free space, kept up to date on a background thread with Accessibility
//! (`ax.rs`): the right edge of the frontmost app's menus, the left edge of the status items and
//! the Dock's tile counts.
//! The main thread only reads the latest values (`Bar::get`); nothing here blocks it.
//! AppKit's list of running apps is kept up to date by the main thread's run loop, so the main
//! thread reads it (`refresh_apps`: at the start and when an app comes, goes or comes to the
//! front; apps that send no launch notice are seen by observing the list itself,
//! `AppsObserver`) and the background readers use that copy.
//!
//! Event-driven, to stay near 0 % CPU: an app launched, quit or came to the front (workspace
//! notifications, `Bar::watch`) → read now; a launched app again 1 to 5 s later (status items and
//! Dock icons often come late). Otherwise only what a place needs is read again (`Reads`): for the
//! top bar the apps that have status items every 2 s (`EVERY`; with them an app that did not
//! answer, up to `SILENT_TRIES` reads in a row), the frontmost app's menus every 30 s (`SLOW`)
//! and, every 5 min, a full scan of every app (~3 s on the M1, mostly waiting on apps, on this
//! thread) for items that running apps add later; for the Dock its tiles every 30 s. Every read
//! asks other apps, which wakes them: nothing is read that the place does not use, and nothing
//! at all while the screen is locked (`pause`).
//! When a reading changed, the main thread is woken at once (`app::poke`): the pet's next tick
//! may be a second away.

use std::collections::{HashMap, HashSet};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use std::ffi::c_void;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSRunningApplication, NSWorkspace, NSWorkspaceDidActivateApplicationNotification,
    NSWorkspaceDidLaunchApplicationNotification, NSWorkspaceDidTerminateApplicationNotification,
};
use objc2_foundation::{
    NSDictionary, NSKeyValueObservingOptions, NSNotification, NSNotificationCenter,
    NSNotificationName, NSObject, NSObjectNSKeyValueObserverRegistration, NSObjectProtocol,
    NSString,
};

use crate::ax;

/// The apps with status items are re-read this often: a new item there (the system's Now Playing,
/// an app's own) knocks the pet away within it. One read is ~8 ms on this thread (M4: 6 apps, 10
/// items), mostly waiting on the apps; at 30 s the pet stood over a new item that long.
const EVERY: Duration = Duration::from_secs(2);
/// The frontmost app's menus and the Dock's tiles are re-read this often: an app launching,
/// quitting or coming to the front changes them, and each of those reads them at once.
const SLOW: Duration = Duration::from_secs(30);
const FULL_SCAN: Duration = Duration::from_secs(300);
/// A launched app is read again after these (status items and Dock icons often come late).
const LATE_ITEMS: [Duration; 4] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(3),
    Duration::from_secs(5),
];
/// An app that did not answer is asked again at this many reads in a row, then at the next
/// full scan (one that hangs would be waited for at every read).
const SILENT_TRIES: u32 = 5;
/// The frontmost app found without menus is asked again at this many reads.
const MENU_TRIES: u32 = 3;
/// After an event, wait this long for the menu bar to lay out before reading.
const SETTLE: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Edges {
    /// Right edge of the frontmost app's menus.
    pub menus_right: Option<f64>,
    /// Left edge of the leftmost status item (other apps' only).
    pub status_left: Option<f64>,
    /// The Dock's tiles and separators (counts survive magnification, §4).
    pub dock: Option<(usize, usize)>,
}

/// What the pet's place needs read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reads {
    /// The top bar: the app menus' edge and the status items.
    TopBar,
    /// Next to the Dock: the Dock's tiles.
    Dock,
}

#[derive(Clone)]
pub struct Bar {
    edges: Arc<Mutex<Edges>>,
    poke: Sender<()>,
}

/// Notification observers that are removed when this is dropped (a dropped token alone does not
/// unregister: the center keeps the block, and what it holds, alive).
#[derive(Default)]
pub struct Observers {
    center: Option<Retained<NSNotificationCenter>>,
    tokens: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
    /// The observer of the list of running apps (`Bar::watch`).
    apps: Option<Retained<AppsObserver>>,
}

/// `NSWorkspace`'s key that is observed for apps coming and going.
const RUNNING_APPS: &str = "runningApplications";

/// What `AppsObserver` does when the list of running apps changed.
struct OnApps(Box<dyn Fn()>);

define_class!(
    /// Told by AppKit when the list of running apps changes (key-value observing of
    /// `NSWorkspace.runningApplications`, on the main thread). macOS sends no launch notice for
    /// apps without a Dock icon (most menu bar apps; measured, macOS 27), but this list has
    /// them (checked on the M1, macOS 27.3: an app without a Dock icon came and went, each seen
    /// at once). Before this, their status items knocked the pet away only at the next full
    /// scan; then the list was asked for every second, and each app's pid in it is a round
    /// trip to Launch Services: 7 ms a second on the M1's main thread with 89 apps.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ClawdyAppsObserver"]
    #[ivars = OnApps]
    struct AppsObserver;

    impl AppsObserver {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe(
            &self,
            _key_path: Option<&NSString>,
            _object: Option<&AnyObject>,
            _change: Option<&NSDictionary>,
            _context: *mut c_void,
        ) {
            (self.ivars().0)();
        }
    }
);

impl AppsObserver {
    fn new(mtm: MainThreadMarker, on_apps: impl Fn() + 'static) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(OnApps(Box::new(on_apps)));
        unsafe { msg_send![super(this), init] }
    }
}

impl Observers {
    /// One block per name in `center`, run on the posting thread (the main one for workspace
    /// notifications).
    pub fn new(
        center: Retained<NSNotificationCenter>,
        names: &[&NSNotificationName],
        block: impl Fn() + Clone + 'static,
    ) -> Observers {
        let tokens = names
            .iter()
            .map(|name| {
                let f = block.clone();
                let rc = RcBlock::new(move |_n: NonNull<NSNotification>| f());
                unsafe {
                    center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &rc)
                }
            })
            .collect();
        Observers {
            center: Some(center),
            tokens,
            apps: None,
        }
    }

    pub fn clear(&mut self) {
        if let Some(c) = &self.center {
            for t in self.tokens.drain(..) {
                let any: &AnyObject = t.as_ref();
                unsafe { c.removeObserver(any) };
            }
        }
        if let Some(o) = self.apps.take() {
            let key = NSString::from_str(RUNNING_APPS);
            unsafe { NSWorkspace::sharedWorkspace().removeObserver_forKeyPath(&o, &key) };
        }
    }
}

impl Drop for Observers {
    fn drop(&mut self) {
        self.clear();
    }
}

impl Bar {
    /// Starts the reader thread (call once Accessibility is granted).
    pub fn start(reads: Reads) -> Bar {
        refresh_apps();
        let (poke, rx) = mpsc::channel();
        let bar = Bar {
            edges: Arc::default(),
            poke,
        };
        let edges = bar.edges.clone();
        thread::Builder::new()
            .name("clawdy-menubar".into())
            .spawn(move || run(edges, rx, reads))
            .ok();
        bar
    }

    /// Reads again when an app launches, quits or comes to the front (main thread).
    pub fn watch(&self) -> Observers {
        let names = unsafe {
            [
                NSWorkspaceDidLaunchApplicationNotification,
                NSWorkspaceDidTerminateApplicationNotification,
                NSWorkspaceDidActivateApplicationNotification,
            ]
        };
        let poke = self.poke.clone();
        let read = move || {
            refresh_apps();
            let _ = poke.send(());
        };
        let ws = NSWorkspace::sharedWorkspace();
        let mut out = Observers::new(ws.notificationCenter(), &names, read.clone());
        // apps without a Dock icon come and go with no notice: the list itself is observed
        if let Some(mtm) = MainThreadMarker::new() {
            let o = AppsObserver::new(mtm, read);
            let key = NSString::from_str(RUNNING_APPS);
            unsafe {
                ws.addObserver_forKeyPath_options_context(
                    &o,
                    &key,
                    NSKeyValueObservingOptions(0),
                    std::ptr::null_mut(),
                );
            }
            out.apps = Some(o);
        }
        out
    }

    /// Read again now (our own status item went away and the others moved back).
    pub fn poke(&self) {
        let _ = self.poke.send(());
    }

    pub fn get(&self) -> Edges {
        self.edges.lock().map(|e| *e).unwrap_or_default()
    }
}

/// The screen is locked (`pause`).
static PAUSED: AtomicBool = AtomicBool::new(false);

/// The screen was locked or unlocked: while it is locked nothing is read.
pub fn pause(on: bool) {
    PAUSED.store(on, Ordering::Relaxed);
}

/// (pid, frontmost) of every running app, as the main thread last read them.
static APPS: Mutex<Vec<(i32, bool)>> = Mutex::new(Vec::new());
/// The Dock's pid, as the main thread last read it (0: none).
static DOCK: AtomicI32 = AtomicI32::new(0);

/// Reads the running apps and the Dock's pid for the background readers (main thread): at the
/// start and when an app comes, goes or comes to the front (`Bar::watch`). Not on a timer: each
/// app's pid is a round trip to Launch Services.
pub fn refresh_apps() {
    let ws = NSWorkspace::sharedWorkspace();
    let front = ws.frontmostApplication().map(|a| a.processIdentifier());
    let apps = ws
        .runningApplications()
        .iter()
        .map(|a| {
            let pid = a.processIdentifier();
            (pid, Some(pid) == front)
        })
        .collect();
    if let Ok(mut g) = APPS.lock() {
        *g = apps;
    }
    let dock = NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(
        "com.apple.dock",
    ))
    .firstObject()
    .map_or(0, |a| a.processIdentifier());
    DOCK.store(dock, Ordering::Relaxed);
}

fn running() -> Vec<(i32, bool)> {
    APPS.lock().map(|g| g.clone()).unwrap_or_default()
}

fn run(edges: Arc<Mutex<Edges>>, rx: Receiver<()>, reads: Reads) {
    let me = std::process::id() as i32;
    // status items per app
    let mut items: HashMap<i32, Vec<(f64, f64)>> = HashMap::new();
    let mut known: HashSet<i32> = HashSet::new();
    let mut late: Vec<(i32, Instant)> = Vec::new();
    // apps that did not answer at their last read, and how many times in a row
    let mut silent: HashMap<i32, u32> = HashMap::new();
    let mut last_full: Option<Instant> = None;
    // the menus' edge and the Dock's tiles, and when they were last read
    let mut menus_right = None;
    let mut dock = None;
    let mut last_slow: Option<Instant> = None;
    // the frontmost app, and how many reads in a row found it without menus
    let (mut front, mut menu_tries) = (None, 0u32);
    // how many reads in a row the Dock did not answer, and when it is asked again
    let mut dock_tries = 0u32;
    let mut again: Option<Instant> = None;
    // an app launched, quit or came to the front since the last read (the start counts)
    let mut poked = true;
    let mut first = true;
    loop {
        if PAUSED.load(Ordering::Relaxed) {
            // a locked screen: nobody sees the bar, and every read wakes other apps
            match rx.recv_timeout(EVERY) {
                Err(RecvTimeoutError::Disconnected) => return,
                _ => poked = true, // everything again once it is unlocked
            }
            continue;
        }
        let now = Instant::now();
        let apps = running();
        let alive: HashSet<i32> = apps.iter().map(|a| a.0).collect();
        let mut slow = poked
            || last_slow.is_none_or(|t| t.elapsed() >= SLOW)
            || again.take_if(|t| now >= *t).is_some();
        let full = reads == Reads::TopBar && last_full.is_none_or(|t| t.elapsed() >= FULL_SCAN);
        let new: Vec<i32> = apps
            .iter()
            .map(|a| a.0)
            .filter(|pid| !known.contains(pid) && *pid != me)
            .collect();
        if reads == Reads::TopBar {
            items.retain(|pid, _| alive.contains(pid));
            silent.retain(|pid, _| alive.contains(pid));
            // every app at a full scan; else those with status items, the new ones, and those
            // that did not answer last time (a few times: one that never answers waits for
            // the next full scan)
            let mut ask: Vec<i32> = if full {
                last_full = Some(now);
                apps.iter().map(|a| a.0).filter(|&pid| pid != me).collect()
            } else {
                let again = silent.iter().filter(|s| *s.1 < SILENT_TRIES).map(|s| *s.0);
                items
                    .keys()
                    .copied()
                    .chain(again)
                    .chain(new.iter().copied())
                    .collect()
            };
            ask.sort_unstable();
            ask.dedup();
            for pid in ask {
                if read(&mut items, pid) {
                    silent.remove(&pid);
                } else {
                    let tries = silent.entry(pid).or_insert(0);
                    *tries += 1;
                    if *tries == 1 {
                        log(&format!(
                            "pid {pid} did not answer: asked again at the next read"
                        ));
                    }
                }
            }
        }
        // a launched app is read again later (not the apps found at the start or by a full scan)
        if !first && !full {
            late.extend(
                new.iter()
                    .flat_map(|&pid| LATE_ITEMS.iter().map(move |d| (pid, now + *d))),
            );
        }
        late.retain(|&(pid, at)| {
            if now < at {
                return true;
            }
            if alive.contains(&pid) {
                slow = true;
                if reads == Reads::TopBar && !read(&mut items, pid) {
                    silent.entry(pid).or_insert(0);
                }
            }
            false
        });
        known = alive;
        first = false;
        if slow {
            last_slow = Some(now);
            match reads {
                Reads::TopBar => match apps.iter().find(|a| a.1) {
                    Some(&(pid, _)) => {
                        if front != Some(pid) {
                            (front, menu_tries) = (Some(pid), 0);
                        }
                        match ax::menus_right(pid) {
                            Ok(Some(edge)) => menus_right = Some(edge),
                            // no menus yet (an app that builds them a moment after it came
                            // forward): asked again at the next few reads, then every `SLOW`
                            Ok(None) => {
                                menus_right = None;
                                menu_tries += 1;
                                if menu_tries <= MENU_TRIES {
                                    last_slow = None;
                                }
                            }
                            // it did not answer: the edge known stays, and it is asked again
                            // at the next read
                            Err(ax::Silent) => last_slow = None,
                        }
                    }
                    None => menus_right = None,
                },
                // a Dock that did not answer (it is busy while an app starts, which is when
                // it is asked) keeps the counts known, and is asked again soon, a few times
                Reads::Dock => match dock_pid().and_then(ax::dock_counts) {
                    Some(counts) => (dock, dock_tries) = (Some(counts), 0),
                    None => {
                        dock_tries += 1;
                        if dock_tries <= SILENT_TRIES {
                            again = Some(now + EVERY);
                        }
                    }
                },
            }
        }
        let status_left = items.values().flatten().map(|i| i.0).reduce(f64::min);
        let read = Edges {
            menus_right,
            status_left,
            dock,
        };
        let changed = edges
            .lock()
            .is_ok_and(|mut e| std::mem::replace(&mut *e, read) != read);
        if changed {
            // the pet follows at once (a new icon knocks it): its next tick may be a second
            // away while it sleeps
            crate::app::poke();
        }
        // sleep until poked, a late read is due, or the regular re-read
        let every = match reads {
            Reads::TopBar => EVERY,
            Reads::Dock => SLOW,
        };
        let wait = late
            .iter()
            .map(|l| l.1)
            .chain(again)
            .map(|at| at.saturating_duration_since(Instant::now()))
            .min()
            .map_or(every, |d| d.min(every));
        match rx.recv_timeout(wait) {
            Ok(()) => {
                // let the menu bar lay out first (an app came forward, an item went away)
                thread::sleep(SETTLE);
                while rx.try_recv().is_ok() {}
                poked = true;
            }
            Err(RecvTimeoutError::Timeout) => poked = false,
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// The Dock's pid (any thread; `refresh_apps` reads it).
pub fn dock_pid() -> Option<i32> {
    Some(DOCK.load(Ordering::Relaxed)).filter(|&p| p > 0)
}

/// Reads an app's status items; false when it did not answer in time. Such an app keeps the
/// items it had, and is asked again at the next reads (`run`): read as none, its icons were off
/// the list until the next full scan (its pid is known), and the pet stood on them. The
/// system's own menu bar agent is slow exactly when our status item comes and goes.
fn read(items: &mut HashMap<i32, Vec<(f64, f64)>>, pid: i32) -> bool {
    match ax::status_items(pid) {
        Ok(found) if found.is_empty() => {
            items.remove(&pid);
        }
        Ok(found) => {
            items.insert(pid, found);
        }
        Err(ax::Silent) => return false,
    }
    true
}

/// Diagnostics to stderr when `CLAWDY_LOG` is set.
fn log(msg: &str) {
    if std::env::var_os("CLAWDY_LOG").is_some() {
        eprintln!("clawdy menubar: {msg}");
    }
}
