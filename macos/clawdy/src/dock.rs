//! The Dock place (docs/macos.md §4): a click-through panel in the Dock's strip beside its icons,
//! left or right of them (above or below them on a side Dock). The pet stands on the icons'
//! line (`placement::dock_ground`), walks the zone on a bottom Dock and hops on a side one, as
//! on the Windows horizontal and vertical taskbars.
//!
//! The icons' extent is `placement::dock_length` centred on the display, from the tile and
//! separator counts: AX counts them (`menubar.rs`, the Dock's `AXList`; counts are not changed by
//! magnification or the grow animation), else the Dock preferences and running apps do. A new icon that widens the Dock into the pet's place knocks it
//! away (`core::fit::knock_dir`). The layout is read again when an app launches or quits
//! (workspace notifications) and every 30 s.

use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::Instant;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSColor, NSPanel, NSWindowCollectionBehavior,
    NSWindowStyleMask, NSWorkspace, NSWorkspaceDidLaunchApplicationNotification,
    NSWorkspaceDidTerminateApplicationNotification,
};
use objc2_core_foundation::CGPoint;
use objc2_foundation::{
    NSNotification, NSObjectProtocol, NSPoint, NSRect, NSRunLoop, NSRunLoopCommonModes, NSSize,
    NSTimer,
};

use clawdy_core::anim::{Atlas, Bounds, Player};
use clawdy_core::fit::{Span, knock_dir};

use crate::ax;
use crate::demo::{STATE_MS, STATES};
use crate::menubar::{Bar, Watch};
use crate::pet::PetLayer;
use crate::placement::{self, Choice, Layout, PlaceKind, Placed, Readings, Rect, Side};
use crate::screens;

/// Just above the Dock's own window level (20), below the menu bar.
const LEVEL: isize = 21;
/// Read the layout again at least this often (ms).
const RELAYOUT_MS: u64 = 30_000;
/// After an app launched or quit, read every 0.5 s for this long (ms).
const BUSY_MS: u64 = 6_000;

struct DockPet {
    panel: Retained<NSPanel>,
    pet: PetLayer,
    atlas: Atlas,
    player: Player,
    layout: Layout,
    choice: Choice,
    cell: f64,
    scale: f64,
    bar: Option<Bar>,
    _watch: Watch,
    _observers: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
    /// An app launched or quit: read the layout again.
    dirty: Rc<Cell<bool>>,
    laid_out: u64,
    busy_until: u64,
    start: Instant,
    pinned: Option<usize>,
    state: usize,
    state_since: u64,
}

