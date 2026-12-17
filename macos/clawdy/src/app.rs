//! The controller (docs/macos.md §1, step 6): which place the pet lives in now, and the one
//! timer that drives it.
//!
//! - The user's place and sides come from `settings` (the first run saves the default for this
//!   Mac). `--place` / `--side` on the command line override them for testing, unsaved.
//! - The place used is the chosen one when it is available now; else the fallback
//!   (`placement::layout`: a Dock side without room for every animation, no notch, lid closed →
//!   the top bar). It goes back by itself when the chosen place returns.
//! - Checked again when the settings change (read every 5 s: a few keys), when displays or
//!   their scaling change (`NSApplicationDidChangeScreenParametersNotification`, which also
//!   restarts the place for the new geometry), when an app launches or quits (the Dock's room),
//!   and every 30 s.
//! - The notch place comes with step 7 (on the M4); until then a chosen notch uses the top bar.
//! - States (step 8): hook events from the socket (`hooks.rs`) and the process watcher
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
    NSApplicationDidChangeScreenParametersNotification, NSWorkspace,
    NSWorkspaceDidLaunchApplicationNotification, NSWorkspaceDidTerminateApplicationNotification,
};
use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSObjectProtocol, NSRunLoop, NSRunLoopCommonModes,
    NSTimer,
};

use clawdy_core::anim::Shot;
use clawdy_core::behavior::{Base, Brain, Reminder, World};
use clawdy_core::sessions::{Event, OneShot, Store};
use dispatch2::DispatchQueue;
use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGEventType};

use clawdy_core::behavior::{BUBBLE_MS, SNOOZE_MS};
use clawdy_core::i18n::I18n;
use clawdy_core::sessions::SessionState;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSEvent, NSEventMask, NSEventType, NSPanel,
    NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use crate::bubble::Bubble;
use crate::demo::{STATE_MS, STATES};
use crate::dock::{self, DockPet};
use crate::focus::{self, Target};
use crate::hooks;
use crate::l10n;
use crate::list::{List, Row};
use crate::placement::{self, Choice, PlaceKind, Placed, Side};
use crate::procs::{self, Snapshot};
use crate::screens;
use crate::settings;
use crate::topbar::{self, TopBar};

/// Check the place again at least this often (ms).
const CHECK_MS: u64 = 30_000;
/// Read the settings this often (ms): for `defaults write` from a terminal; the app's own menu
/// (step 11) will apply its changes at once.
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
    Event(Event),
    Procs(Snapshot),
}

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
    panel.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    panel
}

/// Mouse clicks: in our own windows (the pet, the list) and anywhere else (closes the list).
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
    out
}

/// A click: on the pet toggles the list; on a row brings that session forward; elsewhere closes
/// the list. Right click: the menu comes with step 11.
fn on_click(e: &NSEvent, ours: bool) {
    let (Some(mtm), Some(app)) = (MainThreadMarker::new(), APP.with(|a| a.borrow().clone())) else {
        return;
    };
    let Ok(mut a) = app.try_borrow_mut() else {
        return;
    };
    let window = if ours { e.window(mtm) } else { None };
    let p = NSEvent::mouseLocation();
    if let Some(w) = window.as_deref() {
        if a.list.owns(w) {
            if let Some(t) = a.list.clicked(p) {
                focus::focus(t);
            }
            a.list.close();
            return;
        }
        let on_pet = std::ptr::eq(w, &**a.hit as &objc2_app_kit::NSWindow)
            || match &a.host {
                Host::TopBar(t) => t.owns(mtm, w),
                Host::Dock(_) => false,
            };
        if on_pet && e.r#type() == NSEventType::LeftMouseDown {
            if a.list.is_open() {
                a.list.close();
            } else {
                a.open_list(mtm);
            }
            return;
        }
    }
    a.list.close();
}

/// Wakes the main thread now (from any thread).
fn poke() {
    DispatchQueue::main().exec_async(|| {
        if let (Some(mtm), Some(app)) = (MainThreadMarker::new(), APP.with(|a| a.borrow().clone()))
        {
            wake(app, mtm);
        }
    });
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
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
    _observers: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
    checked: u64,
    settings_read: u64,
    start: Instant,
    state: usize,
    state_since: u64,
    rx: Receiver<Msg>,
    store: Store,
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
    /// A transparent panel over the pet that takes its clicks (the pet's own panel lets clicks
    /// through to the menus or apps under it).
    hit: Retained<NSPanel>,
    /// Reminders wait until then (the list was opened, PROTOCOL §5.3).
    snooze_until: u64,
    _monitors: Vec<Retained<AnyObject>>,
}

