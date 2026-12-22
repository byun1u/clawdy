//! The Dock place (docs/macos.md §4): a click-through panel in the Dock's strip beside its icons,
//! left or right of them (above or below them on a side Dock). On a bottom Dock the pet is
//! sized from the icons' line (`placement::dock_ground`) and stands where the Dock's glass ends
//! (`placement::DOCK_FLOOR`); on a side Dock it is sized from the strip and centred across it.
//! It walks the zone on a bottom Dock and hops on a side one, as on the Windows horizontal and
//! vertical taskbars.
//!
//! - **Icons at rest**: `placement::dock_length` centred on the display, from the tile and
//!   separator counts (AX counts them in the Dock's `AXList`; without AX the Dock preferences,
//!   running apps that are not kept and recent apps do). Read again when an app launches or quits
//!   (every 0.5 s for 6 s), every 30 s, and when the Dock's size changes (the visible frame,
//!   checked every second): the pet is then sized again from the Dock at rest.
//! - **Magnification** (with AX): when the mouse is over the Dock (a listen-only event tap),
//!   a background thread reads the list's frame every 40 ms; magnified icons that reach the pet
//!   knock it away like a new icon. The pet's size never follows the magnified Dock.
//! - A changed zone that hits the pet knocks it (`core::fit::knock_dir`).

