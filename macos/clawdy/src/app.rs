//! The controller (docs/macos.md §1): which place the pet lives in now, and the one
//! timer that drives it.
//!
//! - The user's place and the Dock's side come from `settings` (the first run saves the
//!   default). `--place` / `--side` on the command line override them for testing, unsaved.
//! - The place used is the chosen one when it is available now; else the fallback
//!   (`placement::layout`: a Dock side without room for every animation → the top bar). It goes
//!   back by itself when the chosen place returns.
//! - Checked again when the settings change (read every 5 s: a few keys), when displays or
//!   their scaling change (`NSApplicationDidChangeScreenParametersNotification`, which also
//!   restarts the place for the new geometry), when an app launches or quits (the Dock's room),
//!   and every 30 s. A light/dark switch or a new wallpaper (the top bar's look) restarts it too;
//!   a restart keeps the same pet (`Player::moved`).
//! - A locked screen pauses everything (`com.apple.screenIsLocked`), as on Windows.
//! - A full-screen app (`look`, `screens::Cover`): the pet's windows do not show over it. It is
//!   looked for when the Space changes, often for a moment after an app switch or a click, else
//!   every 2 s. A status item is in the menu bar itself and is never covered (`item_full`).
//! - The top bar place over an app's full-screen Space (`follow_bar`): a copy of the pet shows
//!   in that app's menu bar while the bar is slid down, with its bubble and its clicks. The bar
//!   gives no notice, so the mouse is followed by its move events (`watch_mouse`, `on_move`).
//! - Spaces (`look`, `pin`, `set_spaces`): on a desktop the pet's windows are on every Space.
//!   Next to an app's full-screen Space, and for a moment after an app came to the front, they
//!   are on one Space and brought along to each desktop, so they never show in a full-screen one.
//! - Updates (PROTOCOL §7, `update.rs`): checked at start and every 24 h, and from the menu.
//! - States: hook events from the socket (`hooks.rs`) and the process watcher
//!   (`procs.rs`) feed `core::sessions::Store`; `core::behavior::Brain` turns that into the base
//!   state and reminders (PROTOCOL §5). Both arrive on background threads and wake the main
//!   thread through the main dispatch queue at once. `--demo` (or `--state <name>`) plays the
//!   test states instead.

use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver};
use std::time::Instant;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSApplicationDidChangeScreenParametersNotification, NSScreen, NSWorkspace,
    NSWorkspaceActiveSpaceDidChangeNotification, NSWorkspaceDidActivateApplicationNotification,
    NSWorkspaceDidLaunchApplicationNotification, NSWorkspaceDidTerminateApplicationNotification,
};
use objc2_foundation::{
    NSDistributedNotificationCenter, NSNotification, NSNotificationCenter, NSObjectProtocol,
    NSOperationQueue, NSRunLoop, NSRunLoopCommonModes, NSString, NSTimer,
};

use clawdy_core::anim::Shot;
use clawdy_core::behavior::{Base, Brain, Reminder, World};
use clawdy_core::sessions::{Event, InterruptWatch, OneShot, Store};
use clawdy_core::unix_ms;
use dispatch2::DispatchQueue;
use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGEventType};

use clawdy_core::behavior::{BUBBLE_MS, SNOOZE_MS};
use clawdy_core::i18n::I18n;
use clawdy_core::sessions::SessionState;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSEvent, NSEventMask, NSEventType, NSPanel, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use crate::ax;
use crate::bubble::Bubble;
use crate::demo::{STATE_MS, STATES};
use crate::desktop;
use crate::dock::{self, DockPet};
use crate::focus::{self, Target};
use crate::hooks;
use crate::l10n;
use crate::list::{List, Row};
use crate::menu::{Action, Item, Menu};
use crate::menubar;
use crate::placement::Why;
use crate::placement::{self, Choice, PlaceKind, Placed, Side};
use crate::procs::{self, Snapshot};
use crate::screens::{self, BarMouse, Cover};
use crate::settings;
use crate::topbar::{self, TopBar};
use crate::update;
use clawdy_core::i18n::Language;
use objc2_app_kit::NSApplication;
use objc2_service_management::{SMAppService, SMAppServiceStatus};

/// Make sure of the hooks this often (ms).
const HOOKS_EVERY_MS: u64 = 10 * 60 * 1000;
/// Look for an interrupted turn this often (ms, PROTOCOL §1).
const INTERRUPT_CHECK_MS: u64 = 2_000;
/// The Esc key's virtual key code.
const ESC_KEY: u16 = 53;
/// Look for a full-screen app this often (ms), besides a Space or app switch.
const COVER_MS: u64 = 2_000;
/// After a Space or app switch: look this often (ms) for this long.
const COVER_FAST_MS: u64 = 100;
const COVER_FAST_FOR_MS: u64 = 2_000;
/// Right after a click or an app switch: every frame (ms) for this long.
const COVER_FRAME_MS: u64 = 16;
const COVER_FRAME_FOR_MS: u64 = 500;
/// After an app came to the front, the pet stays on this desktop this long (ms): long enough
/// for a switch to the app's full-screen Space to end and be noticed.
const PIN_MS: u64 = 1_500;
/// Over an app's full-screen Space the menu bar slides down this long after the mouse reached
/// the top edge and goes this long after it left the bar (ms; measured on the M4, macOS 27, at
/// 30 fps: 0.22–0.24 s and 0.13–0.19 s). The copy went with the bar within a frame when the
/// mouse was read every 25 ms and these were 195 and 125: it showed 200–225 ms after the mouse
/// arrived and went 125–150 ms after it left. Now that the mouse's own events say when, these
/// are the middles of those.
const REVEAL_MS: u64 = 212;
const HIDE_MS: u64 = 137;
/// The mouse is followed there by its move events (`App::watch_mouse`), so nothing runs while
/// it rests away from the bar. Looked at this often (ms) only while the bar is slid down (a
/// menu that keeps it has no event for its closing, and the mouse's leaving came 6–66 ms late
/// as an event, measured on the M1: the copy stayed up to four frames after the bar), and when
/// the events could not be had.
const BAR_MS: u64 = 25;
/// And this often (ms) in any case: a mouse moved with no event (another program put it there).
const BAR_IDLE_MS: u64 = 500;
/// Meanwhile the Spaces are read this often (ms): the full-screen Space gone means a look now.
/// Leaving full screen takes a key or a click, and the Spaces list says so about 0.7 s later
/// (measured): often for `SPACE_INPUT_MS` after any input, else at the idle pace (a film runs
/// for hours; an app that leaves full screen by itself is still noticed).
const SPACE_MS: u64 = 100;
const SPACE_IDLE_MS: u64 = 250;
const SPACE_INPUT_MS: u64 = 2_000;
/// A full-screen window still on the pet's Space this long after it pinned the pet hides it (ms).
const COVER_SETTLE_MS: u64 = 1_000;
/// Check the place again at least this often (ms).
const CHECK_MS: u64 = 30_000;
/// Read the settings this often (ms): for `defaults write` from a terminal (the app's own menu
/// applies its changes at once).
const SETTINGS_MS: u64 = 5_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Want {
    TopBar,
    Dock(Side),
}

enum Host {
    TopBar(Box<TopBar>),
    Dock(Box<DockPet>),
}

impl Host {
    fn want(&self) -> Want {
        match self {
            Host::TopBar(_) => Want::TopBar,
            Host::Dock(d) => Want::Dock(d.side()),
        }
    }
}

/// Command-line overrides (testing; not saved).
#[derive(Default)]
pub struct Overrides {
    pub place: Option<PlaceKind>,
    pub side: Option<Side>,
    pub state: Option<usize>,
    pub new_year: bool,
    /// Play every test state in turn instead of the real ones.
    pub demo: bool,
}

/// From the background threads to the main thread.
enum Msg {
    Event(Box<Event>),
    /// The open Claude Desktop chat (desktop.rs).
    Chat(desktop::Chat),
    Procs(Snapshot),
    Update(UpdateNews),
    /// A bubble to show: no Focus is on (`App::say`).
    Bubble(String),
}

/// What an update worker thread reports (PROTOCOL §7).
enum UpdateNews {
    Checked {
        manual: bool,
        result: Result<Option<update::Release>, String>,
    },
    /// The new app is in place (start it and quit), or it is not.
    Installed {
        manual: bool,
        result: Result<std::path::PathBuf, String>,
    },
}

/// Update state (PROTOCOL §7).
#[derive(Default)]
struct Updates {
    /// A check or a download is running.
    busy: bool,
    /// A newer release found by the last check.
    available: Option<update::Release>,
    /// Unix ms of the next automatic check.
    next_check: u64,
}

/// Check for updates this often while running, and again this soon after a failed check.
const UPDATE_EVERY_MS: u64 = 24 * 60 * 60 * 1000;
const UPDATE_RETRY_MS: u64 = 15 * 60 * 1000;

thread_local! {
    /// The running app, for wake-ups from the main dispatch queue (main thread only).
    static APP: RefCell<Option<Rc<RefCell<App>>>> = const { RefCell::new(None) };
    /// The current timer chain: a wake-up starts a new one, older timers do nothing.
    static GEN: Cell<u64> = const { Cell::new(0) };
}

