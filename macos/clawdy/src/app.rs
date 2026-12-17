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
//! - States: every state in turn (or `--state`) until the hooks (step 8).

use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::rc::Rc;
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

use crate::demo::{STATE_MS, STATES};
use crate::dock::{self, DockPet};
use crate::placement::{self, Choice, PlaceKind, Placed, Side};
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
}

pub fn run(mtm: MainThreadMarker, over: Overrides) {
    let choice = effective(settings::load(|| screens::screens(mtm)), &over);
    let host = start_host(mtm, want(mtm, choice), over.new_year);
    let dirty = Rc::new(Cell::new(false));
    let restart = Rc::new(Cell::new(false));
    let observers = observe(dirty.clone(), restart.clone());
    let state = over.state.unwrap_or(0);
    let mut app = App {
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
    app.enter_state();
    wake(Rc::new(RefCell::new(app)), mtm);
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

    fn enter_state(&mut self) {
        if let Some(shot) = STATES[self.state].2 {
            match &mut self.host {
                Host::TopBar(t) => t.request(shot),
                Host::Dock(d) => d.request(shot),
            }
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

fn wake(app: Rc<RefCell<App>>, mtm: MainThreadMarker) {
    let delay_ms = tick(&mut app.borrow_mut(), mtm);
    let block = RcBlock::new(move |_t: NonNull<NSTimer>| wake(app.clone(), mtm));
    let timer = unsafe {
        NSTimer::timerWithTimeInterval_repeats_block(delay_ms as f64 / 1000.0, false, &block)
    };
    timer.setTolerance(0.002);
    unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
}

fn tick(a: &mut App, mtm: MainThreadMarker) -> u64 {
    let now = a.now();
    if now - a.state_since >= STATE_MS {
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
    let base = STATES[a.state].1;
    let host_ms = match &mut a.host {
        Host::TopBar(t) => t.tick(mtm, now, base),
        Host::Dock(d) => d.tick(mtm, now, base),
    };
    let state_ms = (a.state_since + STATE_MS).saturating_sub(now);
    let settings_ms = (a.settings_read + SETTINGS_MS).saturating_sub(now);
    host_ms.min(state_ms).min(settings_ms).max(1)
}