/// Starts the pet beside the Dock; false when the Dock place is not available now (the caller
/// then uses the top bar, docs/macos.md §1).
pub fn run(mtm: MainThreadMarker, args: &[String]) -> bool {
    let value = |f: &str| {
        args.iter()
            .position(|a| a == f)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let pinned = value("--state").and_then(|s| STATES.iter().position(|(n, ..)| *n == s));
    let side = match value("--side").as_deref() {
        Some("left") => Side::Left,
        _ => Side::Right,
    };
    let choice = Choice {
        place: PlaceKind::Dock,
        notch_side: Side::Right,
        dock_side: side,
    };
    let bar = ax::trusted().then(Bar::start);
    let layout = placement::layout(&readings(mtm, bar.as_ref()), choice);
    if !matches!(layout.place, Placed::Dock { .. }) {
        log(&format!("no Dock place: {:?}", layout.fallback));
        return false;
    }
    log(&format!("{layout:?}"));

    let scale = screens::screens(mtm)
        .get(layout.screen)
        .map_or(2.0, |s| s.scale);
    let cell = layout.pet.px as f64 / scale;
    let dark = NSApplication::sharedApplication(mtm)
        .effectiveAppearance()
        .name()
        .to_string()
        .contains("Dark");
    let atlas = Atlas::load_for(
        args.iter().any(|a| a == "--new-year"),
        layout.pet.compact,
        !dark,
    );
    let panel = make_panel(mtm, layout.zone);
    let mut pet = PetLayer::new(cell, pet_origin(&layout));
    if layout.vertical {
        pet.set_vertical(Some(layout.zone.h));
    }
    if let Some(root) = panel.contentView().and_then(|v| v.layer()) {
        root.addSublayer(&pet.layer);
    }
    let dirty = Rc::new(Cell::new(false));
    let observers = watch_apps(dirty.clone());
    let watch = bar.as_ref().map(Bar::watch).unwrap_or_default();

    let me = Rc::new(RefCell::new(DockPet {
        panel,
        pet,
        atlas,
        player: Player::new(side == Side::Left && !layout.vertical),
        layout,
        choice,
        cell,
        scale,
        bar,
        _watch: watch,
        _observers: observers,
        dirty,
        laid_out: 0,
        busy_until: 0,
        start: Instant::now(),
        pinned,
        state: pinned.unwrap_or(0),
        state_since: 0,
    }));
    {
        let mut d = me.borrow_mut();
        d.player.x = d.bounds().home;
        if let Some(shot) = STATES[d.state].2 {
            d.player.request(shot);
        }
    }
    wake(me, mtm);
    true
}

/// Diagnostics to stderr when `CLAWDY_LOG` is set.
fn log(msg: &str) {
    if std::env::var_os("CLAWDY_LOG").is_some() {
        eprintln!("clawdy dock: {msg}");
    }
}

/// The readings, with the Dock's tile counts from AX when it is read (the length then comes from
/// `placement::dock_length`, centred, as without AX).
fn readings(mtm: MainThreadMarker, bar: Option<&Bar>) -> Readings {
    let mut r = screens::dock_readings(mtm);
    if let Some((tiles, separators)) = bar.and_then(|b| b.get().dock) {
        r.dock_tiles = tiles;
        r.dock_separators = separators;
    }
    r
}

fn watch_apps(dirty: Rc<Cell<bool>>) -> Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>> {
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    let names = unsafe {
        [
            NSWorkspaceDidLaunchApplicationNotification,
            NSWorkspaceDidTerminateApplicationNotification,
        ]
    };
    names
        .into_iter()
        .map(|name| {
            let dirty = dirty.clone();
            let block = RcBlock::new(move |_n: NonNull<NSNotification>| dirty.set(true));
            unsafe {
                center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
            }
        })
        .collect()
}

fn make_panel(mtm: MainThreadMarker, zone: Rect) -> Retained<NSPanel> {
    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
        mtm.alloc(),
        ns_rect(zone),
        NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
        NSBackingStoreType::Buffered,
        false,
    );
    unsafe { panel.setReleasedWhenClosed(false) };
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    panel.setHasShadow(false);
    // clicks reach what is under it (clicks on the pet come with the list, step 10)
    panel.setIgnoresMouseEvents(true);
    panel.setLevel(LEVEL);
    // all Spaces, not over fullscreen apps (§1.1: the Dock hides there too)
    panel.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    if let Some(view) = panel.contentView() {
        view.setWantsLayer(true);
    }
    panel.orderFrontRegardless();
    panel
}

fn ns_rect(r: Rect) -> NSRect {
    NSRect::new(NSPoint::new(r.x, r.y), NSSize::new(r.w, r.h))
}

/// Where the pet layer's zone starts inside the panel: the ground on a bottom Dock; the pet's
/// left edge across a side Dock.
fn pet_origin(l: &Layout) -> CGPoint {
    if l.vertical {
        CGPoint::new(l.home.0 - l.zone.x, 0.0)
    } else {
        CGPoint::new(0.0, l.home.1 - l.zone.y)
    }
}

impl DockPet {
    /// The zone in art cells. A bottom Dock: x from the zone's left; a side Dock: the frame's top
    /// counted down from the zone's top.
    fn bounds(&self) -> Bounds {
        let l = &self.layout;
        let (len, fl, home) = if l.vertical {
            let top = l.home.1 + l.pet.h;
            (l.zone.h, self.atlas.fh, l.zone.max_y() - top)
        } else {
            (l.zone.w, self.atlas.fw, l.home.0 - l.zone.x)
        };
        let max_x = ((len / self.cell).floor() as i32 - fl).max(0);
        Bounds {
            min_x: 0,
            max_x,
            home: ((home / self.cell).round() as i32).clamp(0, max_x),
            scale: 1,
            vertical: l.vertical,
            ..Bounds::default()
        }
    }