use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSColor, NSPanel, NSScreen, NSWindowStyleMask, NSWorkspace,
    NSWorkspaceDidLaunchApplicationNotification, NSWorkspaceDidTerminateApplicationNotification,
};
use objc2_core_foundation::{CFMachPort, CFRunLoop, CGPoint, kCFRunLoopCommonModes};
use objc2_core_graphics::{
    CGEvent, CGEventMask, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement,
    CGEventTapProxy, CGEventType,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use clawdy_core::anim::{Atlas, Bounds, Player, Shot};
use clawdy_core::behavior::Base;
use clawdy_core::fit::{Span, knock_dir};

use crate::ax;
use crate::bubble::Toward;
use crate::menubar::{self, Bar, Observers, Reads};
use crate::pet::{GuestLayer, PetLayer, StepSnow};
use crate::placement::{self, Choice, DockEdge, Layout, PlaceKind, Placed, Readings, Rect, Side};
use crate::screens::{self, Cover};

/// Just above the Dock's own window level (20), below the menu bar.
const LEVEL: isize = 21;
/// Read the layout again at least this often (ms).
const RELAYOUT_MS: u64 = 30_000;
/// After an app launched or quit, read every 0.5 s for this long (ms).
const BUSY_MS: u64 = 6_000;
/// An auto-hidden Dock slides in and out in about this long: the pet fades with it (s).
const DOCK_FADE_S: f64 = 0.2;
/// While the mouse magnifies the Dock: read its frame this often.
const HOVER_EVERY: Duration = Duration::from_millis(40);

/// The Dock at rest from AX: its list frame and one tile's width and height.
type DockRest = ((f64, f64, f64, f64), (f64, f64));

/// The magnified Dock, read off the main thread while the mouse is over the Dock.
#[derive(Clone, Default)]
struct Hover {
    on: Arc<AtomicBool>,
    /// The icons' extent along the Dock in AppKit points, while magnified.
    extent: Arc<Mutex<Option<(f64, f64)>>>,
    /// Where the mouse counts as over the Dock: (edge, depth from the display's edge, display
    /// frame).
    area: Arc<Mutex<Option<(DockEdge, f64, Rect)>>>,
    /// The Dock at rest (AX list frame and one tile's width), read on request when the mouse is
    /// not over it: frames are exact at rest, unlike the tile-size setting (macOS shrinks a Dock
    /// that would not fit).
    rest: Arc<Mutex<Option<DockRest>>>,
    want_rest: Arc<AtomicBool>,
    thread: Arc<Mutex<Option<thread::Thread>>>,
    /// The main display's height (bits of an f64): CoreGraphics counts y down from its top.
    /// Set by every Dock place that starts (the display may have changed since the last one).
    primary_h: Arc<AtomicU64>,
    /// The Dock hides automatically: read whether it is on screen until it has hidden again.
    autohide: Arc<AtomicBool>,
    /// The Dock is on screen (an auto-hidden one slid in): its list frame is inside the display.
    shown: Arc<AtomicBool>,
}

impl Hover {
    /// The reader thread: parks until the mouse is over the Dock, then reads every 40 ms.
    /// The process's one reader and mouse tap (they outlive a Dock place that is switched off).
    fn shared(primary_h: f64) -> Hover {
        static SHARED: OnceLock<Hover> = OnceLock::new();
        let h = SHARED
            .get_or_init(|| {
                let h = Hover::default();
                h.start();
                h.watch_mouse();
                h
            })
            .clone();
        h.primary_h.store(primary_h.to_bits(), Ordering::Relaxed);
        set_tap(true);
        h
    }

    fn primary_h(&self) -> f64 {
        f64::from_bits(self.primary_h.load(Ordering::Relaxed))
    }

    fn start(&self) {
        let me = self.clone();
        let handle = thread::Builder::new()
            .name("clawdy-dock-hover".into())
            .spawn(move || {
                loop {
                    // an auto-hidden Dock that slid in: read until it has slid out again
                    let sliding =
                        me.autohide.load(Ordering::Relaxed) && me.shown.load(Ordering::Relaxed);
                    if !me.on.load(Ordering::Relaxed) && !sliding {
                        if let Ok(mut e) = me.extent.lock() {
                            *e = None;
                        }
                        if me.want_rest.swap(false, Ordering::Relaxed) {
                            let rest = menubar::dock_pid().and_then(ax::dock_rest);
                            if let (Some(r), Ok(mut g)) = (rest, me.rest.lock()) {
                                *g = Some(r);
                            }
                        }
                        thread::park();
                        continue;
                    }
                    let area = me.area.lock().ok().and_then(|a| *a);
                    let vertical = area.is_some_and(|a| a.0 != DockEdge::Bottom);
                    let primary_h = me.primary_h();
                    let frame = menubar::dock_pid().and_then(ax::dock_frame);
                    if let (Some(f), Some((edge, _, d))) = (frame, area) {
                        let shown = on_screen(f, edge, d, primary_h);
                        if me.shown.swap(shown, Ordering::Relaxed) != shown {
                            // the pet fades with the Dock's slide: its next tick may be far
                            crate::app::poke();
                        }
                    }
                    let ext =
                        frame
                            .filter(|_| me.on.load(Ordering::Relaxed))
                            .map(|(x, y, w, h)| {
                                if vertical {
                                    (primary_h - y - h, primary_h - y)
                                } else {
                                    (x, x + w)
                                }
                            });
                    if let Ok(mut e) = me.extent.lock() {
                        *e = ext;
                    }
                    thread::sleep(HOVER_EVERY);
                }
            });
        if let (Ok(h), Ok(mut t)) = (handle, self.thread.lock()) {
            *t = Some(h.thread().clone());
        }
    }

    /// Mouse moved (the event tap's thread, `on_mouse`): over the Dock's strip or not.
    fn mouse(&self, p: NSPoint) {
        let Some((edge, t, f)) = self.area.lock().ok().and_then(|a| *a) else {
            return;
        };
        let over = match edge {
            DockEdge::Bottom => p.y <= f.y + t,
            DockEdge::Left => p.x <= f.x + t,
            DockEdge::Right => p.x >= f.max_x() - t,
        };
        if over == self.on.swap(over, Ordering::Relaxed) {
            return;
        }
        // the pet's ticks follow the mouse over the Dock: the next one may be far
        crate::app::poke();
        if over && let Some(t) = self.thread.lock().ok().and_then(|t| t.clone()) {
            t.unpark();
        }
    }

    /// Watches mouse moves with a listen-only event tap on its own thread. An AppKit global
    /// monitor does not see moves over the Dock (the Dock takes them); the tap sees every move.
    fn watch_mouse(&self) {
        let ctx = Box::new(self.clone());
        let ctx = Box::into_raw(ctx) as usize; // lives as long as the app
        let _ = thread::Builder::new()
            .name("clawdy-dock-mouse".into())
            .spawn(move || {
                let mask: CGEventMask = (1 << 5) | (1 << 6) | (1 << 7); // moved, left/right dragged
                let tap = unsafe {
                    CGEvent::tap_create(
                        CGEventTapLocation::SessionEventTap,
                        CGEventTapPlacement::TailAppendEventTap,
                        CGEventTapOptions::ListenOnly,
                        mask,
                        Some(on_mouse),
                        ctx as *mut c_void,
                    )
                };
                let Some(tap) = tap else {
                    return;
                };
                TAP.store(&*tap as *const CFMachPort as usize, Ordering::Relaxed);
                let Some(source) = CFMachPort::new_run_loop_source(None, Some(&tap), 0) else {
                    return;
                };
                if let Some(rl) = CFRunLoop::current() {
                    rl.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
                    CGEvent::tap_enable(&tap, TAP_WANTED.load(Ordering::Relaxed));
                    CFRunLoop::run();
                }
            });
    }

    /// Read the Dock at rest again (in the background, unless the mouse is over it).
    fn request_rest(&self) {
        self.want_rest.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.lock().ok().and_then(|t| t.clone()) {
            t.unpark();
        }
    }

    fn extent(&self) -> Option<(f64, f64)> {
        if !self.on.load(Ordering::Relaxed) {
            return None;
        }
        self.extent.lock().ok().and_then(|e| *e)
    }
}

/// Whether the Dock's list frame (AX: x, y from the main display's top, w, h) is at least half
/// on the display: an auto-hidden Dock slides it just past the display's edge (M1, macOS 27.3:
/// y 900 hidden, 836 shown on a 900 pt display). Half way, so the pet fades in and out with the
/// Dock's slide, not after it.
fn on_screen(f: (f64, f64, f64, f64), edge: DockEdge, d: Rect, primary_h: f64) -> bool {
    let (x, y, w, h) = f;
    match edge {
        DockEdge::Bottom => y + h / 2.0 < primary_h - d.y,
        DockEdge::Left => x + w / 2.0 > d.x,
        DockEdge::Right => x + w / 2.0 < d.max_x(),
    }
}

/// The event tap, to switch it back on when the system turned it off (a slow callback).
static TAP: AtomicUsize = AtomicUsize::new(0);
/// The tap runs only while a Dock place is on (it wakes its thread on every mouse move).
static TAP_WANTED: AtomicBool = AtomicBool::new(false);

/// Turns the mouse tap on (a Dock place started) or off (it stopped).
fn set_tap(on: bool) {
    TAP_WANTED.store(on, Ordering::Relaxed);
    let tap = TAP.load(Ordering::Relaxed) as *const CFMachPort;
    if let Some(tap) = unsafe { tap.as_ref() } {
        CGEvent::tap_enable(tap, on);
    }
}

/// Event tap callback: the mouse moved; passes the event on untouched.
unsafe extern "C-unwind" fn on_mouse(
    _proxy: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    ctx: *mut c_void,
) -> *mut CGEvent {
    if kind == CGEventType::TapDisabledByTimeout || kind == CGEventType::TapDisabledByUserInput {
        if TAP_WANTED.load(Ordering::Relaxed) {
            set_tap(true);
        }
    } else if let Some(hover) = unsafe { (ctx as *const Hover).as_ref() } {
        // CoreGraphics counts y down from the top of the main display
        let p = CGEvent::location(Some(unsafe { event.as_ref() }));
        hover.mouse(NSPoint::new(p.x, hover.primary_h() - p.y));
    }
    event.as_ptr()
}

pub struct DockPet {
    /// Not over a full-screen app (the second pet's panel is ordered in only then: ordering in
    /// brings a window to the Space shown).
    shown: bool,
    /// The pet is shown with an auto-hidden Dock as last applied (None: apply again).
    with_dock: Option<bool>,
    panel: Retained<NSPanel>,
    pet: PetLayer,
    guest: Option<Guests>,
    atlas: Atlas,
    new_year: bool,
    dark: bool,
    /// New Year snow over the zone, stepped by the app (pet.rs).
    snow: Option<StepSnow>,
    player: Player,
    layout: Layout,
    /// The last full readings (the magnified Dock only replaces the icons' extent in them).
    readings: Readings,
    choice: Choice,
    scale: f64,
    cell: f64,
    bar: Option<Bar>,
    hover: Hover,
    /// The Dock's strip thickness at the last layout (the visible frame), to notice resizes.
    strip: f64,
    _watch: Observers,
    _observers: Observers,
    /// An app launched or quit: read the layout again.
    dirty: Rc<Cell<bool>>,
    laid_out: u64,
    busy_until: u64,
    /// The last tick saw the magnified Dock.
    magnified: bool,
}

/// Starts the pet beside the Dock; None when the Dock place has no room now (the controller
/// then uses the top bar, docs/macos.md §1).
pub fn start(mtm: MainThreadMarker, new_year: bool, side: Side) -> Option<DockPet> {
    let choice = Choice {
        place: PlaceKind::Dock,
        dock_side: side,
    };
    let bar = ax::trusted().then(|| Bar::start(Reads::Dock));
    let primary_h = screens::screens(mtm).first().map_or(0.0, |s| s.frame.h);
    // magnification needs AX: without it the magnified Dock cannot be read
    let hover = if bar.is_some() {
        let h = Hover::shared(primary_h);
        if let Ok(mut g) = h.rest.lock() {
            // once, on the main thread (under 1 ms): the first layout needs it
            *g = menubar::dock_pid().and_then(ax::dock_rest);
        }
        // an auto-hidden Dock: on screen now? (the reader follows it from here)
        if let (Some((_, y, _, lh)), Some(s)) = (
            menubar::dock_pid().and_then(ax::dock_frame),
            screens::screens(mtm).first(),
        ) {
            h.shown
                .store(y + lh / 2.0 < primary_h - s.frame.y, Ordering::Relaxed);
        }
        h
    } else {
        Hover::default()
    };
    let r = readings(mtm, bar.as_ref(), &hover);
    let layout = placement::layout(&r, choice);
    if !matches!(layout.place, Placed::Dock { .. }) {
        log(&format!("no Dock place: {:?}", layout.fallback));
        set_tap(false);
        return None;
    }
    log(&format!("{layout:?}"));
    let scale = r.screens.get(layout.screen).map_or(2.0, |s| s.scale);
    let strip = strip_now(mtm);
    let dark = NSApplication::sharedApplication(mtm)
        .effectiveAppearance()
        .name()
        .to_string()
        .contains("Dark");
    let atlas = Atlas::load_for(new_year, layout.pet.compact, !dark);
    let cell = layout.pet.px as f64 / scale;
    let panel = make_panel(mtm, layout.zone);
    let pet = new_pet(&panel, &layout, cell);
    let snow = new_snow(&panel, &layout, cell, scale, new_year, !dark);
    let screen_frame = r
        .screens
        .get(layout.screen)
        .map(|s| s.frame)
        .unwrap_or_default();
    let guest = guest_for(mtm, &layout, cell, screen_frame);

    let dirty = Rc::new(Cell::new(false));
    let observers = watch_apps(dirty.clone());
    let watch = bar.as_ref().map(Bar::watch).unwrap_or_default();
    let mut d = DockPet {
        panel,
        pet,
        guest,
        atlas,
        new_year,
        dark,
        snow,
        player: Player::new(mirrored(&layout)),
        layout,
        readings: r,
        choice,
        scale,
        cell,
        bar,
        hover,
        strip,
        _watch: watch,
        _observers: observers,
        dirty,
        laid_out: 0,
        busy_until: 0,
        magnified: false,
        shown: true,
        with_dock: None,
    };
    d.set_hover_area();
    d.player.x = d.bounds().home;
    Some(d)
}

/// Diagnostics to stderr when `CLAWDY_LOG` is set.
fn log(msg: &str) {
    if std::env::var_os("CLAWDY_LOG").is_some() {
        eprintln!("clawdy dock: {msg}");
    }
}

/// Mirrored as on Windows (PROTOCOL §5): left of a bottom Dock's icons (the Windows left zone),
/// and on a left Dock (facing the desktop, as on a vertical Windows taskbar). The home is at the
/// zone's far end, so the wide clips (the needs-permission scene reaches 60 cells to one side)
/// open towards the icons, inside the zone, as on Windows.
fn mirrored(l: &Layout) -> bool {
    matches!(
        l.place,
        Placed::Dock {
            edge: DockEdge::Left,
            ..
        } | Placed::Dock {
            side: Side::Left,
            edge: DockEdge::Bottom,
        }
    )
}

/// A side Dock: a panel over the Dock's whole column for the second pet of the scenes, which
/// comes out of the icons.
fn guest_for(mtm: MainThreadMarker, l: &Layout, cell: f64, screen: Rect) -> Option<Guests> {
    if !l.vertical {
        return None;
    }
    let column = Rect {
        x: l.zone.x,
        y: screen.y,
        w: l.zone.w,
        h: screen.h,
    };
    let panel = make_panel(mtm, column);
    let layer = GuestLayer::new(cell, l.home.0 - l.zone.x, l.zone.max_y() - screen.y);
    if let Some(root) = panel.contentView().and_then(|v| v.layer()) {
        root.addSublayer(&layer.layer);
    }
    panel.orderOut(None);
    Some(Guests { panel, layer })
}

/// The second pet's panel and layer.
pub struct Guests {
    panel: Retained<NSPanel>,
    layer: GuestLayer,
}

/// The readings: with AX the Dock at rest as read (extent and real icon size), else its tile
/// counts (AX) or preferences, through `placement::dock_length`.
fn readings(mtm: MainThreadMarker, bar: Option<&Bar>, hover: &Hover) -> Readings {
    let mut r = screens::dock_readings(mtm);
    if let Some((tiles, separators)) = bar.and_then(|b| b.get().dock) {
        r.dock_tiles = tiles;
        r.dock_separators = separators;
    }
    if bar.is_some()
        && let Some(rest) = hover.rest.lock().ok().and_then(|g| *g)
    {
        set_rest(&mut r, rest);
    }
    r
}

/// The readings for the controller while the pet is not beside the Dock: what `start` would
/// decide by, so that the two agree whether there is room (minimized windows are in the Dock but
/// not in its preferences). None: the Dock did not answer (it is busy when an app starts), so
/// nothing new is known.
pub fn readings_now(mtm: MainThreadMarker) -> Option<Readings> {
    let mut r = screens::dock_readings(mtm);
    if ax::trusted() {
        if menubar::dock_pid().is_none() {
            menubar::refresh_apps();
        }
        set_rest(&mut r, menubar::dock_pid().and_then(ax::dock_rest)?);
    }
    Some(r)
}

/// The Dock at rest as read with AX (`ax::dock_rest`).
#[allow(clippy::type_complexity)]
fn set_rest(r: &mut Readings, ((x, y, w, h), tile): ((f64, f64, f64, f64), (f64, f64))) {
    let primary_h = r.screens.first().map_or(0.0, |s| s.frame.h);
    let vertical = r.dock.orientation == "left" || r.dock.orientation == "right";
    let tile_w = if vertical { tile.1 } else { tile.0 };
    r.dock_icons = Some(if vertical {
        (primary_h - y - h, primary_h - y)
    } else {
        (x, x + w)
    });
    // a tile is icon + 2 pt along the Dock: its width on a bottom Dock, height on a side one
    r.dock_icon = Some(tile_w - 2.0);
}

/// The Dock's strip on the main display now (the visible frame's inset on the Dock's edge).
fn strip_now(mtm: MainThreadMarker) -> f64 {
    let Some(s) = NSScreen::mainScreen(mtm) else {
        return 0.0;
    };
    let (f, v) = (s.frame(), s.visibleFrame());
    let bottom = v.origin.y - f.origin.y;
    let left = v.origin.x - f.origin.x;
    let right = (f.origin.x + f.size.width) - (v.origin.x + v.size.width);
    bottom.max(left).max(right)
}

fn watch_apps(dirty: Rc<Cell<bool>>) -> Observers {
    let names = unsafe {
        [
            NSWorkspaceDidLaunchApplicationNotification,
            NSWorkspaceDidTerminateApplicationNotification,
        ]
    };
    Observers::new(
        NSWorkspace::sharedWorkspace().notificationCenter(),
        &names,
        move || dirty.set(true),
    )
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
    // clicks reach what is under it (the pet's own clicks: the hit panel, app.rs)
    panel.setIgnoresMouseEvents(true);
    panel.setLevel(LEVEL);
    // on one Space, brought along to each desktop (`screens::FOLLOW`; `set_spaces` changes it),
    // never into an app's full-screen Space (§1.1: the Dock hides there too)
    panel.setCollectionBehavior(screens::FOLLOW);
    if let Some(view) = panel.contentView() {
        view.setWantsLayer(true);
    }
    panel.orderFrontRegardless();
    panel
}

fn ns_rect(r: Rect) -> NSRect {
    NSRect::new(NSPoint::new(r.x, r.y), NSSize::new(r.w, r.h))
}

/// A pet layer in the panel: on a bottom Dock its zone starts at the ground; across a side Dock
/// at the pet's left edge, positions running down from the zone's top.
fn new_pet(panel: &NSPanel, l: &Layout, cell: f64) -> PetLayer {
    let origin = if l.vertical {
        CGPoint::new(l.home.0 - l.zone.x, 0.0)
    } else {
        CGPoint::new(0.0, l.home.1 - l.zone.y)
    };
    let mut pet = PetLayer::new(cell, origin);
    if l.vertical {
        pet.set_vertical(Some(l.zone.h));
    }
    if let Some(root) = panel.contentView().and_then(|v| v.layer()) {
        root.addSublayer(&pet.layer);
    }
    pet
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
            icons: self.icon_centres(),
            glyph: l
                .icons
                .map_or(0, |i| (i.2 / 2.0 / self.cell).round() as i32),
        }
    }

    fn set_hover_area(&self) {
        let l = &self.layout;
        let area = match l.place {
            Placed::Dock { edge, .. } => self.readings.screens.get(l.screen).map(|s| {
                // an auto-hidden Dock has no strip in the visible frame: its thickness
                let thick = if l.vertical { l.zone.w } else { l.zone.h };
                (
                    edge,
                    self.readings.dock.hover_depth(self.strip.max(thick)),
                    s.frame,
                )
            }),
            _ => None,
        };
        if let Ok(mut a) = self.hover.area.lock() {
            *a = area;
        }
        self.hover
            .autohide
            .store(self.readings.dock.autohide, Ordering::Relaxed);
    }

    /// The zone along the Dock in pixels, increasing away from the start: x, or y downwards.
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

    /// Lays out again. `fresh`: read everything; else only the magnified icons changed.
    fn relayout(&mut self, mtm: MainThreadMarker, now: u64, fresh: bool) {
        if fresh {
            self.readings = readings(mtm, self.bar.as_ref(), &self.hover);
            self.strip = strip_now(mtm);
            self.set_hover_area(); // the magnified size may have changed
            if !self.hover.on.load(Ordering::Relaxed) {
                self.hover.request_rest(); // used by the next layout (0.5 s while busy)
            }
        }
        let mut r = self.readings.clone();
        // the magnified Dock replaces the icons at rest only while it is magnified
        if let Some(e) = self.hover.extent() {
            r.dock_icons = Some(e);
        }
        let l = placement::layout(&r, self.choice);
        if !matches!(l.place, Placed::Dock { .. }) {
            return; // the controller (app.rs) moves the pet elsewhere; here it stays
        }
        let old = self.layout;
        if l.pet != old.pet || l.vertical != old.vertical || l.place != old.place {
            self.rebuild(mtm, l, now);
            return;
        }
        let moved = (l.zone.x - old.zone.x).abs() >= 1.0
            || (l.zone.max_x() - old.zone.max_x()).abs() >= 1.0
            || (l.zone.y - old.zone.y).abs() >= 1.0
            || (l.zone.max_y() - old.zone.max_y()).abs() >= 1.0;
        if !moved {
            return;
        }
        let pos = self.player.draw_pos(&self.atlas);
        let len = if l.vertical { l.pet.h } else { l.pet.w };
        let start = if l.vertical {
            -(old.zone.max_y() - pos as f64 * self.cell)
        } else {
            old.zone.x + pos as f64 * self.cell
        };
        let px = |v: f64| (v * self.scale).round() as i32;
        let dir = knock_dir(self.span(&old), self.span(&l), px(start), px(len));
        // keep the pet where it is on screen; the knock then throws it
        let shift = if l.vertical {
            ((l.zone.max_y() - old.zone.max_y()) / self.cell).round() as i32
        } else {
            -((l.zone.x - old.zone.x) / self.cell).round() as i32
        };
        self.player.x += shift;
        self.layout = l;
        self.panel.setFrame_display(ns_rect(l.zone), false);
        // the second pet follows the zone (its panel spans the screen's height)
        if let Some(g) = &mut self.guest {
            let screen_y = g.panel.frame().origin.y;
            g.layer.set_zone_top(l.zone.max_y() - screen_y);
        }
        // the flakes stay where they are on screen
        if let Some(snow) = &mut self.snow {
            snow.moved(
                old.zone.x - l.zone.x,
                l.zone.max_y() - old.zone.max_y(),
                l.zone.w,
                l.zone.h,
            );
        }
        if l.vertical {
            self.pet.set_vertical(Some(l.zone.h));
        }
        if dir != 0 {
            self.player.knock(dir, now);
        }
        log(&format!(
            "zone {} -> {}, knock {dir}, icons {:?} icon {:?} hover {}",
            old.zone,
            l.zone,
            r.dock_icons,
            r.dock_icon,
            self.hover.on.load(Ordering::Relaxed)
        ));
    }

    /// The Dock was resized or moved: a new pet size or orientation, the pet back home.
    fn rebuild(&mut self, mtm: MainThreadMarker, l: Layout, now: u64) {
        log(&format!("rebuild: {:?} -> {:?}", self.layout.pet, l.pet));
        self.pet.layer.removeFromSuperlayer();
        let scale = self
            .readings
            .screens
            .get(l.screen)
            .map_or(self.scale, |s| s.scale);
        self.scale = scale;
        self.cell = l.pet.px as f64 / scale;
        if l.pet.compact != self.layout.pet.compact {
            self.atlas = Atlas::load_for(self.new_year, l.pet.compact, !self.dark);
        }
        self.panel.setFrame_display(ns_rect(l.zone), false);
        self.snow = None;
        self.snow = new_snow(
            &self.panel,
            &l,
            self.cell,
            self.scale,
            self.new_year,
            !self.dark,
        );
        self.pet = new_pet(&self.panel, &l, self.cell);
        if let Some(g) = self.guest.take() {
            g.panel.orderOut(None);
        }
        let screen = self
            .readings
            .screens
            .get(l.screen)
            .map(|s| s.frame)
            .unwrap_or_default();
        self.guest = guest_for(mtm, &l, self.cell, screen);
        // the same pet goes on with what it was doing (no new wake-up)
        self.player.moved(mirrored(&l), now);
        self.player.atlas_changed(&self.atlas, now);
        self.layout = l;
        self.set_hover_area();
        self.player.x = self.bounds().home;
    }
}

