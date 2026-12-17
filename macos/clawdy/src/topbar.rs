//! The top bar place (docs/macos.md §2), built on our own `NSStatusItem`:
//! the pet lives inside the item's button, so macOS keeps its room next to the status icons,
//! app menus and new icons never cover it, and it hides with the menu bar (auto-hide,
//! fullscreen, §1.1) by itself. While walking, the item widens to the left into the free space
//! (about three pet lengths, never past the screen centre without the app menus' edge) and
//! narrows again once the pet is home.
//!
//! Why not a panel over the free space: on macOS 27 other apps' status items are not in the
//! window list (step 0b rule 6), so their edge is unknown; our own item's window is the one
//! reliable reading of it.

use std::cell::RefCell;
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::Instant;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSAppearanceCustomization, NSStatusBar, NSStatusItem};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSRunLoop, NSRunLoopCommonModes, NSTimer};
use objc2_quartz_core::CALayer;

use clawdy_core::anim::{Atlas, Bounds, Player};
use clawdy_core::behavior::{Base, Phase};

use crate::demo::{STATE_MS, STATES};
use crate::pet::PetLayer;
use crate::placement::{GAP, Pet};
use crate::screens;

/// Walking widens the item to about this many pet lengths (as the notch ear, §3).
const WALK_PETS: f64 = 3.0;

struct TopBar {
    item: Retained<NSStatusItem>,
    /// Our layer inside the button: the button's own layer may be flipped.
    root: Retained<CALayer>,
    pet: PetLayer,
    atlas: Atlas,
    player: Player,
    size: Pet,
    /// Points per art cell.
    cell: f64,
    /// The item's length at home and now, in points.
    home_len: f64,
    len: f64,
    start: Instant,
    pinned: Option<usize>,
    state: usize,
    state_since: u64,
}

pub fn run(mtm: MainThreadMarker, args: &[String]) {
    let value = |f: &str| {
        args.iter()
            .position(|a| a == f)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let pinned = value("--state").and_then(|s| STATES.iter().position(|(n, ..)| *n == s));
    let new_year = args.iter().any(|a| a == "--new-year");

    let main = screens::screens(mtm).into_iter().find(|s| s.main);
    let (scale, menu_h) = main
        .as_ref()
        .map_or((2.0, 24.0), |s| (s.scale, s.menu_bar_h.max(22.0)));
    let size = Pet::fit(menu_h, scale, true, 1.0);
    let cell = size.px as f64 / scale;
    let home_len = (size.w + GAP).ceil();
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(home_len);
    let Some(button) = item.button(mtm) else {
        return;
    };
    // Light-bar colours (PROTOCOL §5.5) when the menu bar is light. On macOS 26+ the bar is
    // see-through and its look follows the wallpaper, not the system theme: ask the button,
    // which takes the bar's own appearance.
    let dark = button
        .effectiveAppearance()
        .name()
        .to_string()
        .contains("Dark");
    let atlas = Atlas::load_for(new_year, size.compact, !dark);
    button.setWantsLayer(true);
    let Some(button_layer) = button.layer() else {
        return;
    };
    let root = CALayer::new();
    // undo the button's flip, so frames count from the bottom left as everywhere else
    root.setGeometryFlipped(button_layer.contentsAreFlipped());
    root.setFrame(button_layer.bounds());
    button_layer.addSublayer(&root);
    let bar_h = button_layer.bounds().size.height;
    let pet = PetLayer::new(
        cell,
        CGPoint::new(GAP / 2.0, ((bar_h - size.h) / 2.0).max(0.0).floor()),
    );
    root.addSublayer(&pet.layer);

    let top = Rc::new(RefCell::new(TopBar {
        item,
        root,
        pet,
        atlas,
        player: Player::new(false),
        size,
        cell,
        home_len,
        len: home_len,
        start: Instant::now(),
        pinned,
        state: pinned.unwrap_or(0),
        state_since: 0,
    }));
    {
        let mut t = top.borrow_mut();
        let home = t.bounds().home;
        t.player.x = home;
        enter(&mut t, 0);
    }
    wake(top, mtm);
}

impl TopBar {
    /// The walk zone in art cells: the whole item, home at its right end (next to the icons).
    fn bounds(&self) -> Bounds {
        let cells = ((self.len - GAP) / self.cell).floor() as i32;
        let max_x = (cells - self.atlas.fw).max(0);
        Bounds {
            min_x: 0,
            max_x,
            home: max_x,
            scale: 1,
            ..Bounds::default()
        }
    }

    /// Room to the left of the item: up to the screen centre (no app menus' edge without
    /// Accessibility, §2), at most `WALK_PETS` pet lengths.
    fn walk_len(&self, mtm: MainThreadMarker) -> f64 {
        let Some(window) = self.item.button(mtm).and_then(|b| b.window()) else {
            return self.home_len;
        };
        let f = window.frame();
        let centre = window.screen().map_or(f.origin.x, |s| {
            s.frame().origin.x + s.frame().size.width / 2.0
        });
        let room = f.origin.x + f.size.width - centre;
        (self.size.w * WALK_PETS + GAP)
            .min(room)
            .max(self.home_len)
            .floor()
    }

    /// Changes the item's length. The item grows to the left, so the pet keeps its place on
    /// screen by moving right inside it.
    fn set_len(&mut self, len: f64) {
        if (len - self.len).abs() < 0.5 {
            return;
        }
        let shift = ((len - self.len) / self.cell).round() as i32;
        self.len = len;
        self.item.setLength(len);
        self.player.x += shift;
        let h = self.root.frame().size.height;
        self.root
            .setFrame(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(len, h)));
    }
}

fn enter(t: &mut TopBar, now: u64) {
    if let Some(shot) = STATES[t.state].2 {
        t.player.request(shot);
    }
    t.state_since = now;
}

/// Ticks, then sleeps until the frame changes on its own or the next state is due.
fn wake(top: Rc<RefCell<TopBar>>, mtm: MainThreadMarker) {
    let delay_ms = tick(&mut top.borrow_mut(), mtm);
    let block = RcBlock::new(move |_t: NonNull<NSTimer>| wake(top.clone(), mtm));
    let timer = unsafe {
        NSTimer::timerWithTimeInterval_repeats_block(delay_ms as f64 / 1000.0, false, &block)
    };
    timer.setTolerance(0.002);
    unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
}

fn tick(t: &mut TopBar, mtm: MainThreadMarker) -> u64 {
    let now = t.start.elapsed().as_millis() as u64;
    if now - t.state_since >= STATE_MS {
        if t.pinned.is_none() {
            t.state = (t.state + 1) % STATES.len();
        }
        enter(t, now);
    }
    let base = STATES[t.state].1;
    // walking (after the first reminder) widens the item; back home, it narrows again
    let walking = base == Base::Waiting(Phase::Walk);
    if walking && t.len <= t.home_len {
        let len = t.walk_len(mtm);
        t.set_len(len);
    }
    let b = t.bounds();
    if !walking && t.len > t.home_len && t.player.x == b.home && t.player.clip != "walk" {
        let home_len = t.home_len;
        t.set_len(home_len);
    }
    let b = t.bounds();
    t.player.x = t.player.x.clamp(b.min_x, b.max_x);
    t.player.tick(now, base, &t.atlas, &b);
    t.pet.render(&t.atlas, &t.player);
    let due = t.player.next_due(&t.atlas).min(t.state_since + STATE_MS);
    due.saturating_sub(now).clamp(1, 1_000)
}