/// The pet's click target: transparent, but it takes clicks (`ignoresMouseEvents` false).
fn hit_panel(mtm: MainThreadMarker) -> Retained<NSPanel> {
    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
        mtm.alloc(),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0)),
        NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
        NSBackingStoreType::Buffered,
        false,
    );
    unsafe { panel.setReleasedWhenClosed(false) };
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    panel.setHasShadow(false);
    panel.setIgnoresMouseEvents(false);
    panel.setLevel(26); // over the pet's panel (menu bar 24, status items 25; Dock 21)
    panel.setCollectionBehavior(screens::FOLLOW);
    panel
}

/// Mouse clicks: in our own windows (the pet, the list) and anywhere else (closes the list).
/// Esc in the open list or menu (they take the keyboard while open) closes them.
fn monitors() -> Vec<Retained<AnyObject>> {
    let mask = NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown;
    let local = RcBlock::new(|e: NonNull<NSEvent>| -> *mut NSEvent {
        on_click(unsafe { e.as_ref() }, true);
        e.as_ptr()
    });
    let global = RcBlock::new(|e: NonNull<NSEvent>| on_click(unsafe { e.as_ref() }, false));
    let mut out = Vec::new();
    if let Some(m) = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &local) }
    {
        out.push(m);
    }
    if let Some(m) = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &global) {
        out.push(m);
    }
    let keys = RcBlock::new(|e: NonNull<NSEvent>| -> *mut NSEvent {
        if unsafe { e.as_ref() }.keyCode() != ESC_KEY {
            return e.as_ptr();
        }
        if let Some(app) = APP.with(|a| a.borrow().clone())
            && let Ok(mut a) = app.try_borrow_mut()
        {
            a.list.close();
            a.menu.close();
        }
        std::ptr::null_mut() // handled
    });
    if let Some(m) = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &keys)
    } {
        out.push(m);
    }
    out
}

/// A click: on the pet toggles the list; on a row brings that session forward; elsewhere closes
/// the list; on the bubble opens the list. Right click on the pet: the menu.
fn on_click(e: &NSEvent, ours: bool) {
    let (Some(mtm), Some(app)) = (MainThreadMarker::new(), APP.with(|a| a.borrow().clone())) else {
        return;
    };
    let Ok(mut a) = app.try_borrow_mut() else {
        return;
    };
    // whatever the click opens or closes (the list, the menu), the next tick is a whole one
    a.rest_at = 0;
    let window = if ours { e.window(mtm) } else { None };
    let p = NSEvent::mouseLocation();
    if let Some(w) = window.as_deref() {
        if a.menu.owns(w) {
            // like a macOS menu: a row with an action runs it and closes the menu; a click on a
            // group row, a separator or a disabled row keeps it open
            if let Some(action) = a.menu.clicked(p) {
                a.menu.close();
                a.act(mtm, action);
            }
            return;
        }
        if a.list.owns(w) {
            // a row: that session comes forward; beside the rows nothing happens (as on Windows)
            if let Some(t) = a.list.clicked(p) {
                focus::focus(t);
                a.list.close();
            }
            return;
        }
        // a click on the bubble opens the list (as on Windows)
        if a.bubble.owns(w) && e.r#type() == NSEventType::LeftMouseDown {
            a.menu.close();
            a.open_list(mtm);
            return;
        }
        let on_pet = std::ptr::eq(w, &**a.hit as &objc2_app_kit::NSWindow)
            || match &a.host {
                Host::TopBar(t) => t.owns(mtm, w),
                Host::Dock(_) => false,
            };
        // only the drawn pixels are the pet (as on Windows): next to it is a click elsewhere
        let on_pet = on_pet && a.pet_drawn_at(p);
        if on_pet && e.r#type() == NSEventType::LeftMouseDown {
            a.menu.close();
            if a.list.is_open() {
                a.list.close();
            } else {
                a.open_list(mtm);
            }
            return;
        }
        if on_pet && e.r#type() == NSEventType::RightMouseDown {
            a.list.close();
            if a.menu.is_open() {
                a.menu.close();
            } else {
                a.open_menu(mtm);
            }
            return;
        }
    }
    a.list.close();
    a.menu.close();
    // a click elsewhere may put an app in a full-screen mode of its own (a call's button):
    // look often for a moment
    a.space.set(true);
    poke();
}

/// The mouse moved while an app's full-screen Space is shown (`App::watch_mouse`): a tick now
/// when it came to the screen's top edge or the menu bar's zone, or left them.
fn on_move() {
    let (Some(mtm), Some(app)) = (MainThreadMarker::new(), APP.with(|a| a.borrow().clone())) else {
        return;
    };
    let moved = app
        .try_borrow()
        .is_ok_and(|a| a.watch_bar && screens::bar_mouse(mtm, a.bar_keep) != a.bar_seen);
    if moved {
        poke();
    }
}

/// Wakes the main thread now (from any thread).
pub(crate) fn poke() {
    DispatchQueue::main().exec_async(|| {
        if let (Some(mtm), Some(app)) = (MainThreadMarker::new(), APP.with(|a| a.borrow().clone()))
        {
            wake(app, mtm, false);
        }
    });
}

/// The processes that may own the menu bar's Focus item: `MenuBarAgent` (macOS 27), Control
/// Centre (before it). Main thread.
fn focus_owners() -> Vec<i32> {
    ["com.apple.MenuBarAgent", "com.apple.controlcenter"]
        .iter()
        .filter_map(|id| {
            objc2_app_kit::NSRunningApplication::runningApplicationsWithBundleIdentifier(
                &NSString::from_str(id),
            )
            .firstObject()
            .map(|a| a.processIdentifier())
        })
        .collect()
}

/// The user set the Focus item to show always (System Settings → Control Centre): then it
/// says nothing about a Focus being on, and one must not be assumed. Control Centre keeps such
/// choices per host as a number with bit 16 for "always" (seen on the M1, macOS 27.3:
/// `KeyboardBrightness` 18 shown always, `Spotlight` 8 hidden; no `FocusModes` key with the
/// default "when active"; the key's name is from earlier systems, to check on a Mac set so).
fn focus_item_always() -> bool {
    use objc2_core_foundation::{
        CFNumber, CFPreferencesCopyValue, CFString, kCFPreferencesCurrentHost,
        kCFPreferencesCurrentUser,
    };
    let value = unsafe {
        CFPreferencesCopyValue(
            &CFString::from_static_str("FocusModes"),
            &CFString::from_static_str("com.apple.controlcenter"),
            kCFPreferencesCurrentUser,
            kCFPreferencesCurrentHost,
        )
    };
    value
        .as_deref()
        .and_then(|v| v.downcast_ref::<CFNumber>())
        .and_then(|n| n.as_i64())
        .is_some_and(|n| n & 16 != 0)
}

/// Time since the last keyboard or mouse input (no permission needed).
fn user_idle_ms() -> u64 {
    let s = CGEventSource::seconds_since_last_event_type(
        CGEventSourceStateID::CombinedSessionState,
        CGEventType(u32::MAX), // kCGAnyInputEventType
    );
    (s.max(0.0) * 1000.0) as u64
}