/// Starts the app; false when another Clawdy already runs (the caller quits).
pub fn run(mtm: MainThreadMarker, over: Overrides) -> bool {
    let (tx, rx) = mpsc::channel();
    let events = tx.clone();
    match hooks::serve(move |e| {
        let _ = events.send(Msg::Event(e));
        poke();
    }) {
        Ok(()) => {}
        Err(hooks::ServeError::AlreadyRunning) => {
            log("another Clawdy is running");
            return false;
        }
        Err(e) => log(&format!("no hook socket: {e:?}")), // the pet still runs, without states
    }
    procs::watch(move |snap| {
        let _ = tx.send(Msg::Procs(snap));
        poke();
    });
    let choice = effective(settings::load(|| screens::screens(mtm)), &over);
    let host = start_host(mtm, want(mtm, choice), over.new_year);
    let dirty = Rc::new(Cell::new(false));
    let restart = Rc::new(Cell::new(false));
    let observers = observe(dirty.clone(), restart.clone());
    let state = over.state.unwrap_or(0);
    let mut app = App {
        rx,
        store: Store::default(),
        brain: Brain::default(),
        claude_running: false,
        last_activity: unix_ms(),
        last_base: None,
        i18n: l10n::load(),
        bubble: Bubble::new(mtm),
        bubble_text: None,
        list: List::new(mtm),
        hit: hit_panel(mtm),
        snooze_until: 0,
        _monitors: monitors(),
        host,
        choice,
        over,
        dirty,
        restart,
        _observers: observers,
        checked: 0,
        settings_read: 0,
        start: Instant::now(),
        state,
        state_since: 0,
    };
    if app.demo() {
        app.enter_state();
    }
    let app = Rc::new(RefCell::new(app));
    APP.with(|a| *a.borrow_mut() = Some(app.clone()));
    wake(app, mtm);
    true
}

/// Diagnostics to stderr when `CLAWDY_LOG` is set.
fn log(msg: &str) {
    if std::env::var_os("CLAWDY_LOG").is_some() {
        eprintln!("clawdy app: {msg}");
    }
}

fn effective(mut c: Choice, over: &Overrides) -> Choice {
    if let Some(p) = over.place {
        c.place = p;
    }
    if let Some(s) = over.side {
        c.notch_side = s;
        c.dock_side = s;
    }
    c
}

