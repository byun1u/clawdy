//! The menu bar's free space, kept up to date on a background thread with Accessibility
//! (`ax.rs`): the right edge of the frontmost app's menus, the left edge of the status items and
//! the Dock's tile counts.
//! The main thread only reads the latest values (`Bar::get`); nothing here blocks it.
//! AppKit's list of running apps is kept up to date by the main thread's run loop, so the main
//! thread reads it (`refresh_apps`, at the start and on every launch, quit or switch) and the
//! background readers use that copy.
//!
//! Event-driven, to stay near 0 % CPU: an app launched, quit or came to the front (workspace
//! notifications, `Bar::watch`) → read now; a launched app again 1 s and 5 s later (status items
//! often come late). Otherwise the apps that have status items are re-read every 2 s, and every
//! 5 min a full scan of every app (~3 s on the M1, mostly waiting on apps, on this thread)
//! catches items that running apps add later.

use std::collections::{HashMap, HashSet};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSRunningApplication, NSWorkspace, NSWorkspaceDidActivateApplicationNotification,
    NSWorkspaceDidLaunchApplicationNotification, NSWorkspaceDidTerminateApplicationNotification,
};
use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSNotificationName, NSObjectProtocol, NSString,
};

use crate::ax;

/// The apps with status items are re-read this often: a new item there (the system's Now Playing,
/// an app's own) knocks the pet away within it. One read is ~8 ms on this thread (M4: 6 apps, 10
/// items), mostly waiting on the apps; at 30 s the pet stood over a new item that long.
const EVERY: Duration = Duration::from_secs(2);
const FULL_SCAN: Duration = Duration::from_secs(300);
/// A launched app is read again after these (status items and Dock icons often come late).
const LATE_ITEMS: [Duration; 4] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(3),
    Duration::from_secs(5),
];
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

#[derive(Clone)]
pub struct Bar {
    edges: Arc<Mutex<Edges>>,
    poke: Sender<()>,
}

/// Keeps the workspace observers registered while it lives.
pub type Watch = Observers;

/// Notification observers that are removed when this is dropped (a dropped token alone does not
/// unregister: the center keeps the block, and what it holds, alive).
#[derive(Default)]
pub struct Observers {
    center: Option<Retained<NSNotificationCenter>>,
    tokens: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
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
        }
    }

    pub fn clear(&mut self) {
        if let Some(c) = &self.center {
            for t in self.tokens.drain(..) {
                let any: &objc2::runtime::AnyObject = t.as_ref();
                unsafe { c.removeObserver(any) };
            }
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
    pub fn start() -> Bar {
        let _ = refresh_apps();
        let (poke, rx) = mpsc::channel();
        let bar = Bar {
            edges: Arc::default(),
            poke,
        };
        let edges = bar.edges.clone();
        thread::Builder::new()
            .name("clawdy-menubar".into())
            .spawn(move || run(edges, rx))
            .ok();
        bar
    }

    /// Reads again when an app launches, quits or comes to the front (main thread).
    pub fn watch(&self) -> Watch {
        let names = unsafe {
            [
                NSWorkspaceDidLaunchApplicationNotification,
                NSWorkspaceDidTerminateApplicationNotification,
                NSWorkspaceDidActivateApplicationNotification,
            ]
        };
        let poke = self.poke.clone();
        Observers::new(
            NSWorkspace::sharedWorkspace().notificationCenter(),
            &names,
            move || {
                let _ = refresh_apps();
                let _ = poke.send(());
            },
        )
    }

    /// Read again now (our own status item went away and the others moved back).
    pub fn poke(&self) {
        let _ = self.poke.send(());
    }

    pub fn get(&self) -> Edges {
        self.edges.lock().map(|e| *e).unwrap_or_default()
    }
}

/// (pid, frontmost) of every running app, as the main thread last read them.
static APPS: Mutex<Vec<(i32, bool)>> = Mutex::new(Vec::new());
/// The Dock's pid, as the main thread last read it (0: none).
static DOCK: AtomicI32 = AtomicI32::new(0);

/// Reads the running apps and the Dock's pid for the background readers (main thread). True when
/// an app came or went since the last read: macOS sends no launch notice for apps without a
/// Dock icon (most menu bar apps; measured, macOS 27), so the top bar calls this every second
/// too, and their status items knocked the pet away only at the 5 min full scan.
pub fn refresh_apps() -> bool {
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
    let mut changed = false;
    if let Ok(mut g) = APPS.lock() {
        let pids = |v: &Vec<(i32, bool)>| v.iter().map(|a| a.0).collect::<HashSet<i32>>();
        changed = pids(&g) != pids(&apps);
        *g = apps;
    }
    let dock = NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(
        "com.apple.dock",
    ))
    .firstObject()
    .map_or(0, |a| a.processIdentifier());
    DOCK.store(dock, Ordering::Relaxed);
    changed
}