struct App {
    host: Host,
    choice: Choice,
    over: Overrides,
    /// Something changed: decide the place again (and restart it for new display geometry).
    dirty: Rc<Cell<bool>>,
    restart: Rc<Cell<bool>>,
    /// The screen is locked: everything pauses (PROTOCOL §5.3, as on Windows).
    locked: Rc<Cell<bool>>,
    /// Another Space or app came to the front: look for a full-screen app now.
    space: Rc<Cell<bool>>,
    /// A full-screen app and the pet's windows (`screens::Cover`).
    cover: Cover,
    /// The pet is a status item and an app's full-screen Space is shown (never covered: it slides
    /// down with the bar, but its bubble must not stay while the bar is up).
    item_full: bool,
    /// An app's full-screen Space is shown: the menu bar is followed (`follow_bar`).
    watch_bar: bool,
    /// The menu bar is slid down over it now; the mouse at the top edge since, out of the bar
    /// since; the next look at the bar that is due without a mouse move (`follow_bar`).
    bar_shown: bool,
    top_since: Option<u64>,
    left_since: Option<u64>,
    bar_at: u64,
    /// Where the mouse was at the last look, and the monitor of its moves (`watch_mouse`).
    bar_seen: BarMouse,
    mouse: Option<Retained<AnyObject>>,
    /// Accessibility was allowed when the place started (`upkeep` follows a change).
    trusted: bool,
    /// The next look at the Spaces while one of an app's full-screen Spaces is shown.
    space_at: u64,
    /// The last tick found the screen locked.
    was_locked: bool,
    /// When the rest of a tick is next due (the pet's frame, the settings, the bubble): a tick
    /// that is due only for the bar or the Space before that stops there (`tick`). 0: now.
    rest_at: u64,
    /// A shown bar stays while the mouse is this far from the screen's top (points).
    bar_keep: f64,
    /// The click target is over the pet's copy in a full-screen Space's menu bar.
    hit_in_full: bool,
    /// Since when `cover` is what it is (ms since start).
    cover_since: u64,
    /// The pet's windows are on every Space (else on one, brought along: `screens::EVERY`).
    every: bool,
    /// Kept on this desktop until then (an app came to the front).
    pinned_until: u64,
    /// When to look for a full-screen app again (ms since start).
    covered_at: u64,
    /// Look often until then (a Space or app switch just happened).
    cover_fast_until: u64,
    _observers: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
    checked: u64,
    settings_read: u64,
    /// The main screen's wallpaper: the see-through menu bar takes its light or dark look from
    /// it (macOS 26+), so a new one restarts the place to read the look again.
    wallpaper: Option<String>,
    start: Instant,
    state: usize,
    state_since: u64,
    rx: Receiver<Msg>,
    /// For the update worker threads.
    tx: mpsc::Sender<Msg>,
    update: Updates,
    store: Store,
    /// Notices a turn the user interrupted (no hook runs then, PROTOCOL §1).
    interrupts: InterruptWatch,
    /// Claude Desktop's open chat is read (desktop.rs; once Accessibility is granted).
    desktop_watched: bool,
    /// When to make sure of the hooks again (ms since start; `drain`).
    hooks_at: u64,
    interrupts_at: u64,
    brain: Brain,
    claude_running: bool,
    /// Last "activity" (Claude was started), Unix ms.
    last_activity: u64,
    last_base: Option<Base>,
    i18n: I18n,
    bubble: Bubble,
    /// The bubble's text and until when it shows (Unix ms).
    bubble_text: Option<(String, u64)>,
    list: List,
    menu: Menu,
    /// A transparent panel over the pet that takes its clicks (the pet's own panel lets clicks
    /// through to the menus or apps under it).
    hit: Retained<NSPanel>,
    /// Reminders wait until then (the list was opened, PROTOCOL §5.3).
    snooze_until: u64,
    _monitors: Vec<Retained<AnyObject>>,
    /// The New Year look is in effect (theme setting and date, or `--new-year`).
    new_year: bool,
    /// New Year: the beanie falls off next at (Unix ms), every 3–6 min while idle.
    next_hat_fall: u64,
}

/// Starts the app; false when another Clawdy already runs (the caller quits).
pub fn run(mtm: MainThreadMarker, over: Overrides) -> bool {
    let (tx, rx) = mpsc::channel();
    let events = tx.clone();
    let updates_tx = tx.clone();
    match hooks::serve(move |e| {
        let _ = events.send(Msg::Event(Box::new(e)));
        poke();
    }) {
        Ok(()) => {}
        Err(hooks::ServeError::AlreadyRunning) => {
            log("another Clawdy is running");
            return false;
        }
        Err(e) => log(&format!("no hook socket: {e:?}")), // the pet still runs, without states
    }
    // hooks right away (Claude Code may be running already, or installed after Clawdy)
    std::thread::spawn(hooks::ensure);
    procs::watch(move |snap| {
        let _ = tx.send(Msg::Procs(snap));
        poke();
    });
    // what an earlier update left next to the app (the old app among it)
    std::thread::spawn(update::remove_old_work);
    let choice = effective(settings::load(), &over);
    let new_year = over.new_year || settings::new_year_now();
    let host = start_host(mtm, want(mtm, choice, None), new_year);
    let dirty = Rc::new(Cell::new(false));
    let restart = Rc::new(Cell::new(false));
    let locked = Rc::new(Cell::new(false));
    let space = Rc::new(Cell::new(false));
    let observers = observe(
        dirty.clone(),
        restart.clone(),
        locked.clone(),
        space.clone(),
    );
    let state = over.state.unwrap_or(0);
    let hit = hit_panel(mtm);
    let mut app = App {
        rx,
        tx: updates_tx,
        update: Updates::default(),
        store: Store::default(),
        interrupts: InterruptWatch::default(),
        desktop_watched: false,
        hooks_at: HOOKS_EVERY_MS,
        interrupts_at: 0,
        brain: Brain::default(),
        claude_running: false,
        last_activity: unix_ms(),
        last_base: None,
        i18n: l10n::load(),
        bubble: Bubble::new(mtm),
        bubble_text: None,
        list: List::new(mtm),
        menu: Menu::new(mtm),
        hit,
        snooze_until: 0,
        _monitors: monitors(),
        new_year,
        next_hat_fall: unix_ms() + 180_000,
        host,
        choice,
        over,
        dirty,
        restart,
        locked,
        space,
        cover: Cover::Shown,
        item_full: false,
        watch_bar: false,
        bar_shown: false,
        top_since: None,
        left_since: None,
        bar_at: u64::MAX,
        bar_seen: BarMouse::default(),
        mouse: None,
        space_at: 0,
        was_locked: false,
        rest_at: 0,
        bar_keep: 0.0,
        hit_in_full: false,
        cover_since: 0,
        every: false,
        pinned_until: 0,
        covered_at: 0,
        cover_fast_until: 0,
        _observers: observers,
        checked: 0,
        settings_read: 0,
        wallpaper: wallpaper(mtm),
        trusted: ax::trusted(),
        start: Instant::now(),
        state,
        state_since: 0,
    };
    if app.demo() {
        app.enter_state();
    }
    // at every start until it is allowed (the owner, 2026-12-22)
    if !ax::trusted() && !hooks::not_installed() {
        app.show_guide(mtm);
    }
    if hooks::installed_copy() && !app.demo() {
        std::thread::spawn(start_at_login_once);
    }
    let app = Rc::new(RefCell::new(app));
    APP.with(|a| *a.borrow_mut() = Some(app.clone()));
    wake(app, mtm, false);
    true
}

/// "Start with the system" is on by default, as the Windows installer has it (the owner,
/// 2026-12-22): the first start of an installed copy switches it on, once. After that it is the
/// user's: switched off in the menu or in System Settings, it stays off. Talks to a system
/// service: call it off the main thread.
fn start_at_login_once() {
    if settings::login_item_set() {
        return;
    }
    let service = unsafe { SMAppService::mainAppService() };
    let status = unsafe { service.status() };
    // "requires approval": the user has switched it off in System Settings
    if status != SMAppServiceStatus::Enabled && status != SMAppServiceStatus::RequiresApproval {
        let r = unsafe { service.registerAndReturnError() };
        log(&format!("start at login, by default: {r:?}"));
        if r.is_err() {
            return; // tried again at the next start
        }
    }
    settings::mark_login_item_set();
}

/// Diagnostics to stderr when `CLAWDY_LOG` is set.
fn log(msg: &str) {
    if std::env::var_os("CLAWDY_LOG").is_some() {
        // seconds of the wall clock (to line up with recordings)
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64() % 1000.0);
        eprintln!("clawdy app {t:.4}: {msg}");
    }
}

fn effective(mut c: Choice, over: &Overrides) -> Choice {
    if let Some(p) = over.place {
        c.place = p;
    }
    if let Some(s) = over.side {
        c.dock_side = s;
    }
    c
}

/// The place to use now for the user's choice (`placement::layout` decides the fallbacks).
/// `host`: where the pet stays unless this says otherwise (None: it starts there anew, so what the
/// place read before does not count). The Dock place and this must go by the same readings, or
/// the pet is moved back and forth.
fn want(mtm: MainThreadMarker, choice: Choice, host: Option<&Host>) -> Want {
    let r = match host {
        Some(Host::Dock(d)) => d.readings(mtm),
        _ if choice.place == PlaceKind::Dock => match (dock::readings_now(mtm), host) {
            (Some(r), _) => r,
            (None, Some(h)) => return h.want(),
            (None, None) => screens::dock_readings(mtm),
        },
        _ => screens::dock_readings(mtm),
    };
    let l = placement::layout(&r, choice);
    let w = match l.place {
        Placed::Dock { side, .. } => Want::Dock(side),
        // the status item and the panel are both the top bar
        _ => Want::TopBar,
    };
    log(&format!("{:?} → {w:?} ({:?})", choice.place, l.fallback));
    w
}

fn start_host(mtm: MainThreadMarker, w: Want, new_year: bool) -> Host {
    match w {
        Want::Dock(side) => match dock::start(mtm, new_year, side) {
            Some(d) => Host::Dock(Box::new(d)),
            // the precise readings (AX) found no room after all
            None => Host::TopBar(Box::new(topbar::start(mtm, new_year))),
        },
        Want::TopBar => Host::TopBar(Box::new(topbar::start(mtm, new_year))),
    }
}

/// The main screen's wallpaper file, to notice a new one.
fn wallpaper(mtm: MainThreadMarker) -> Option<String> {
    let screen = NSScreen::mainScreen(mtm)?;
    let url = NSWorkspace::sharedWorkspace().desktopImageURLForScreen(&screen)?;
    url.path().map(|p| p.to_string())
}