/// The place to use now for the user's choice (`placement::layout` decides the fallbacks).
fn want(mtm: MainThreadMarker, choice: Choice) -> Want {
    let r = screens::dock_readings(mtm);
    let l = placement::layout(&r, choice);
    let w = match l.place {
        Placed::Dock { side, .. } => Want::Dock(side),
        // the notch ear comes with step 7; the status item and the panel are both the top bar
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

fn observe(
    dirty: Rc<Cell<bool>>,
    restart: Rc<Cell<bool>>,
) -> Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>> {
    let mut out = Vec::new();
    let screen_block = RcBlock::new(move |_n: NonNull<NSNotification>| restart.set(true));
    out.push(unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(NSApplicationDidChangeScreenParametersNotification),
            None,
            None,
            &screen_block,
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
        let block = RcBlock::new(move |_n: NonNull<NSNotification>| dirty.set(true));
        out.push(unsafe {
            ws.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
        });
    }
    out
}

impl App {
    fn now(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    fn demo(&self) -> bool {
        self.over.demo || self.over.state.is_some()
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
                            let text = self.i18n.t("bubble.error");
                            self.say(text);
                        }
                        None => {}
                    }
                }
                Msg::Procs(snap) => {
                    if snap.claude_running && !self.claude_running {
                        self.last_activity = unix_ms(); // Claude was just started: wake up
                        std::thread::spawn(hooks::ensure); // file work: never on the main thread
                    }
                    self.claude_running = snap.claude_running;
                    self.store
                        .retain_alive(|pid| snap.pids.contains(&pid), snap.taken);
                }
            }
        }
    }

    /// The base state from the sessions (PROTOCOL §5.1) and the reminder to play (§5.3).
    fn decide(&mut self) -> Base {
        let now = unix_ms();
        let world = World {
            now,
            claude_running: self.claude_running,
            working: self.store.working_count(now),
            compacting: self.store.all_compacting(now),
            wait: self.store.wait(),
            last_activity: self.last_activity.max(self.store.last_event),
            user_idle_ms: user_idle_ms(),
            snooze_until: self.snooze_until,
        };
        let (base, remind) = self.brain.decide(&world);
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
                    let waited = self.i18n.duration(now.saturating_sub(oldest));
                    self.i18n.f(
                        "bubble.return",
                        &[("duration", waited), ("count", count.to_string())],
                    )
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
        self.bubble_text = None;
        self.bubble.hide();
        self.snooze_until = unix_ms() + SNOOZE_MS;
        let rows = self.rows();
        self.list.open(mtm, rows, (x, y, toward), &self.i18n);
    }

    /// Keeps the click target over the pet.
    fn place_hit(&mut self) {
        let rect = match &self.host {
            Host::TopBar(t) => t.pet_rect(),
            Host::Dock(d) => Some(d.pet_rect()),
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

    /// Shows a bubble for 8 s (PROTOCOL §5.3). Focus / Do Not Disturb has no public API on
    /// macOS (docs/macos.md §1): away and snooze are the brain's.
    fn say(&mut self, text: String) {
        self.bubble_text = Some((text, unix_ms() + BUBBLE_MS));
    }

    /// The bubble follows the pet while it shows.
    fn show_bubble(&mut self, mtm: MainThreadMarker) {
        match &self.bubble_text {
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

    /// Decides the place again; moves the pet when it changed (or must restart).
    fn check(&mut self, mtm: MainThreadMarker, restart: bool) {
        let w = want(mtm, self.choice);
        if w == self.host.want() && !restart {
            return;
        }
        log(&format!(
            "move {:?} → {w:?} (restart {restart})",
            self.host.want()
        ));
        match &mut self.host {
            Host::TopBar(t) => t.stop(),
            Host::Dock(d) => d.stop(),
        }
        self.host = start_host(mtm, w, self.over.new_year);
    }
}

/// Ticks, then schedules the next tick. A wake-up from an event starts a new timer chain and
/// the older timer does nothing when it fires.
fn wake(app: Rc<RefCell<App>>, mtm: MainThreadMarker) {
    let delay_ms = tick(&mut app.borrow_mut(), mtm);
    let generation = GEN.with(|g| {
        g.set(g.get() + 1);
        g.get()
    });
    let block = RcBlock::new(move |_t: NonNull<NSTimer>| {
        if GEN.with(Cell::get) == generation {
            wake(app.clone(), mtm);
        }
    });
    let timer = unsafe {
        NSTimer::timerWithTimeInterval_repeats_block(delay_ms as f64 / 1000.0, false, &block)
    };
    timer.setTolerance(0.002);
    unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
}

fn tick(a: &mut App, mtm: MainThreadMarker) -> u64 {
    let now = a.now();
    a.drain();
    if a.demo() && now - a.state_since >= STATE_MS {
        if a.over.state.is_none() {
            a.state = (a.state + 1) % STATES.len();
        }
        a.enter_state();
    }
    if now - a.settings_read >= SETTINGS_MS {
        a.settings_read = now;
        let c = effective(settings::load(|| screens::screens(mtm)), &a.over);
        if (c.place, c.notch_side, c.dock_side)
            != (a.choice.place, a.choice.notch_side, a.choice.dock_side)
        {
            a.choice = c;
            a.dirty.set(true);
        }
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
        Host::TopBar(t) => t.tick(mtm, now, base),
        Host::Dock(d) => d.tick(mtm, now, base),
    };
    a.show_bubble(mtm);
    a.place_hit();
    if a.list.is_open() {
        let rows = a.rows();
        a.list.refresh(mtm, rows, &a.i18n);
    }
    let state_ms = if a.demo() {
        (a.state_since + STATE_MS).saturating_sub(now)
    } else {
        u64::MAX
    };
    let settings_ms = (a.settings_read + SETTINGS_MS).saturating_sub(now);
    // the open list follows the mouse (hover) and the minutes
    let list_ms = if a.list.is_open() { 100 } else { u64::MAX };
    host_ms.min(state_ms).min(settings_ms).min(list_ms).max(1)
}