impl DockPet {
    /// One step: follows launches, a resized Dock and the magnified Dock, advances the animation
    /// in `base` (the controller's state). Returns how long to sleep.
    pub fn tick(&mut self, mtm: MainThreadMarker, now: u64, base: Base) -> u64 {
        tick(self, mtm, now, base)
    }

    /// A one-shot clip (done, error, wave, …).
    pub fn request(&mut self, shot: Shot) {
        self.player.request(shot);
    }

    /// Where a bubble's tail points (screen points) and which way the bubble lies: above a
    /// bottom Dock, beside a side one.
    pub fn anchor(&self) -> (f64, f64, Toward) {
        let l = &self.layout;
        let pos = self.player.draw_pos(&self.atlas) as f64 * self.cell;
        match l.place {
            Placed::Dock {
                edge: DockEdge::Left,
                ..
            } => (
                l.zone.max_x(),
                l.zone.max_y() - pos - l.pet.h * 2.0 / 3.0,
                Toward::Right,
            ),
            Placed::Dock {
                edge: DockEdge::Right,
                ..
            } => (
                l.zone.x,
                l.zone.max_y() - pos - l.pet.h * 2.0 / 3.0,
                Toward::Left,
            ),
            _ => (
                l.zone.x + pos + l.pet.w / 2.0,
                l.zone.max_y(), // the bubble keeps its 2-pixel gap itself
                Toward::Up,
            ),
        }
    }