fn observe(
    dirty: Rc<Cell<bool>>,
    restart: Rc<Cell<bool>>,
    locked: Rc<Cell<bool>>,
    space: Rc<Cell<bool>>,
) -> Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>> {
    let mut out = Vec::new();
    // the screen locks and unlocks (distributed notifications the login window posts)
    for (name, on) in [
        ("com.apple.screenIsLocked", true),
        ("com.apple.screenIsUnlocked", false),
    ] {
        let locked = locked.clone();
        let block = RcBlock::new(move |_n: NonNull<NSNotification>| {
            locked.set(on);
            menubar::pause(on);
            poke();
        });
        out.push(unsafe {
            NSDistributedNotificationCenter::defaultCenter()
                .addObserverForName_object_queue_usingBlock(
                    Some(&NSString::from_str(name)),
                    None,
                    Some(&NSOperationQueue::mainQueue()),
                    &block,
                )
        });
    }
    let screen = restart.clone();
    let screen_block = RcBlock::new(move |_n: NonNull<NSNotification>| {
        screen.set(true);
        poke();
    });
    out.push(unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(NSApplicationDidChangeScreenParametersNotification),
            None,
            None,
            &screen_block,
        )
    });
    // light/dark appearance switched: the bar's look and the snow follow (restart)
    let theme = restart.clone();
    let theme_block = RcBlock::new(move |_n: NonNull<NSNotification>| {
        theme.set(true);
        poke();
    });
    out.push(unsafe {
        NSDistributedNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(&NSString::from_str(
                "AppleInterfaceThemeChangedNotification",
            )),
            None,
            Some(&NSOperationQueue::mainQueue()),
            &theme_block,
        )
    });
    let ws = NSWorkspace::sharedWorkspace().notificationCenter();
    for name in unsafe {
        [
            NSWorkspaceDidLaunchApplicationNotification,
            NSWorkspaceDidTerminateApplicationNotification,
        ]
    } {
        let dirty = dirty.clone();
        let block = RcBlock::new(move |_n: NonNull<NSNotification>| {
            dirty.set(true);
            poke();
        });
        out.push(unsafe {
            ws.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
        });
    }
    // another Space: decide at once whether the pet goes there (a desktop) or not (an app's
    // full-screen Space), before anything else runs
    let switched = RcBlock::new(|_n: NonNull<NSNotification>| {
        if let (Some(mtm), Some(app)) = (MainThreadMarker::new(), APP.with(|a| a.borrow().clone()))
            && let Ok(mut a) = app.try_borrow_mut()
        {
            let now = a.now();
            a.look(mtm, now, true);
        }
        poke();
    });
    out.push(unsafe {
        ws.addObserverForName_object_queue_usingBlock(
            Some(NSWorkspaceActiveSpaceDidChangeNotification),
            None,
            Some(&NSOperationQueue::mainQueue()),
            &switched,
        )
    });
    // an app came to the front: it may go full screen, or take the user to its full-screen
    // Space (the pet stays on this desktop for that, at once)
    for name in unsafe { [NSWorkspaceDidActivateApplicationNotification] } {
        let space = space.clone();
        let block = RcBlock::new(move |_n: NonNull<NSNotification>| {
            if let Some(app) = APP.with(|a| a.borrow().clone())
                && let Ok(mut a) = app.try_borrow_mut()
            {
                let now = a.now();
                a.pin(now);
            }
            space.set(true);
            poke();
        });
        out.push(unsafe {
            ws.addObserverForName_object_queue_usingBlock(
                Some(name),
                None,
                Some(&NSOperationQueue::mainQueue()),
                &block,
            )
        });
    }
    out
}

impl App {
    /// What Accessibility is for and how to allow it (`guide.rs`).
    fn show_guide(&self, mtm: MainThreadMarker) {
        // the place reads with the permission from its start on
        let (dirty, restart) = (self.dirty.clone(), self.restart.clone());
        crate::guide::show(mtm, &self.i18n, move || {
            restart.set(true);
            dirty.set(true);
            poke();
        });
    }

    fn now(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    fn demo(&self) -> bool {
        self.over.demo || self.over.state.is_some()
    }

    /// Looks for a full-screen app and moves the pet's windows on (`screens::Cover`).
    /// `switched`: the Space shown just changed.
    fn look(&mut self, mtm: MainThreadMarker, now: u64, switched: bool) {
        let spaces = screens::spaces();
        let own_space = spaces.is_some_and(|s| s.current_full);
        let mut full = screens::full_screen_app(mtm, spaces);
        // a status item lives in the menu bar itself: over a full-screen app it slides down with
        // the bar and goes on living there (the user's wish), so it is never covered; only its
        // snow panel is, and its bubble while the bar is up
        let was_item_full = std::mem::replace(&mut self.item_full, false);
        if let Host::TopBar(t) = &mut self.host {
            t.set_full_spaces(mtm, spaces.is_none_or(|s| s.any_full));
        }
        if let Host::TopBar(t) = &mut self.host
            && t.in_bar()
        {
            t.cover_snow(full, own_space);
            self.item_full = full;
            full = false;
        }
        if self.item_full && !was_item_full {
            // as for the panel below: no list or menu left over a full-screen app
            self.list.close();
            self.menu.close();
        }
        let on_space = || match &self.host {
            Host::TopBar(t) => t.on_active_space(),
            Host::Dock(d) => d.on_active_space(),
        };
        let next = match (self.cover, full) {
            (_, false) => Cover::Shown,
            // switched to an app's full-screen Space: the pet stays on its desktop, unseen here
            (Cover::Hidden, true) => Cover::Hidden,
            (_, true) if switched => Cover::Away,
            // a full-screen window on the pet's desktop: invisible at once
            (Cover::Shown, true) => Cover::Pinned,
            // it went to its own full-screen Space, the pet stayed: visible again, to slide back
            // in with the desktop
            (Cover::Pinned, true) if !on_space() => Cover::Away,
            // still on the pet's desktop: a full-screen mode on the desktop itself
            (Cover::Pinned, true) if now >= self.cover_since + COVER_SETTLE_MS => Cover::Hidden,
            (Cover::Pinned, true) => {
                self.covered_at = self.covered_at.min(self.cover_since + COVER_SETTLE_MS);
                Cover::Pinned
            }
            (c, true) => c,
        };
        if next != self.cover {
            log(&format!("full-screen app: {next:?}"));
            if next != Cover::Shown {
                // no list or menu left over a full-screen app (opened from the pet's copy in
                // the slid-down bar they stay)
                self.list.close();
                self.menu.close();
            }
            self.cover = next;
            self.cover_since = now;
            match &mut self.host {
                Host::TopBar(t) => t.set_cover(next),
                Host::Dock(d) => d.set_cover(next),
            }
            screens::apply_cover(&self.hit, next, false);
        }
        // an app's own full-screen Space is shown: follow its menu bar (`follow_bar`)
        let watch = matches!(self.host, Host::TopBar(_))
            && (next == Cover::Away || self.item_full)
            && own_space;
        if watch != self.watch_bar {
            self.watch_bar = watch;
            self.watch_mouse(watch);
            // a mouse resting at the top edge since an earlier full-screen Space does not count
            self.top_since = None;
            self.left_since = None;
            self.space_at = now;
            if !watch {
                // the full-screen Space is going: macOS still says so for ~0.7 s and the
                // app's window covers the display a moment longer; look often meanwhile
                self.cover_fast_until = now + COVER_FAST_FOR_MS;
                self.covered_at = now + COVER_FAST_MS;
            }
        }
        self.follow_bar(mtm, now);
        // a status item over an app's full-screen Space: its snow panel stays on its desktop and
        // slides back with it (brought here by `follow_space`, it showed over the app)
        if next != Cover::Shown || self.item_full {
            return;
        }
        // on a desktop: on every Space (they stay put while desktops switch), or on this one
        // next to a full-screen Space and for a moment after an app came to the front
        // (`screens::EVERY`), so the pet never shows in a full-screen Space
        if switched {
            self.pinned_until = 0;
        }
        let every = now >= self.pinned_until && spaces.is_some_and(|s| !s.next_to_full);
        self.set_spaces(every);
        // a desktop came to the front: the pet goes there
        if switched && !every {
            match &self.host {
                Host::TopBar(t) => t.follow_space(),
                Host::Dock(d) => d.follow_space(),
            }
            screens::follow(&self.hit);
        }
    }

    /// The top bar's panel over an app's full-screen Space: the pet stays on its own desktop (it
    /// slides away and back with it, no blink), and a copy of it in the menu bar shows while the
    /// bar is slid down (the user's wish). The bar has no notice and no reading of its own (AX
    /// and the window list say the same while it is hidden): it slides down `REVEAL_MS` after the
    /// mouse reaches the screen's top edge and stays while the mouse is in it or a menu is open.
    /// A status item needs no copy of the pet (macOS slides it down with the bar), only of its
    /// snow, and `bar_shown` for its bubble.
    /// Called on every tick while that Space is shown; `bar_at` is when the next one is due for
    /// the bar (the mouse's moves bring their own, `on_move`).
    fn follow_bar(&mut self, mtm: MainThreadMarker, now: u64) {
        let Host::TopBar(t) = &mut self.host else {
            return;
        };
        // without the mouse's events it is looked at often; with them, now and then
        let mut next = now
            + if self.mouse.is_some() {
                BAR_IDLE_MS
            } else {
                BAR_MS
            };
        let mut stays = false;
        let shown = self.watch_bar && {
            let m = screens::bar_mouse(mtm, self.bar_keep);
            self.bar_seen = m;
            if !m.at_top {
                self.top_since = None;
            }
            // a menu of the bar open keeps it (read only while the mouse is out of the bar); a
            // menu closes with no notice
            let menu = self.bar_shown && !m.in_bar && screens::menu_open(mtm, t.bar_h());
            if menu {
                next = now + BAR_MS;
            }
            if m.in_bar || menu {
                self.left_since = None;
            }
            if screens::bar_stays_in_full_screen() {
                // it does not come and go: nothing to look at often
                stays = true;
                true
            } else if self.bar_shown {
                // the bar goes `HIDE_MS` after the mouse left it
                m.in_bar || menu || {
                    if self.left_since.is_none() {
                        log("the mouse left the menu bar of a full-screen app");
                    }
                    let until = *self.left_since.get_or_insert(now) + HIDE_MS;
                    next = next.min(until);
                    now < until
                }
            } else if m.at_top {
                if self.top_since.is_none() {
                    log("the mouse at the top edge over a full-screen app");
                }
                let at = *self.top_since.get_or_insert(now) + REVEAL_MS;
                if now < at {
                    next = next.min(at);
                }
                now >= at
            } else {
                false
            }
        };
        if shown && !stays {
            // while the bar is down the mouse is also looked at: its leaving is told late
            next = next.min(now + BAR_MS);
        }
        self.bar_at = if self.watch_bar { next } else { u64::MAX };
        if !shown {
            self.left_since = None;
        }
        if shown != self.bar_shown {
            log(&format!("menu bar over a full-screen app shown: {shown}"));
        }
        // the bar's depth (with the app's title bar) is read once each time it slides down
        if shown && !self.bar_shown {
            self.bar_keep = screens::full_screen_keep(mtm, t.bar_h());
            log(&format!("the bar stays down to {} pt", self.bar_keep));
        }
        self.bar_shown = shown;
        t.mirror(mtm, shown);
    }

    /// Follows the mouse by its move events while an app's full-screen Space is shown (`on_move`;
    /// mouse events need no permission). Not otherwise: every move anywhere would wake the app.
    fn watch_mouse(&mut self, on: bool) {
        if on && self.mouse.is_none() {
            let mask = NSEventMask::MouseMoved
                | NSEventMask::LeftMouseDragged
                | NSEventMask::RightMouseDragged
                | NSEventMask::OtherMouseDragged;
            let block = RcBlock::new(|_e: NonNull<NSEvent>| on_move());
            self.mouse = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &block);
        } else if !on && let Some(m) = self.mouse.take() {
            unsafe { NSEvent::removeMonitor(&m) };
        }
    }

