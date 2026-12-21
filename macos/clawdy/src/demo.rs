//! The test window (`--test-window`): the pet from `clawdy-core` playing every state in turn, at
//! the size the main display's menu bar allows (docs/macos.md §1 size rule), in a window of its
//! own. `STATES` and `STATE_MS` also drive `--demo` and `--state` in the app itself (`app.rs`).
//!
//! Flags: `--state <name>` keeps one state, `--new-year`, `--light` (light-bar colours),
//! `--compact`, `--zoom <n>` (bigger, to look at the pixels).

use std::cell::RefCell;
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::Instant;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSApplication, NSBackingStoreType, NSColor, NSWindow, NSWindowStyleMask};
use objc2_core_foundation::CGPoint;
use objc2_foundation::{
    NSPoint, NSRect, NSRunLoop, NSRunLoopCommonModes, NSSize, NSString, NSTimer,
};

use clawdy_core::anim::{Atlas, Bounds, Player, Shot};
use clawdy_core::behavior::{Base, Phase};

use crate::pet::PetLayer;
use crate::screens;

/// The next state after this long (when not pinned).
pub const STATE_MS: u64 = 8_000;

pub const STATES: [(&str, Base, Option<Shot>); 10] = [
    ("sleep", Base::Sleep, None),
    ("idle", Base::Idle, None),
    ("working", Base::Working { sessions: 1 }, None),
    ("working-3", Base::Working { sessions: 3 }, None),
    ("done", Base::Idle, Some(Shot::Done)),
    ("waiting", Base::Waiting(Phase::Stand), Some(Shot::Wave)),
    ("walking", Base::Waiting(Phase::Walk), None),
    (
        "permission",
        Base::Attention(Phase::Guard),
        Some(Shot::Scene),
    ),
    ("error", Base::Idle, Some(Shot::Error)),
    ("compacting", Base::Compacting, None),
];

struct Demo {
    window: Retained<NSWindow>,
    pet: PetLayer,
    atlas: Atlas,
    player: Player,
    bounds: Bounds,
    start: Instant,
    pinned: Option<usize>,
    state: usize,
    state_since: u64,
}

pub fn run(mtm: MainThreadMarker, args: &[String]) {
    let flag = |f: &str| args.iter().any(|a| a == f);
    let value = |f: &str| {
        args.iter()
            .position(|a| a == f)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let pinned = value("--state").and_then(|s| STATES.iter().position(|(n, ..)| *n == s));
    let zoom: f64 = value("--zoom").and_then(|z| z.parse().ok()).unwrap_or(1.0);
    let light = flag("--light");

    let main = screens::screens(mtm).into_iter().find(|s| s.main);
    let (scale, (compact_fit, px_per_cell)) = main.as_ref().map_or((2.0, (false, 1)), |s| {
        let p = s.top_bar_pet();
        (s.scale, (p.compact, p.px))
    });
    let compact = flag("--compact") || compact_fit;
    let atlas = Atlas::load_for(flag("--new-year"), compact, light);
    let cell = px_per_cell as f64 / scale * zoom; // points per art cell

    // A zone three pets long, as the widened status item (`topbar::WALK_PETS`).
    let zone_w = (atlas.fw * 3) as usize;
    let h = atlas.fh as usize;
    let margin = 12.0;
    let (w_pt, h_pt) = (
        zone_w as f64 * cell + 2.0 * margin,
        h as f64 * cell + 2.0 * margin,
    );
    let rect = NSRect::new(
        NSPoint::new(200.0, 200.0),
        NSSize::new(w_pt, h_pt.max(40.0)),
    );
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            mtm.alloc(),
            rect,
            NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };
    let bar = if light {
        NSColor::colorWithSRGBRed_green_blue_alpha(0.93, 0.93, 0.93, 1.0)
    } else {
        NSColor::colorWithSRGBRed_green_blue_alpha(0.12, 0.12, 0.12, 1.0)
    };
    window.setBackgroundColor(Some(&bar));
    let view = window.contentView().expect("content view");
    view.setWantsLayer(true);
    let pet = PetLayer::new(cell, CGPoint::new(margin, margin));
    view.layer().expect("layer").addSublayer(&pet.layer);
    window.center();
    window.makeKeyAndOrderFront(None);
    NSApplication::sharedApplication(mtm).activate();

    let max_x = zone_w as i32 - atlas.fw;
    let demo = Rc::new(RefCell::new(Demo {
        window,
        pet,
        atlas,
        player: Player::new(false),
        bounds: Bounds {
            min_x: 0,
            max_x,
            home: max_x,
            scale: 1,
            ..Bounds::default()
        },
        start: Instant::now(),
        pinned,
        state: pinned.unwrap_or(0),
        state_since: 0,
    }));
    demo.borrow_mut().player.x = max_x;
    enter(&mut demo.borrow_mut(), 0);
    wake(demo, mtm);
}

/// Ticks, then sleeps until the frame changes on its own or the next state is due: no fixed
/// timer, so the app sleeps through long frames (CPU ≈ 0 between frames).
fn wake(demo: Rc<RefCell<Demo>>, mtm: MainThreadMarker) {
    let Some(delay_ms) = tick(&mut demo.borrow_mut(), mtm) else {
        return;
    };
    let block = RcBlock::new(move |_t: NonNull<NSTimer>| wake(demo.clone(), mtm));
    let timer = unsafe {
        NSTimer::timerWithTimeInterval_repeats_block(delay_ms as f64 / 1000.0, false, &block)
    };
    timer.setTolerance(0.002);
    unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
}

fn enter(d: &mut Demo, now: u64) {
    let (name, _, shot) = STATES[d.state];
    if let Some(shot) = shot {
        d.player.request(shot);
    }
    d.state_since = now;
    let title = format!("Clawdy test: {name}  ({}x{} cells)", d.atlas.fw, d.atlas.fh);
    d.window.setTitle(&NSString::from_str(&title));
}

/// Returns how long to sleep, or None when the window was closed.
fn tick(d: &mut Demo, mtm: MainThreadMarker) -> Option<u64> {
    if !d.window.isVisible() {
        NSApplication::sharedApplication(mtm).terminate(None);
        return None;
    }
    let now = d.start.elapsed().as_millis() as u64;
    if now - d.state_since >= STATE_MS {
        match d.pinned {
            Some(_) => {
                // a pinned one-shot state plays again
                d.state_since = now;
                if let Some(shot) = STATES[d.state].2 {
                    d.player.request(shot);
                }
            }
            None => {
                d.state = (d.state + 1) % STATES.len();
                enter(d, now);
            }
        }
    }
    let base = STATES[d.state].1;
    d.player.tick(now, base, &d.atlas, &d.bounds);
    d.pet.render(&d.atlas, &d.player);
    let due = d.player.next_due(&d.atlas).min(d.state_since + STATE_MS);
    // at least 1 ms; a closed window is noticed within a second
    Some(due.saturating_sub(now).clamp(1, 1_000))
}