    /// The icons' centres along a side Dock, in cells down from the zone's top (the scenes hop
    /// over the nearest ones). Evenly spaced tiles from the AX or estimated extent.
    fn icon_centres(&self) -> std::rc::Rc<[i32]> {
        let l = &self.layout;
        let Some((lo, hi, tile)) = l.icons.filter(|_| l.vertical) else {
            return std::rc::Rc::from([]);
        };
        let pitch = tile + placement::DOCK_TILE_GAP;
        let n = ((hi - lo - placement::DOCK_ENDS) / pitch).floor().max(0.0) as usize;
        (0..n)
            .map(|i| {
                let c = hi - placement::DOCK_ENDS / 2.0 - (i as f64 + 0.5) * pitch;
                ((l.zone.max_y() - c) / self.cell).round() as i32
            })
            .collect()
    }

    /// The pet is on screen (not hidden with an auto-hidden Dock): clicks reach it.
    pub fn visible(&self) -> bool {
        self.with_dock != Some(false)
    }

    /// The pet on screen for clicks: its own frame.
    pub fn pet_rect(&self) -> NSRect {
        let l = &self.layout;
        let pos = self.player.draw_pos(&self.atlas) as f64 * self.cell;
        if l.vertical {
            ns_rect(Rect {
                x: l.home.0,
                y: l.zone.max_y() - pos - l.pet.h,
                w: l.pet.w,
                h: l.pet.h,
            })
        } else {
            ns_rect(Rect {
                x: l.zone.x + pos,
                y: l.zone.y,
                w: l.pet.w,
                h: l.zone.h,
            })
        }
    }