    /// The pet's windows on every Space or on this one.
    fn set_spaces(&mut self, every: bool) {
        if every == self.every {
            return;
        }
        log(&format!("on every Space: {every}"));
        self.every = every;
        match &self.host {
            Host::TopBar(t) => t.set_spaces(every),
            Host::Dock(d) => d.set_spaces(every),
        }
        screens::set_spaces(&self.hit, every);
    }

    /// An app came to the front: it may take the user to its full-screen Space (the Space
    /// notice comes only after the switch), so the pet stays on this desktop for a moment.
    fn pin(&mut self, now: u64) {
        if self.cover == Cover::Shown && screens::spaces().is_some_and(|s| s.any_full) {
            self.pinned_until = now + PIN_MS;
            self.set_spaces(false);
        }
    }

    fn pet_drawn_at(&self, p: NSPoint) -> bool {
        match &self.host {
            Host::TopBar(t) => t.drawn_at(p),
            Host::Dock(d) => d.drawn_at(p),
        }
    }

    fn request(&mut self, shot: Shot) {
        match &mut self.host {
            Host::TopBar(t) => t.request(shot),
            Host::Dock(d) => d.request(shot),
        }
    }

    /// Hook events and process snapshots from the background threads.
    fn drain(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Event(e) => {
                    log(&format!(
                        "event {} from {} ({})",
                        e.event, e.host, e.session_id
                    ));
                    match self.store.apply(&e) {
                        Some(OneShot::Done) => self.request(Shot::Done),
                        Some(OneShot::Error) => {
                            self.request(Shot::Error);
                            // away: nobody is there to read it (PROTOCOL §5.3)
                            if user_idle_ms() < clawdy_core::behavior::AWAY_MS {
                                let text = self.i18n.t("bubble.error");
                                self.say(text);
                            }
                        }
                        None => {}
                    }
                }
                Msg::Update(news) => self.on_update(news),
                Msg::Bubble(text) => {
                    log("bubble");
                    self.bubble_text = Some((text, unix_ms() + BUBBLE_MS));
                }
                Msg::Chat(chat) => self.on_chat(chat),
                Msg::Procs(snap) => {
                    let started = snap.claude_running && !self.claude_running;
                    if started {
                        self.last_activity = unix_ms(); // Claude was just started: wake up
                    }
                    // the hooks when Claude starts and every 10 min (PROTOCOL §1). Here, with
                    // the process list, as on Windows: it comes whether the screen is locked
                    // or a full-screen app is in front (§5.3). File work: never on the main
                    // thread
                    let now = self.now();
                    if started || now >= self.hooks_at {
                        self.hooks_at = now + HOOKS_EVERY_MS;
                        std::thread::spawn(hooks::ensure);
                    }
                    self.claude_running = snap.claude_running;
                    // alive, and still Claude Code: not a program that got its number
                    self.store.retain_alive(
                        |pid| snap.pids.contains(&pid) && procs::claude_process(pid),
                        snap.taken,
                    );
                }
            }
        }
    }

    /// The open Claude Desktop chat changed (PROTOCOL §6). Its title is never logged.
    fn on_chat(&mut self, chat: desktop::Chat) {
        let now = unix_ms();
        let event = |name: &str, title: &str| Event {
            event: name.into(),
            session_id: format!("desktop-chat:{title}"),
            cwd: Some(title.into()),
            notification_type: None,
            agent: None,
            tool: None,
            host: "desktop-chat".into(),
            claude_pid: None,
            transcript: None,
            term: Default::default(),
            ts: now,
        };
        let e = match &chat {
            desktop::Chat::Working(t) => {
                log("Claude Desktop chat: working");
                self.last_activity = now;
                event("UserPromptSubmit", t)
            }
            // it waits for the user until the next message, as a console session does
            desktop::Chat::Finished(t) => {
                log("Claude Desktop chat: finished, waiting");
                event("Stop", t)
            }
            desktop::Chat::Gone(t) => event("SessionEnd", t),
            desktop::Chat::Quit => {
                // Claude Desktop quit: its chats go, as a console session whose process ended
                self.store.clear_host("desktop-chat");
                return;
            }
        };
        if self.store.apply(&e) == Some(OneShot::Done) {
            self.request(Shot::Done);
        }
    }

    /// Starts reading Claude Desktop's open chat once Accessibility is granted.
    fn watch_desktop(&mut self) {
        if self.desktop_watched || !ax::trusted() {
            return;
        }
        self.desktop_watched = true;
        let tx = self.tx.clone();
        desktop::watch(move |chat| {
            let _ = tx.send(Msg::Chat(chat));
            poke();
        });
    }

    /// The base state from the sessions (PROTOCOL §5.1) and the reminder to play (§5.3).
    fn decide(&mut self) -> Base {
        let now = unix_ms();
        // a turn the user interrupted: no hook says so, its transcript does (every 2 s)
        if now >= self.interrupts_at {
            self.interrupts_at = now + INTERRUPT_CHECK_MS;
            self.interrupts.check(&mut self.store);
        }
        let world = World {
            now,
            claude_running: self.claude_running,
            working: self.store.working_count(now),
            compacting: self.store.all_compacting(now),
            wait: self.store.wait(),
            last_activity: self.last_activity.max(self.store.last_event),
            user_idle_ms: user_idle_ms(),
            snooze_until: self.snooze_until,
            unseen: self.unseen(),
        };
        let (base, remind) = self.brain.decide(&world);
        // the beanie falls 3-6 minutes after the pet became idle, and every 3-6 while it stays
        // so (PROTOCOL §5.5): not at once on coming back to idle after a long time of work
        let hat_in = 180_000 + (now.wrapping_mul(2_654_435_761) % 180_000);
        if base == Base::Idle && self.last_base != Some(Base::Idle) {
            self.next_hat_fall = now + hat_in;
        }
        if self.new_year && base == Base::Idle && now >= self.next_hat_fall {
            // not seen: it falls another time (asked for now, the clip would wait and play
            // as the pet comes back into view)
            if !world.unseen {
                self.request(Shot::HatFall);
            }
            self.next_hat_fall = now + hat_in;
        }
        let now = world.now;
        if self.last_base != Some(base) {
            log(&format!("state: {base:?}"));
            self.last_base = Some(base);
        }
        if let Some(r) = remind {
            log(&format!("reminder: {r:?}"));
            let count = world.wait.map_or(0, |w| w.count);
            let text = match r {
                Reminder::Wave => {
                    self.request(Shot::Wave);
                    self.waiting_text(count)
                }
                Reminder::Scene => {
                    self.request(Shot::Scene);
                    self.i18n.t("bubble.attention")
                }
                Reminder::BubbleOnly => self.i18n.t("bubble.attention"),
                Reminder::Return { oldest, count } => {
                    self.request(Shot::Wave);
                    self.i18n.returned(now.saturating_sub(oldest), count)
                }
            };
            self.say(text);
        }
        base
    }

    /// The waiting sessions as list rows.
    fn rows(&self) -> Vec<Row> {
        self.store
            .waiting()
            .into_iter()
            .map(|s| Row {
                title: s.title(),
                subtitle: self.i18n.host(&s.host),
                since: s.since,
                attention: s.state == SessionState::Attention,
                error: s.error,
                target: Target {
                    host: s.host.clone(),
                    claude_pid: s.pid,
                    cwd: s.cwd.clone(),
                    term: s.term.clone(),
                },
            })
            .collect()
    }

    /// Opens the list next to the pet; opening it snoozes the reminders (PROTOCOL §5.3).
    fn open_list(&mut self, mtm: MainThreadMarker) {
        let (x, y, toward) = match &self.host {
            Host::TopBar(t) => t.anchor(mtm),
            Host::Dock(d) => d.anchor(),
        };
        // seen: the bubble does not come back when the list closes (as on Windows; after the
        // menu it does, `show_bubble`)
        self.bubble.hide();
        self.bubble_text = None;
        self.snooze_until = unix_ms() + SNOOZE_MS;
        let rows = self.rows();
        self.list.open(mtm, rows, (x, y, toward), &self.i18n);
    }

    /// The menu: three groups (where Clawdy lives with its side, theme, language), each a row
    /// with the current value and a submenu; then start at login, the move to Applications
    /// item (opened straight from a download or the disk image), Accessibility (while not granted), the update
    /// item (check, or install the one found) and quit.
    fn menu_items(&self, mtm: MainThreadMarker) -> Vec<Item> {
        let t = &self.i18n;
        let r = screens::dock_readings(mtm);
        let place_label = |p: PlaceKind| {
            t.t(match p {
                PlaceKind::TopBar => "settings.placement.menubar",
                PlaceKind::Dock => "settings.placement.dock",
            })
        };
        // where Clawdy lives: the offered places (one not available now says why; it can still be
        // chosen, Clawdy goes there when it returns), then the side for the chosen place
        let mut places = Vec::new();
        for p in placement::PLACES {
            let l = placement::layout(
                &r,
                Choice {
                    place: p,
                    ..self.choice
                },
            );
            let here = matches!(
                (p, l.place),
                (PlaceKind::Dock, Placed::Dock { .. }) | (PlaceKind::TopBar, _)
            );
            let mut e = Item::entry(place_label(p), self.choice.place == p, Action::Place(p));
            if let Item::Entry { note, .. } = &mut e {
                *note = (!here).then(|| {
                    t.t(match l.fallback {
                        Some(Why::NoRoom) => "settings.why.no_room",
                        _ => "settings.why.unavailable",
                    })
                });
            }
            places.push(e);
        }
        let side_keys = match self.choice.place {
            PlaceKind::Dock if r.dock.orientation == "left" || r.dock.orientation == "right" => {
                Some(("settings.side.above", "settings.side.below"))
            }
            PlaceKind::Dock => Some(("settings.side.left", "settings.side.right")),
            PlaceKind::TopBar => None,
        };
        if let Some((left, right)) = side_keys {
            places.push(Item::Separator);
            let current = self.choice.dock_side;
            let room = placement::dock_sides(&r);
            for (side, key) in [(Side::Left, left), (Side::Right, right)] {
                let ok = room.contains(&side);
                let mut e = Item::entry(t.t(key), current == side, Action::Side(side));
                if let Item::Entry { note, enabled, .. } = &mut e {
                    *enabled = ok;
                    *note = (!ok).then(|| t.t("settings.why.no_room"));
                }
                places.push(e);
            }
        }
        let theme = settings::theme();
        // the same order as the Windows menu
        let themes = [
            (settings::Theme::Default, "settings.theme.default"),
            (settings::Theme::NewYear, "settings.theme.newyear"),
            (settings::Theme::Auto, "settings.theme.auto"),
        ];
        let lang = settings::language();
        let langs = [
            (Language::Auto, "settings.language.auto"),
            (Language::Uk, "settings.language.uk"),
            (Language::En, "settings.language.en"),
        ];
        let value = |key: &str| t.t(key);
        let mut items = vec![
            Item::group(t.t("menu.position"), place_label(self.choice.place), places),
            Item::group(
                t.t("menu.theme"),
                value(themes.iter().find(|x| x.0 == theme).map_or("", |x| x.1)),
                themes
                    .iter()
                    .flat_map(|&(th, k)| {
                        let sep = (th == settings::Theme::Auto).then_some(Item::Separator);
                        sep.into_iter()
                            .chain([Item::entry(t.t(k), th == theme, Action::Theme(th))])
                    })
                    .collect(),
            ),
            Item::group(
                t.t("settings.language"),
                value(langs.iter().find(|x| x.0 == lang).map_or("", |x| x.1)),
                langs
                    .iter()
                    .flat_map(|&(l, k)| {
                        let e = Item::entry(t.t(k), l == lang, Action::Language(l));
                        let sep = (l == Language::Auto).then_some(Item::Separator);
                        [e].into_iter().chain(sep)
                    })
                    .collect(),
            ),
            Item::Separator,
        ];
        // opened straight from a download or the disk image: hooks and the login item need a
        // fixed place
        let installed = !hooks::not_installed();
        if installed {
            let login = unsafe { SMAppService::mainAppService().status() };
            items.push(Item::entry(
                t.t("settings.autostart"),
                login == SMAppServiceStatus::Enabled,
                Action::Autostart,
            ));
        } else {
            items.push(Item::entry(
                t.t("menu.move_to_applications"),
                false,
                Action::MoveToApplications,
            ));
        }
        // the permission is for the app in its lasting place
        if installed && !ax::trusted() {
            items.push(Item::entry(
                t.t("menu.accessibility"),
                false,
                Action::Accessibility,
            ));
        }
        let mut upd = match (&self.update.available, self.update.busy) {
            (_, true) => Item::entry(t.t("menu.update.checking"), false, Action::Update),
            (Some(r), _) => Item::entry(
                t.f("menu.update.install", &[("version", r.version.clone())]),
                false,
                Action::Update,
            ),
            (None, _) => Item::entry(t.t("menu.update.check"), false, Action::Update),
        };
        if let Item::Entry { enabled, .. } = &mut upd {
            *enabled = !self.update.busy;
        }
        items.push(upd);
        items.push(Item::Separator);
        items.push(Item::entry(t.t("menu.quit"), false, Action::Quit));
        items
    }

    fn open_menu(&mut self, mtm: MainThreadMarker) {
        let anchor = match &self.host {
            Host::TopBar(t) => t.anchor(mtm),
            Host::Dock(d) => d.anchor(),
        };
        self.bubble.hide(); // back after the menu closes if its time is not over (Windows)
        let items = self.menu_items(mtm);
        self.menu.open(mtm, items, anchor);
    }

    /// A menu entry was clicked: save the setting and apply it at once.
    fn act(&mut self, mtm: MainThreadMarker, action: Action) {
        log(&format!("menu: {action:?}"));
        match action {
            Action::Place(p) => {
                settings::set_place(p);
                self.choice.place = p;
                self.over.place = None;
                self.dirty.set(true);
            }
            Action::Side(side) => {
                settings::set_dock_side(side);
                self.choice.dock_side = side;
                self.over.side = None;
                self.restart.set(true);
            }
            Action::Theme(th) => {
                settings::set_theme(th);
                self.over.new_year = false;
                self.settings_read = 0; // re-read now: the place takes the new look
            }
            Action::Language(l) => {
                settings::set_language(l);
                self.i18n = l10n::load();
            }
            Action::Autostart => {
                let service = unsafe { SMAppService::mainAppService() };
                let on = unsafe { service.status() } == SMAppServiceStatus::Enabled;
                let r = unsafe {
                    if on {
                        service.unregisterAndReturnError()
                    } else {
                        service.registerAndReturnError()
                    }
                };
                log(&format!("start at login {}: {r:?}", !on));
            }
            Action::Accessibility => {
                if let Some(mtm) = MainThreadMarker::new() {
                    self.show_guide(mtm);
                }
            }
            Action::MoveToApplications => {
                // the copy's real folder is hidden by macOS: show Applications to drag it into
                let _ = std::process::Command::new("/usr/bin/open")
                    .arg("/Applications")
                    .spawn();
            }
            Action::Update => match self.update.available.clone() {
                Some(r) => self.install_update(r, true),
                None => self.check_updates(true),
            },
            Action::Quit => {
                hooks::close();
                NSApplication::sharedApplication(mtm).terminate(None);
            }
        }
        poke();
    }

    /// Asks GitHub for a newer release on a worker thread (PROTOCOL §7).
    fn check_updates(&mut self, manual: bool) {
        if self.update.busy {
            return;
        }
        self.update.busy = true;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = update::check();
            let _ = tx.send(Msg::Update(UpdateNews::Checked { manual, result }));
            poke();
        });
    }

    /// Downloads, checks and puts the new app in place (only for an installed copy).
    fn install_update(&mut self, release: update::Release, manual: bool) {
        if self.update.busy {
            return;
        }
        if !hooks::installed_copy() {
            log(&format!(
                "update {}: not installing a development build",
                release.version
            ));
            if manual {
                let text = self.i18n.t("bubble.update.failed");
                self.say(text);
            }
            return;
        }
        self.update.busy = true;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = update::install(&release);
            let _ = tx.send(Msg::Update(UpdateNews::Installed { manual, result }));
            poke();
        });
    }

    fn on_update(&mut self, news: UpdateNews) {
        self.update.busy = false;
        let now = unix_ms();
        match news {
            UpdateNews::Checked { manual, result } => match result {
                Ok(Some(release)) => {
                    log(&format!("update: {} is available", release.version));
                    self.update.available = Some(release.clone());
                    if manual {
                        let text = self
                            .i18n
                            .f("bubble.update.available", &[("version", release.version)]);
                        self.say(text);
                    } else {
                        self.install_update(release, false);
                    }
                }
                Ok(None) => {
                    self.update.available = None;
                    if manual {
                        let text = self.i18n.t("bubble.update.latest");
                        self.say(text);
                    }
                }
                Err(e) => {
                    log(&format!("update check failed: {e}"));
                    if manual {
                        let text = self.i18n.t("bubble.update.failed");
                        self.say(text);
                    } else {
                        self.update.next_check = self.update.next_check.min(now + UPDATE_RETRY_MS);
                    }
                }
            },
            UpdateNews::Installed { manual, result } => match result {
                Ok(app) => {
                    log(&format!("update: installed, starting {}", app.display()));
                    update::relaunch(&app);
                    hooks::close();
                    if let Some(mtm) = MainThreadMarker::new() {
                        NSApplication::sharedApplication(mtm).terminate(None);
                    }
                }
                Err(e) => {
                    log(&format!("update failed: {e}"));
                    if manual {
                        let text = self.i18n.t("bubble.update.failed");
                        self.say(text);
                    } else {
                        self.update.next_check = self.update.next_check.min(now + UPDATE_RETRY_MS);
                    }
                }
            },
        }
    }

    /// Keeps the click target over the pet.
    fn place_hit(&mut self) {
        // over a full-screen app: clicks only on the pet's copy in the slid-down menu bar
        let in_full_bar = self.cover != Cover::Shown && self.bar_shown;
        if self.cover != Cover::Shown && !in_full_bar {
            if self.hit.isVisible() {
                self.hit.orderOut(None); // no clicks caught over a full-screen app
            }
            return;
        }
        if in_full_bar != self.hit_in_full {
            self.hit_in_full = in_full_bar;
            if in_full_bar {
                self.hit.setCollectionBehavior(screens::EVERY_FULL);
            } else {
                screens::set_spaces(&self.hit, self.every);
            }
        }
        let rect = match &self.host {
            Host::TopBar(t) => t.pet_rect(),
            // hidden with an auto-hidden Dock: no clicks there
            Host::Dock(d) => d.visible().then(|| d.pet_rect()),
        };
        match rect {
            Some(r) => {
                if self.hit.frame() != r {
                    log(&format!(
                        "pet at {}x{} ({}, {})",
                        r.size.width, r.size.height, r.origin.x, r.origin.y
                    ));
                    self.hit.setFrame_display(r, false);
                }
                if !self.hit.isVisible() {
                    self.hit.orderFrontRegardless();
                }
            }
            None => self.hit.orderOut(None),
        }
    }

    fn waiting_text(&self, count: usize) -> String {
        if count > 1 {
            self.i18n
                .f("bubble.waiting.many", &[("count", count.to_string())])
        } else {
            self.i18n.t("bubble.waiting.one")
        }
    }

    /// Shows a bubble for 8 s (PROTOCOL §5.3), unless a Focus (Do Not Disturb) is on. macOS
    /// tells an app that only through the menu bar's Focus item, which needs Accessibility
    /// (`ax::shows_focus`, docs/macos.md §1.2): it is asked off the main thread (another app
    /// answers), so the bubble comes a few ms after the clip. When it cannot be told (no
    /// Accessibility, the item set to show always, no answer) the bubble shows. Away and snooze
    /// are the brain's.
    fn say(&mut self, text: String) {
        let pids = if ax::trusted() && !focus_item_always() {
            focus_owners()
        } else {
            Vec::new()
        };
        if pids.is_empty() {
            self.bubble_text = Some((text, unix_ms() + BUBBLE_MS));
            return;
        }
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            if pids.iter().any(|&pid| ax::shows_focus(pid) == Ok(true)) {
                log("a Focus is on: no bubble");
                return;
            }
            let _ = tx.send(Msg::Bubble(text));
            poke();
        });
    }

    /// The bubble follows the pet while it shows.
    fn show_bubble(&mut self, mtm: MainThreadMarker) {
        match &self.bubble_text {
            // hidden while the menu is open or the pet is unseen, the text kept (as on Windows)
            Some((_, until))
                if unix_ms() < *until
                    && (self.list.is_open()
                        || self.menu.is_open()
                        || ((self.cover != Cover::Shown || self.item_full) && !self.bar_shown)
                        || matches!(&self.host, Host::Dock(d) if !d.visible())) =>
            {
                self.bubble.hide();
            }
            Some((text, until)) if unix_ms() < *until => {
                let (x, y, toward) = match &self.host {
                    Host::TopBar(t) => t.anchor(mtm),
                    Host::Dock(d) => d.anchor(),
                };
                let text = text.clone();
                self.bubble.show(mtm, &text, (x, y), toward);
            }
            _ => {
                self.bubble_text = None;
                self.bubble.hide();
            }
        }
    }

    fn enter_state(&mut self) {
        if let Some(shot) = STATES[self.state].2 {
            self.request(shot);
        }
        // the demo shows the bubbles too
        let text = match STATES[self.state].0 {
            "waiting" => Some(self.waiting_text(1)),
            "permission" => Some(self.i18n.t("bubble.attention")),
            "error" => Some(self.i18n.t("bubble.error")),
            _ => None,
        };
        if let Some(text) = text {
            self.say(text);
        }
        self.state_since = self.now();
    }

    /// What runs whether the pet is seen or not (a full-screen app may cover it for hours): the
    /// settings read every 5 s and the update check every 24 h. (The hooks, every 10 min, are
    /// looked after in `drain`: also while the screen is locked.)
    fn upkeep(&mut self, mtm: MainThreadMarker, now: u64) {
        // updates: right after the start, then every 24 h (installed copies only, PROTOCOL §7)
        let unix = unix_ms();
        if unix >= self.update.next_check {
            self.update.next_check = unix + UPDATE_EVERY_MS;
            if hooks::installed_copy() && !self.demo() {
                self.check_updates(false);
            }
        }
        if now - self.settings_read < SETTINGS_MS {
            return;
        }
        self.settings_read = now;
        self.watch_desktop(); // Accessibility may have been granted since
        let trusted = ax::trusted();
        if trusted != self.trusted {
            self.trusted = trusted;
            // the menu bar place starts reading by itself; the Dock place, and any place that
            // loses the permission, starts again
            if !trusted || matches!(self.host, Host::Dock(_)) {
                self.restart.set(true);
            }
        }
        let c = effective(settings::load(), &self.over);
        if (c.place, c.dock_side) != (self.choice.place, self.choice.dock_side) {
            self.choice = c;
            self.dirty.set(true);
        }
        // a new wallpaper may turn the bar light or dark (read on a desktop only: the pet's
        // place is not started again over a full-screen app for what that Space may say)
        if self.cover == Cover::Shown && !self.item_full {
            let w = wallpaper(mtm);
            if w != self.wallpaper {
                self.wallpaper = w;
                // the Dock's look follows the system theme, not the wallpaper
                if matches!(self.host, Host::TopBar(_)) {
                    self.restart.set(true);
                }
            }
        }
        // the theme setting or the date (15 December, 16 January) changed the look
        let new_year = self.over.new_year || settings::new_year_now();
        if new_year != self.new_year {
            self.new_year = new_year;
            // in place, as on Windows: the pet goes on with what it was doing
            match &mut self.host {
                Host::TopBar(t) => t.set_theme(new_year, now),
                Host::Dock(d) => d.set_theme(new_year, now),
            }
        }
    }

    /// When the next look at a full-screen app's menu bar or its Space is due (`follow_bar`).
    fn bar_due(&self) -> u64 {
        if self.watch_bar {
            self.bar_at.min(self.space_at)
        } else {
            u64::MAX
        }
    }

    /// The pet is not seen now (PROTOCOL §5.3 "not seen"): a full-screen app is over its bar
    /// (and its bar is not slid down over that app), or its Dock hides itself and is hidden.
    /// A reminder that is due waits for it to be seen.
    fn unseen(&self) -> bool {
        ((self.cover != Cover::Shown || self.item_full) && !self.bar_shown)
            || matches!(&self.host, Host::Dock(d) if !d.visible())
    }

    /// Decides the place again; moves the pet when it changed (or must restart).
    fn check(&mut self, mtm: MainThreadMarker, restart: bool) {
        let w = want(mtm, self.choice, (!restart).then_some(&self.host));
        if w == self.host.want() && !restart {
            return;
        }
        log(&format!(
            "move {:?} → {w:?} (restart {restart})",
            self.host.want()
        ));
        // the same pet moves: it goes on with what it was doing (no new wake-up)
        let player = match &mut self.host {
            Host::TopBar(t) => {
                t.stop();
                t.take_player()
            }
            Host::Dock(d) => {
                d.stop();
                d.take_player()
            }
        };
        self.trusted = ax::trusted();
        self.host = start_host(mtm, w, self.new_year);
        // the new place's windows start shown: look at a full-screen app again (what was
        // known of the menu bar over one went with the old place and its copy)
        self.cover = Cover::Shown;
        screens::apply_cover(&self.hit, Cover::Shown, false);
        self.covered_at = 0;
        self.item_full = false;
        self.watch_bar = false;
        self.watch_mouse(false);
        self.bar_shown = false;
        self.bar_at = u64::MAX;
        self.top_since = None;
        self.left_since = None;
        self.hit_in_full = false;
        // the new place's windows start on this Space: decide again at the next look
        self.every = false;
        screens::set_spaces(&self.hit, false);
        let now = self.now();
        match &mut self.host {
            Host::TopBar(t) => t.adopt(player, now),
            Host::Dock(d) => d.adopt(player, now),
        }
    }
}