fn running() -> Vec<(i32, bool)> {
    APPS.lock().map(|g| g.clone()).unwrap_or_default()
}

fn run(edges: Arc<Mutex<Edges>>, rx: Receiver<()>) {
    let me = std::process::id() as i32;
    // status items per app
    let mut items: HashMap<i32, Vec<(f64, f64)>> = HashMap::new();
    let mut known: HashSet<i32> = HashSet::new();
    let mut late: Vec<(i32, Instant)> = Vec::new();
    let mut last_full: Option<Instant> = None;
    loop {
        let now = Instant::now();
        let apps = running();
        let alive: HashSet<i32> = apps.iter().map(|a| a.0).collect();
        items.retain(|pid, _| alive.contains(pid));
        if last_full.is_none_or(|t| t.elapsed() >= FULL_SCAN) {
            for &(pid, _) in &apps {
                if pid != me {
                    put(&mut items, pid, ax::status_items(pid));
                }
            }
            last_full = Some(now);
        } else {
            let owners: Vec<i32> = items.keys().copied().collect();
            for pid in owners {
                put(&mut items, pid, ax::status_items(pid));
            }
            for &(pid, _) in &apps {
                if !known.contains(&pid) && pid != me {
                    put(&mut items, pid, ax::status_items(pid));
                    late.extend(LATE_ITEMS.iter().map(|d| (pid, now + *d)));
                }
            }
            late.retain(|&(pid, at)| {
                if now < at {
                    return true;
                }
                if alive.contains(&pid) {
                    put(&mut items, pid, ax::status_items(pid));
                }
                false
            });
        }
        known = alive;
        let menus_right = apps
            .iter()
            .find(|a| a.1)
            .and_then(|&(pid, _)| ax::menus_right(pid));
        let status_left = items.values().flatten().map(|i| i.0).reduce(f64::min);
        let dock = dock_pid().and_then(ax::dock_counts);
        if let Ok(mut e) = edges.lock() {
            *e = Edges {
                menus_right,
                status_left,
                dock,
            };
        }
        // sleep until poked, a late read is due, or the regular re-read
        let wait = late
            .iter()
            .map(|&(_, at)| at.saturating_duration_since(Instant::now()))
            .min()
            .map_or(EVERY, |d| d.min(EVERY));
        match rx.recv_timeout(wait) {
            Ok(()) => {
                // let the menu bar lay out first (an app came forward, an item went away)
                thread::sleep(SETTLE);
                while rx.try_recv().is_ok() {}
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// The Dock's pid (any thread; `refresh_apps` reads it).
pub fn dock_pid() -> Option<i32> {
    Some(DOCK.load(Ordering::Relaxed)).filter(|&p| p > 0)
}

fn put(items: &mut HashMap<i32, Vec<(f64, f64)>>, pid: i32, found: Vec<(f64, f64)>) {
    if found.is_empty() {
        items.remove(&pid);
    } else {
        items.insert(pid, found);
    }
}