    /// A drawn pixel of the pet at screen point `p` (clicks).
    pub fn drawn_at(&self, p: NSPoint) -> bool {
        let o = self.panel.frame().origin;
        self.pet.drawn_at(&self.atlas, p.x - o.x, p.y - o.y)
    }

    /// What this place itself goes by, for the controller (see `readings_now`).
    pub fn readings(&self, mtm: MainThreadMarker) -> Readings {
        readings(mtm, self.bar.as_ref(), &self.hover)
    }

    /// The side of the icons the pet is on now.
    pub fn side(&self) -> Side {
        match self.layout.place {
            Placed::Dock { side, .. } => side,
            _ => self.choice.dock_side,
        }
    }

    /// The pet's theme changed (the setting, or the date under Automatic): the other atlas and
    /// the snow, where the pet is, as on Windows. The place is not started again: a pet that
    /// walks goes on walking.
    pub fn set_theme(&mut self, new_year: bool, now: u64) {
        if new_year == self.new_year {
            return;
        }
        self.new_year = new_year;
        self.atlas = Atlas::load_for(new_year, self.layout.pet.compact, !self.dark);
        self.player.atlas_changed(&self.atlas, now);
        self.pet.invalidate();
        // the second pet is drawn again in the new theme when it next shows
        if let Some(g) = self.guest.take() {
            g.panel.orderOut(None);
        }
        self.snow = None;
        self.snow = new_snow(
            &self.panel,
            &self.layout,
            self.cell,
            self.scale,
            new_year,
            !self.dark,
        );
    }