/// Ticks, then schedules the next tick. A wake-up from an event starts a new timer chain and
/// the older timer does nothing when it fires.
/// `timer`: the tick was due (else something happened: an event, a notice, a click).
fn wake(app: Rc<RefCell<App>>, mtm: MainThreadMarker, timer: bool) {
    // a nested run loop (a system call inside a tick) may run a queued wake-up while the app is
    // borrowed: then just try again in a moment instead of panicking
    let delay_ms = match app.try_borrow_mut() {
        Ok(mut a) => tick(&mut a, mtm, timer),
        Err(_) => 10,
    };
    let generation = GEN.with(|g| {
        g.set(g.get() + 1);
        g.get()
    });
    let block = RcBlock::new(move |_t: NonNull<NSTimer>| {
        if GEN.with(Cell::get) == generation {
            wake(app.clone(), mtm, true);
        }
    });
    let timer = unsafe {
        NSTimer::timerWithTimeInterval_repeats_block(delay_ms as f64 / 1000.0, false, &block)
    };
    timer.setTolerance(0.002);
    unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
}

fn tick(a: &mut App, mtm: MainThreadMarker, timer: bool) -> u64 {
    // a locked screen pauses everything (animation, reminders, bubbles); the unlock wakes it.
    // The sessions are still followed, as on Windows: an event wakes this tick, and left in the
    // queue they would pile up (a process list every 3 s) and all count as of the unlock. The
    // hooks are looked after there too (`drain`): they are what keeps the sessions followed.
    if a.locked.get() {
        a.was_locked = true;
        // a lock is an absence (PROTOCOL §5.3): the unlock is greeted as a return
        a.brain.locked();
        a.drain();
        a.bubble.hide();
        a.list.close();
        a.menu.close();
        return 60_000;
    }
    if std::mem::take(&mut a.was_locked) {
        // unlocked: the bar is read again now (its reader waits while the screen is locked)
        match &a.host {
            Host::TopBar(t) => t.read_bar(),
            Host::Dock(d) => d.read_bar(),
        }
    }
    let now = a.now();
    // a full-screen app hides the Dock and the menu bar: the pet does not show over it
    // (`screens::Cover`), but the sessions are still followed. In the top bar place the pet
    // shows in that app's menu bar while it is slid down (`follow_bar`, below). Space switches
    // are handled when they happen (the `switched` block in `observe`, `App::look`); here a
    // window as big as the display on the pet's desktop (an app going full screen), looked for
    // often for a moment after an app switch or a click, else every 2 s.
    if a.space.replace(false) {
        a.covered_at = now;
        a.cover_fast_until = now + COVER_FAST_FOR_MS;
    }
    // over an app's full-screen Space: the mouse and the menu bar (`follow_bar`), and whether
    // that Space is still shown (leaving full screen by the keyboard brings no Space notice:
    // the next slow look came up to 2 s late, measured)
    let bar_was = a.bar_shown;
    if a.watch_bar {
        if now >= a.space_at {
            a.space_at = now
                + if user_idle_ms() < SPACE_INPUT_MS {
                    SPACE_MS
                } else {
                    SPACE_IDLE_MS
                };
            if !screens::spaces().is_some_and(|s| s.current_full) {
                a.covered_at = now;
            }
        }
        a.follow_bar(mtm, now);
    }
    // a tick that was due only for a full-screen app's bar or Space, and found nothing new: the
    // rest (the pet's frame, the settings, the bubble) is not due yet, and there are several
    // such ticks a second for as long as a film runs
    if timer && a.watch_bar && a.bar_shown == bar_was && now < a.covered_at && now < a.rest_at {
        return a
            .rest_at
            .min(a.covered_at)
            .min(a.bar_due())
            .saturating_sub(now)
            .max(1);
    }
    a.rest_at = 0;
    if now >= a.covered_at {
        // every frame for the first moment (an app's own full-screen window shows a frame or
        // two after the click), then every 100 ms, then the slow look
        a.covered_at = now
            + if now + COVER_FAST_FOR_MS < a.cover_fast_until + COVER_FRAME_FOR_MS {
                COVER_FRAME_MS
            } else if now < a.cover_fast_until {
                COVER_FAST_MS
            } else {
                COVER_MS
            };
        a.look(mtm, now, false);
    }
    if (a.cover != Cover::Shown || a.item_full) && !a.bar_shown {
        // no bubble over a full-screen app, unless the menu bar is slid down with the pet's copy
        // in it (the list and the menu close when the app goes full screen: `look`)
        a.bubble.hide();
    }
    a.drain();
    a.upkeep(mtm, now);
    // A full-screen window on the pet's desktop, or a status item over an app's full-screen
    // Space with its menu bar slid away: unseen, so the pet waits and comes back in the pose it
    // left in. The brain goes on (PROTOCOL §5.3 "not seen"; Windows does the same): the base
    // state follows the sessions, an interrupted turn is noticed, and an absence that begins
    // and ends here is greeted as a return when the pet is seen again. No reminder plays
    // meanwhile (`World::unseen`).
    let covered = matches!(a.cover, Cover::Pinned | Cover::Hidden);
    if covered || a.item_full && !a.bar_shown {
        if !a.demo() {
            a.decide();
        }
        let next = if covered {
            a.covered_at
        } else {
            a.covered_at.min(a.bar_due())
        };
        return next.saturating_sub(now).max(1);
    }
    if a.demo() && now - a.state_since >= STATE_MS {
        if a.over.state.is_none() {
            a.state = (a.state + 1) % STATES.len();
        }
        a.enter_state();
    }
    let restart = a.restart.replace(false);
    if restart || a.dirty.replace(false) || now - a.checked >= CHECK_MS {
        a.checked = now;
        a.check(mtm, restart);
    }
    let base = if a.demo() {
        STATES[a.state].1
    } else {
        a.decide()
    };
    let host_ms = match &mut a.host {
        Host::TopBar(t) => {
            let ms = t.tick(mtm, now, base);
            if t.take_host_changed() {
                // a panel is covered by a full-screen app, a status item is not: decided
                // again now, not at the next slow look
                a.covered_at = now;
            }
            ms
        }
        Host::Dock(d) => d.tick(mtm, now, base),
    };
    a.show_bubble(mtm);
    a.place_hit();
    if a.list.is_open() {
        let rows = a.rows();
        a.list.refresh(mtm, rows, &a.i18n);
    }
    a.menu.refresh(mtm);
    let state_ms = if a.demo() {
        (a.state_since + STATE_MS).saturating_sub(now)
    } else {
        u64::MAX
    };
    let settings_ms = (a.settings_read + SETTINGS_MS).saturating_sub(now);
    // the open list follows the mouse (hover) and the minutes
    let list_ms = if a.list.is_open() || a.menu.is_open() {
        100
    } else {
        u64::MAX
    };
    // the bubble goes away on time (ticks may be a second apart)
    let bubble_ms = a
        .bubble_text
        .as_ref()
        .map_or(u64::MAX, |(_, until)| until.saturating_sub(unix_ms()) + 1);
    // the next look for a full-screen app (often right after a Space or app switch)
    let cover_ms = a.covered_at.saturating_sub(now);
    let bar_ms = a.bar_due().saturating_sub(now);
    let rest_ms = host_ms
        .min(state_ms)
        .min(settings_ms)
        .min(list_ms)
        .min(bubble_ms);
    a.rest_at = now.saturating_add(rest_ms);
    rest_ms.min(cover_ms).min(bar_ms).max(1)
}