    /// The zone along the Dock, increasing away from the start: x, or y downwards.
    fn span(&self, l: &Layout) -> Span {
        let px = |v: f64| (v * self.scale).round() as i32;
        if l.vertical {
            Span {
                left: px(-l.zone.max_y()),
                right: px(-l.zone.y),
            }
        } else {
            Span {
                left: px(l.zone.x),
                right: px(l.zone.max_x()),
            }
        }
    }

    /// Reads the layout again; follows a changed zone, knocking the pet when it is hit.
    fn relayout(&mut self, mtm: MainThreadMarker, now: u64) {
        let l = placement::layout(&readings(mtm, self.bar.as_ref()), self.choice);
        if !matches!(l.place, Placed::Dock { .. }) || l.vertical != self.layout.vertical {
            return; // Settings (step 6) moves the pet; here it stays
        }
        let old = self.layout;
        let moved = (l.zone.x - old.zone.x).abs() >= 1.0
            || (l.zone.max_x() - old.zone.max_x()).abs() >= 1.0
            || (l.zone.y - old.zone.y).abs() >= 1.0
            || (l.zone.max_y() - old.zone.max_y()).abs() >= 1.0;
        if !moved {
            return;
        }
        log(&format!("zone {} -> {}", old.zone, l.zone));
        let pos = self.player.draw_pos(&self.atlas);
        let len = if l.vertical { l.pet.h } else { l.pet.w };
        let start = if l.vertical {
            -(old.zone.max_y() - pos as f64 * self.cell)
        } else {
            old.zone.x + pos as f64 * self.cell
        };
        let to_px = |v: f64| (v * self.scale).round() as i32;
        let dir = knock_dir(self.span(&old), self.span(&l), to_px(start), to_px(len));
        // keep the pet where it is on screen; the knock then throws it
        let shift = if l.vertical {
            ((l.zone.max_y() - old.zone.max_y()) / self.cell).round() as i32
        } else {
            -((l.zone.x - old.zone.x) / self.cell).round() as i32
        };
        self.player.x += shift;
        self.layout = l;
        self.panel.setFrame_display(ns_rect(l.zone), false);
        if l.vertical {
            self.pet.set_vertical(Some(l.zone.h));
        }
        if dir != 0 {
            self.player.knock(dir, now);
        }
        log(&format!(
            "knock {dir}, player x {} (shift {shift}), panel {:?}",
            self.player.x,
            self.panel.frame()
        ));
    }
}

/// Ticks, then sleeps until the frame changes on its own, the next state is due, or at most a
/// second (to notice launches).
fn wake(me: Rc<RefCell<DockPet>>, mtm: MainThreadMarker) {
    let delay_ms = tick(&mut me.borrow_mut(), mtm);
    let block = RcBlock::new(move |_t: NonNull<NSTimer>| wake(me.clone(), mtm));
    let timer = unsafe {
        NSTimer::timerWithTimeInterval_repeats_block(delay_ms as f64 / 1000.0, false, &block)
    };
    timer.setTolerance(0.002);
    unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
}

fn tick(d: &mut DockPet, mtm: MainThreadMarker) -> u64 {
    let now = d.start.elapsed().as_millis() as u64;
    if now - d.state_since >= STATE_MS {
        if d.pinned.is_none() {
            d.state = (d.state + 1) % STATES.len();
        }
        if let Some(shot) = STATES[d.state].2 {
            d.player.request(shot);
        }
        d.state_since = now;
    }
    // a launch or quit changes the Dock, which shows it within a few seconds: look every 0.5 s
    // for 6 s after it, else every 10 s
    if d.dirty.replace(false) {
        d.busy_until = now + BUSY_MS;
    }
    let every = if now < d.busy_until { 500 } else { RELAYOUT_MS };
    if now - d.laid_out >= every {
        d.laid_out = now;
        d.relayout(mtm, now);
    }
    let base = STATES[d.state].1;
    let b = d.bounds();
    d.player.x = d.player.x.clamp(b.min_x, b.max_x);
    d.player.tick(now, base, &d.atlas, &b);
    d.pet.render(&d.atlas, &d.player);
    let due = d.player.next_due(&d.atlas).min(d.state_since + STATE_MS);
    let cap = if now < d.busy_until { 500 } else { 1_000 };
    due.saturating_sub(now).clamp(1, cap)
}