    /// Reads the Dock again now (the screen was unlocked).
    pub fn read_bar(&self) {
        if let Some(bar) = &self.bar {
            bar.poke();
        }
    }

    /// The controller moves the pet to another place: this one's player goes along.
    pub fn take_player(&mut self) -> Player {
        std::mem::replace(&mut self.player, Player::new(false))
    }

    /// The pet from the previous place, here now: home, facing this place.
    pub fn adopt(&mut self, mut p: Player, now: u64) {
        p.moved(mirrored(&self.layout), now);
        p.atlas_changed(&self.atlas, now);
        self.player = p;
        self.player.x = self.bounds().home;
    }

    /// The pet's window is on the Space shown now.
    pub fn on_active_space(&self) -> bool {
        self.panel.isOnActiveSpace()
    }

    /// A full-screen app (`screens::Cover`); the second pet comes back with its next frame.
    pub fn set_cover(&mut self, cover: Cover) {
        self.shown = cover == Cover::Shown;
        self.with_dock = None; // shown with the Dock or not: again at the next frame
        screens::apply_cover(&self.panel, cover, true);
        if let Some(g) = &self.guest {
            screens::apply_cover(&g.panel, cover, false);
        }
    }

    /// The pet's windows on every Space or on one (`screens::EVERY` / `FOLLOW`).
    pub fn set_spaces(&self, every: bool) {
        screens::set_spaces(&self.panel, every);
        if let Some(g) = &self.guest {
            screens::set_spaces(&g.panel, every);
        }
    }

    /// A desktop came to the front: the pet's windows go there.
    pub fn follow_space(&self) {
        screens::follow(&self.panel);
        if let Some(g) = &self.guest {
            screens::follow(&g.panel);
        }
    }

    pub fn stop(&mut self) {
        self.panel.orderOut(None);
        if let Some(g) = &self.guest {
            g.panel.orderOut(None);
        }
        if let Ok(mut a) = self.hover.area.lock() {
            *a = None;
        }
        self.hover.on.store(false, Ordering::Relaxed);
        set_tap(false); // no mouse tap while the pet lives elsewhere
    }
}

/// New Year snow over the zone (behind the pet).
fn new_snow(
    panel: &NSPanel,
    l: &Layout,
    cell: f64,
    scale: f64,
    new_year: bool,
    light: bool,
) -> Option<StepSnow> {
    if !new_year {
        return None;
    }
    let root = panel.contentView().and_then(|v| v.layer())?;
    Some(StepSnow::new(&root, l.zone.w, l.zone.h, cell, scale, light))
}

fn tick(d: &mut DockPet, mtm: MainThreadMarker, now: u64, base: Base) -> u64 {
    // a launch or quit changes the Dock within a few seconds: look every 0.5 s for 6 s; a
    // resized Dock shows in the visible frame at once
    if d.dirty.replace(false) || (strip_now(mtm) - d.strip).abs() >= 1.0 {
        d.busy_until = now + BUSY_MS;
        d.laid_out = 0;
    }
    let hovering = d.hover.on.load(Ordering::Relaxed);
    let every = if now < d.busy_until { 500 } else { RELAYOUT_MS };
    if d.laid_out == 0 || now - d.laid_out >= every {
        d.laid_out = now.max(1);
        d.relayout(mtm, now, true);
    } else if hovering || d.magnified {
        // the magnified Dock, and once more when it is back at rest
        d.magnified = hovering;
        d.relayout(mtm, now, false);
    }
    // an auto-hidden Dock (read with AX): the pet shows only while the Dock is on screen, and
    // fades with it (§1.1); without AX it stays
    let with_dock =
        d.bar.is_none() || !d.readings.dock.autohide || d.hover.shown.load(Ordering::Relaxed);
    if d.with_dock != Some(with_dock) {
        d.with_dock = Some(with_dock);
        screens::fade(&d.panel, if with_dock { 1.0 } else { 0.0 }, DOCK_FADE_S);
        if !with_dock && let Some(g) = &d.guest {
            g.panel.orderOut(None);
        }
    }
    let b = d.bounds();
    d.player.x = d.player.x.clamp(b.min_x, b.max_x);
    d.player.tick(now, base, &d.atlas, &b);
    d.pet.render(&d.atlas, &d.player);
    if let Some(g) = d.guest.as_mut() {
        // the guest is drawn unmirrored when the pet is mirrored (as on Windows)
        if g.layer
            .render(&d.atlas, d.player.guest, !d.player.mirror_all)
            && d.shown
            && with_dock
        {
            g.panel.orderFrontRegardless();
        } else {
            g.panel.orderOut(None);
        }
    }
    let snow_ms = d.snow.as_mut().map_or(u64::MAX, |s| s.step(now));
    let due = d.player.next_due(&d.atlas).min(now.saturating_add(snow_ms));
    let sliding = d.readings.dock.autohide && d.hover.shown.load(Ordering::Relaxed);
    let cap = if hovering || sliding {
        HOVER_EVERY.as_millis() as u64
    } else if now < d.busy_until {
        500
    } else {
        1_000
    };
    due.saturating_sub(now).clamp(1, cap)
}
