//! The top bar place (docs/macos.md §2). Two ways to live there:
//!
//! - **Panel** (with Accessibility, §1.2): a transparent click-through panel over the menu bar's
//!   whole free space, from the frontmost app's menus to the status items (both read with AX by
//!   `menubar.rs`). The pet walks the whole space; a new status icon knocks it away to the left,
//!   longer app menus knock it to the right (PROTOCOL §5.4 knock rule, `core::fit::knock_dir`).
//!   It sits above the menu bar, on desktops only (no `.fullScreenAuxiliary`). Over an app's
//!   full-screen Space a copy of it shows in that app's menu bar while the bar is slid down
//!   (`mirror`, called from app.rs `follow_bar`).
//! - **Status item** (no Accessibility yet, or no reading, or an auto-hiding menu bar): the pet
//!   inside our own `NSStatusItem` button. macOS keeps its room next to the status icons and
//!   shows and hides it with the bar, over a full-screen app too. Walking widens the item to
//!   the left (`WALK_PETS`); before it widens it is made again, so that it is the leftmost item
//!   and grows into the free space (`go_leftmost`). On macOS 27 other apps' status items are
//!   not in the window list (step 0b rule 6), so without AX this is the reliable way.
//!
//! It starts as a status item and moves to the panel once AX gives a free space at least a pet
//! long (`move_to_panel`; the status items' edge is needed, the app menus' edge is not). It
//! moves back when that space gets shorter than the pet (`move_to_item`). On a Mac with a notch
//! the pet never goes under or left of the camera (`placement::right_of_camera`).

use std::ptr::NonNull;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAppearanceCustomization, NSApplication,
    NSBackingStoreType, NSColor, NSPanel, NSStatusBar, NSStatusItem, NSWindow, NSWindowStyleMask,
    NSWorkspace,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{
    NSPoint, NSRect, NSRunLoop, NSRunLoopCommonModes, NSSize, NSString, NSTimer, NSURL,
    NSUserDefaults,
};
use objc2_quartz_core::CALayer;

use clawdy_core::anim::{Atlas, Bounds, Player, Shot};
use clawdy_core::behavior::{Base, Phase};
use clawdy_core::fit::{Span, knock_dir};

use crate::ax;
use crate::bubble::Toward;
use crate::l10n;
use crate::menubar::{Bar, Observers, Reads};
use crate::pet::{PetLayer, StepSnow};
use crate::placement::{self, GAP, Pet};
use crate::screens::{self, Cover};

/// Walking widens the status item to about this many pet lengths.
const WALK_PETS: f64 = 3.0;
/// NSStatusWindowLevel: above the menu bar (24), with the status items.
const PANEL_LEVEL: isize = 25;
/// Asked for Accessibility once (§1.2: never again after a "no"; the menu offers it).
const ASKED_KEY: &str = "askedAccessibility";

enum Host {
    Item {
        item: Retained<NSStatusItem>,
        root: Retained<CALayer>,
    },
    Panel {
        panel: Retained<NSPanel>,
        /// The free space now, left and right x in points.
        left: f64,
        right: f64,
    },
}

pub struct TopBar {
    /// Not over a full-screen app (`screens::Cover`).
    shown: bool,
    /// When the next once-a-second check is due (the bar's look, Accessibility).
    slow_at: u64,
    /// The next look whether another status item came left of the pet's (`keep_leftmost`), the
    /// time between looks, and the empty item that shows it, while there is one.
    front_at: u64,
    front_every: u64,
    probe: Option<Retained<NSStatusItem>>,
    host: Host,
    pet: PetLayer,
    atlas: Atlas,
    player: Player,
    size: Pet,
    scale: f64,
    /// Points per art cell.
    cell: f64,
    /// The menu bar strip: bottom y and height (main display).
    strip_y: f64,
    strip_h: f64,
    /// The camera housing's right edge on the main display (notched MacBooks): the pet never
    /// goes left of it, under the camera.
    notch_right: Option<f64>,
    /// The status item's length at home and now, in points.
    home_len: f64,
    len: f64,
    /// The status item was made again for this widening (`go_leftmost`); cleared back at home.
    fronted: bool,
    bar: Option<Bar>,
    /// Workspace observers that wake the bar reader.
    watch: Observers,
    /// New Year: snow over the pet (PROTOCOL §5.5), in the bar's light or dark style.
    new_year: bool,
    /// New Year snow behind the pet: in the status item, or across the panel.
    snow: Option<StepSnow>,
    /// New Year with a status item: a click-through panel over the free space left of it (from
    /// the screen centre), where the snow falls along the bar (`StepSnow`, stepped by the app).
    snow_panel: Option<(Retained<NSPanel>, f64, StepSnow)>,
    light: bool,
    /// An app's full-screen Space exists (or the Spaces cannot be read): its menu bar shows a
    /// copy of the status item of its own, drawn again only when the button displays (`tick`).
    full_spaces: bool,
    /// The pet moved between the panel and a status item since the controller last asked
    /// (`take_host_changed`).
    host_changed: bool,
    /// The pet's copy in the menu bar over an app's full-screen Space (`mirror`).
    /// New Year: with its own snow (white: that bar is black). With a status item (macOS slides
    /// the item itself down) it is only the snow over the free space.
    mirror: Option<(Retained<NSPanel>, Option<PetLayer>, Option<StepSnow>)>,
}

/// Starts the pet in the top bar (as a status item; it moves into the panel once AX gives the
/// free space). The app's controller ticks it and stops it when the place changes.
pub fn start(mtm: MainThreadMarker, new_year: bool) -> TopBar {
    let main = screens::screens(mtm).into_iter().find(|s| s.main);
    let (scale, menu_h, top) = main.as_ref().map_or((2.0, 24.0, 900.0), |s| {
        (s.scale, s.menu_bar_h, s.frame.max_y())
    });
    let notch_right = main.as_ref().and_then(|s| s.notch).map(|n| n.max_x());
    let size = Pet::menu_bar(menu_h.max(22.0), scale);
    let cell = size.px as f64 / scale;
    let home_len = (size.w + GAP).ceil();

    let (host, bar_h) = make_item(mtm, home_len);
    // Light-bar colours (PROTOCOL §5.5) when the menu bar is light. On macOS 26+ the bar is
    // see-through and its look follows the wallpaper, not the system theme: ask our button,
    // which takes the bar's own appearance.
    let dark = match &host {
        Host::Item { item, .. } => item
            .button(mtm)
            .is_none_or(|b| b.effectiveAppearance().name().to_string().contains("Dark")),
        Host::Panel { .. } => true,
    };
    let atlas = Atlas::load_for(new_year, size.compact, !dark);
    let pet = item_pet(&host, cell, size.bottom_in(bar_h));

    // Accessibility: read the bar with it when granted; ask once otherwise (§1.2). An
    // auto-hiding menu bar (no strip) stays a status item, which hides with the bar.
    let bar = if menu_h > 0.0 && ax::trusted() {
        Some(Bar::start(Reads::TopBar))
    } else {
        if menu_h > 0.0 && !ax::by_hand() {
            ask_once(mtm);
        }
        None
    };

    let mut top = TopBar {
        slow_at: 0,
        front_at: FRONT_MS,
        front_every: FRONT_MS,
        probe: None,
        host,
        pet,
        atlas,
        player: Player::new(false),
        size,
        scale,
        cell,
        strip_y: top - menu_h,
        strip_h: menu_h,
        notch_right,
        home_len,
        len: home_len,
        fronted: false,
        watch: bar.as_ref().map(Bar::watch).unwrap_or_default(),
        new_year,
        snow: None,
        snow_panel: None,
        shown: true,
        light: !dark,
        bar,
        full_spaces: true,
        host_changed: false,
        mirror: None,
    };
    top.snow = top.item_snow(bar_h);
    top.player.x = top.bounds().home;
    top
}

/// Asks for Accessibility once, with our own explanation (§1.2): the system's own prompt
/// (`AXIsProcessTrustedWithOptions`) did not show on macOS 27.3, so "Open Settings" also opens
/// Privacy & Security → Accessibility, where Clawdy is now listed. Shown a second after start,
/// over the pet already in the menu bar; never again after an answer.
fn ask_once(mtm: MainThreadMarker) {
    let defaults = NSUserDefaults::standardUserDefaults();
    let key = NSString::from_str(ASKED_KEY);
    if defaults.boolForKey(&key) {
        return;
    }
    let block = RcBlock::new(move |_t: NonNull<NSTimer>| {
        let defaults = NSUserDefaults::standardUserDefaults();
        defaults.setBool_forKey(true, &NSString::from_str(ASKED_KEY));
        let t = l10n::load();
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str(&t.t("ax.title")));
        alert.setInformativeText(&NSString::from_str(&t.t("ax.topbar")));
        alert.addButtonWithTitle(&NSString::from_str(&t.t("ax.open")));
        alert.addButtonWithTitle(&NSString::from_str(&t.t("ax.later")));
        NSApplication::sharedApplication(mtm).activate();
        if alert.runModal() == NSAlertFirstButtonReturn {
            ax::ask(); // lists Clawdy in the Accessibility settings
            let url =
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";
            if let Some(url) = NSURL::URLWithString(&NSString::from_str(url)) {
                NSWorkspace::sharedWorkspace().openURL(&url);
            }
        }
    });
    let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(1.0, false, &block) };
    unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
}

fn make_item(mtm: MainThreadMarker, len: f64) -> (Host, f64) {
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(len);
    let root = CALayer::new();
    let mut bar_h = 24.0;
    if let Some(layer) = item.button(mtm).and_then(|b| {
        b.setWantsLayer(true);
        b.layer()
    }) {
        // undo the button's flip, so frames count from the bottom left as everywhere else
        root.setGeometryFlipped(layer.contentsAreFlipped());
        // The button is 22 pt (NSStatusBar.thickness) in a 30 pt bar: draw past its bounds, or
        // the beanie's top and the snow are cut at the button's edge.
        layer.setMasksToBounds(false);
        root.setMasksToBounds(false);
        root.setFrame(layer.bounds());
        layer.addSublayer(&root);
        bar_h = layer.bounds().size.height;
    }
    (Host::Item { item, root }, bar_h)
}

fn item_pet(host: &Host, cell: f64, bottom: f64) -> PetLayer {
    let pet = PetLayer::new(cell, CGPoint::new(GAP / 2.0, bottom));
    if let Host::Item { root, .. } = host {
        root.addSublayer(&pet.layer);
    }
    pet
}

/// A click-through panel over the bar from `left` to `right`. `copy`: the pet's copy in a
/// full-screen app's menu bar (`TopBar::mirror`): allowed in that Space, and unseen until it is
/// faded in.
fn make_panel(
    mtm: MainThreadMarker,
    (left, right): (f64, f64),
    (y, h): (f64, f64),
    copy: bool,
) -> Retained<NSPanel> {
    let rect = NSRect::new(NSPoint::new(left, y), NSSize::new(right - left, h));
    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
        mtm.alloc(),
        rect,
        NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
        NSBackingStoreType::Buffered,
        false,
    );
    unsafe { panel.setReleasedWhenClosed(false) };
    panel.setOpaque(false);
    panel.setBackgroundColor(Some(&NSColor::clearColor()));
    panel.setHasShadow(false);
    // clicks reach the app menus under it (the pet's own clicks: the hit panel, app.rs)
    panel.setIgnoresMouseEvents(true);
    panel.setLevel(PANEL_LEVEL);
    // on one Space, brought along to each desktop (`screens::FOLLOW`), never into an app's
    // full-screen Space: only the copy goes there (§1.1)
    panel.setCollectionBehavior(if copy {
        screens::FOLLOW_FULL
    } else {
        screens::FOLLOW
    });
    if copy {
        panel.setAlphaValue(0.0);
    }
    if let Some(view) = panel.contentView() {
        view.setWantsLayer(true);
    }
    panel.orderFrontRegardless();
    panel
}

impl TopBar {
    /// The zone's length in points: the status item, or the panel's free space.
    fn zone_len(&self) -> f64 {
        match &self.host {
            Host::Item { .. } => self.len - GAP,
            Host::Panel { left, right, .. } => right - left,
        }
    }

    /// The zone in art cells, home at its right end (next to the status icons).
    fn bounds(&self) -> Bounds {
        let cells = (self.zone_len() / self.cell).floor() as i32;
        let max_x = (cells - self.atlas.fw).max(0);
        Bounds {
            min_x: 0,
            max_x,
            home: max_x,
            scale: 1,
            ..Bounds::default()
        }
    }

    /// The free space from the AX readings: after the app menus up to the status items.
    /// None while the status items are unknown.
    fn free_space(&self) -> Option<(f64, f64)> {
        let e = self.bar.as_ref()?.get();
        let status_left = e.status_left?;
        // the app menus unknown: room for a walk left of the status items
        let no_menus = status_left - GAP - self.size.w * WALK_PETS;
        Some(placement::bar_space(
            e.menus_right,
            status_left,
            self.notch_right,
            no_menus,
        ))
    }

    /// Room to the left of the status item: up to the screen centre, at most `WALK_PETS` pets.
    fn walk_len(&self, mtm: MainThreadMarker) -> f64 {
        let Host::Item { item, .. } = &self.host else {
            return self.home_len;
        };
        let Some(window) = item.button(mtm).and_then(|b| b.window()) else {
            return self.home_len;
        };
        let f = window.frame();
        let centre = window.screen().map_or(f.origin.x, |s| {
            s.frame().origin.x + s.frame().size.width / 2.0
        });
        // not under the camera
        let centre = placement::right_of_camera(centre, self.notch_right);
        let room = f.origin.x + f.size.width - centre;
        (self.size.w * WALK_PETS + GAP)
            .min(room)
            .max(self.home_len)
            .floor()
    }

    /// Status item: follows the bar's light or dark look (macOS 26+: the wallpaper under the
    /// see-through bar decides it). A new button reports the light look for one run-loop turn
    /// and the bar's own a moment later (measured: 0.04 s), so this runs every step. The panel
    /// keeps the look read through the item it starts from; a theme or wallpaper change
    /// restarts the place (app.rs).
    fn follow_look(&mut self, mtm: MainThreadMarker) {
        let Host::Item { item, .. } = &self.host else {
            return;
        };
        let Some(dark) = item
            .button(mtm)
            .map(|b| b.effectiveAppearance().name().to_string().contains("Dark"))
        else {
            return;
        };
        if self.light != dark {
            return;
        }
        self.light = !dark;
        if std::env::var_os("CLAWDY_LOG").is_some() {
            eprintln!(
                "clawdy topbar: the bar looks {}",
                if dark { "dark" } else { "light" }
            );
        }
        self.atlas = Atlas::load_for(self.new_year, self.size.compact, self.light);
        self.pet.invalidate();
        if let Some(s) = &mut self.snow {
            s.recolor(self.light);
        }
        if let Some((_, _, s)) = &mut self.snow_panel {
            s.recolor(self.light);
        }
    }

    /// New Year with a status item: keeps the snow panel over the free space left of the item.
    fn place_snow_panel(&mut self, mtm: MainThreadMarker) {
        let Host::Item { item, .. } = &self.host else {
            return;
        };
        if !self.shown {
            return; // ordered in now it would land on the full-screen app's Space
        }
        if !self.new_year {
            return;
        }
        let Some(window) = item.button(mtm).and_then(|b| b.window()) else {
            return;
        };
        let f = window.frame();
        let Some(screen) = window.screen() else {
            return;
        };
        let left = screen.frame().origin.x + screen.frame().size.width / 2.0;
        let left = placement::right_of_camera(left, self.notch_right);
        let right = f.origin.x;
        if f.size.height <= 0.0 || right - left < 10.0 {
            return;
        }
        let w = right - left;
        match &mut self.snow_panel {
            Some((_, at, _)) if (*at - right).abs() < 0.5 => {}
            Some((p, at, snow)) => {
                p.setFrame_display(
                    NSRect::new(
                        NSPoint::new(left, self.strip_y),
                        NSSize::new(w, self.strip_h),
                    ),
                    false,
                );
                *at = right;
                snow.moved(0.0, 0.0, w, self.strip_h); // the left edge stays (the centre)
            }
            None => {
                let p = make_panel(mtm, (left, right), (self.strip_y, self.strip_h), false);
                let Some(layer) = p.contentView().and_then(|v| v.layer()) else {
                    return;
                };
                let snow =
                    StepSnow::new(&layer, w, self.strip_h, self.cell, self.scale, self.light);
                self.snow_panel = Some((p, right, snow));
            }
        }
    }

    /// Status item: changes its length. It grows to the left, so the pet keeps its place on
    /// screen by moving right inside it.
    fn set_len(&mut self, len: f64) {
        let Host::Item { item, root } = &self.host else {
            return;
        };
        if (len - self.len).abs() < 0.5 {
            return;
        }
        item.setLength(len);
        let h = root.frame().size.height;
        root.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(len, h)));
        self.player.x += ((len - self.len) / self.cell).round() as i32;
        self.len = len;
    }

    /// Status item: makes the item again, with the same pet and snow, before it widens. macOS puts
    /// a new item left of all the others, so the widened item grows into the free space; an item
    /// that came later (the system's Now Playing) stood left of it, and widening tore it away
    /// from the other icons (the user saw). Once per widening.
    fn go_leftmost(&mut self, mtm: MainThreadMarker) {
        if self.fronted {
            return;
        }
        self.fronted = true;
        let Host::Item { item, root } = &mut self.host else {
            return;
        };
        let new = NSStatusBar::systemStatusBar().statusItemWithLength(self.len);
        let Some(layer) = new.button(mtm).and_then(|b| {
            b.setWantsLayer(true);
            b.layer()
        }) else {
            NSStatusBar::systemStatusBar().removeStatusItem(&new);
            return;
        };
        root.removeFromSuperlayer();
        root.setGeometryFlipped(layer.contentsAreFlipped());
        layer.setMasksToBounds(false);
        layer.addSublayer(root);
        NSStatusBar::systemStatusBar().removeStatusItem(item);
        *item = new;
        log("status item made again, left of the others");
    }

    /// Status item: back to the left end when another item came after it. macOS puts every new item
    /// left of the others and, without Accessibility, tells nobody: an empty item made for a
    /// moment stands at the left end, and touches the pet's when nothing is between them. Only
    /// then is the pet's item made again, as that blinks (0.2 s). An item that is back in front
    /// each time (the system's own) is looked for ever more rarely.
    fn keep_leftmost(&mut self, mtm: MainThreadMarker, now: u64) {
        if now < self.front_at {
            return;
        }
        let bar = NSStatusBar::systemStatusBar();
        let Some(probe) = self.probe.take() else {
            // walking or a wide clip: at the left end already
            if self.len <= self.home_len {
                self.probe = Some(bar.statusItemWithLength(1.0));
                self.front_at = now + PROBE_MS;
            }
            return;
        };
        let frame = |i: &NSStatusItem| i.button(mtm)?.window().map(|w| w.frame());
        let frames = match &self.host {
            Host::Item { item, .. } => frame(&probe).zip(frame(item)),
            Host::Panel { .. } => None,
        };
        bar.removeStatusItem(&probe);
        self.front_at = now + self.front_every;
        let Some((p, own)) = frames else { return };
        // not given a place (no room left in the bar): nothing is known
        if p.size.height < 1.0 || p.origin.y != own.origin.y || self.len > self.home_len {
            return;
        }
        if own.origin.x - (p.origin.x + p.size.width) < 4.0 {
            self.front_every = FRONT_MS;
            return;
        }
        self.fronted = false;
        self.go_leftmost(mtm);
        self.fronted = false;
        self.front_every = (self.front_every * 2).min(3_600_000);
    }

    /// New Year: the snow over a status item `bar_h` high (the button; the bar is higher).
    fn item_snow(&self, bar_h: f64) -> Option<StepSnow> {
        let Host::Item { root, .. } = &self.host else {
            return None;
        };
        if !self.new_year {
            return None;
        }
        // stepped by the app: render-server particles never show in a status item
        let area = CALayer::new();
        area.setFrame(CGRect::new(
            CGPoint::new(0.0, -(self.strip_h - bar_h) / 2.0),
            CGSize::new(self.home_len, self.strip_h),
        ));
        root.addSublayer(&area);
        Some(StepSnow::new(
            &area,
            self.home_len,
            self.strip_h,
            self.cell,
            self.scale,
            self.light,
        ))
    }

    /// Moves from the panel back into a status item: the free space became shorter than the
    /// pet (more status icons, longer app menus), and macOS keeps a status item's room (§2 "No
    /// room"). Before this the panel stayed where it was, the pet over other apps' icons.
    fn move_to_item(&mut self, mtm: MainThreadMarker) {
        log("no room in the free space: a status item again");
        if let Some((p, _, _)) = self.mirror.take() {
            p.orderOut(None);
        }
        if let Host::Panel { panel, .. } = &self.host {
            panel.orderOut(None);
        }
        let (host, bar_h) = make_item(mtm, self.home_len);
        self.pet = item_pet(&host, self.cell, self.size.bottom_in(bar_h));
        self.host = host;
        self.snow = self.item_snow(bar_h);
        self.len = self.home_len;
        self.fronted = false;
        self.host_changed = true;
        self.player.x = self.bounds().home;
    }

    fn drop_probe(&mut self) {
        if let Some(probe) = self.probe.take() {
            NSStatusBar::systemStatusBar().removeStatusItem(&probe);
        }
    }

    /// Moves from the status item into the panel over the free space.
    fn move_to_panel(&mut self, mtm: MainThreadMarker, left: f64, right: f64) {
        self.drop_probe();
        log(&format!(
            "panel {left}..{right}, edges {:?}",
            self.bar.as_ref().map(Bar::get)
        ));
        self.snow = None;
        if let Some((p, _, _)) = self.snow_panel.take() {
            p.orderOut(None);
        }
        if let Host::Item { item, .. } = &self.host {
            NSStatusBar::systemStatusBar().removeStatusItem(item);
            // the other items move right into its place: read their edge again
            if let Some(bar) = &self.bar {
                bar.poke();
            }
        }
        // a copy made for the status item (its snow only) is not the panel's: made again
        if let Some((p, _, _)) = self.mirror.take() {
            p.orderOut(None);
        }
        let panel = make_panel(mtm, (left, right), (self.strip_y, self.strip_h), false);
        if !self.shown {
            // a full-screen app is in front: unseen until the controller has looked (`set_cover`)
            panel.setAlphaValue(0.0);
        }
        self.host_changed = true;
        let pet = PetLayer::new(
            self.cell,
            CGPoint::new(0.0, self.size.bottom_in(self.strip_h)),
        );
        if let Some(layer) = panel.contentView().and_then(|v| v.layer()) {
            layer.addSublayer(&pet.layer);
            if self.new_year {
                self.snow = Some(StepSnow::new(
                    &layer,
                    right - left,
                    self.strip_h,
                    self.cell,
                    self.scale,
                    self.light,
                ));
            }
        }
        self.pet = pet;
        self.host = Host::Panel { panel, left, right };
        self.player.x = self.bounds().home;
    }

    /// Panel: follows the free space; a change that hits the pet knocks it (PROTOCOL §5.4).
    fn follow(&mut self, left: f64, right: f64, now: u64) {
        let pos = self.player.draw_pos(&self.atlas);
        let Host::Panel {
            panel,
            left: old_l,
            right: old_r,
        } = &mut self.host
        else {
            return;
        };
        if (left - *old_l).abs() < 1.0 && (right - *old_r).abs() < 1.0 {
            return;
        }
        log(&format!(
            "free space {}..{} -> {left}..{right}",
            *old_l, *old_r
        ));
        let scale = self.scale;
        let px = |v: f64| (v * scale).round() as i32;
        let dir = knock_dir(
            Span {
                left: px(*old_l),
                right: px(*old_r),
            },
            Span {
                left: px(left),
                right: px(right),
            },
            px(*old_l + pos as f64 * self.cell),
            px(self.size.w),
        );
        // keep the pet where it is on screen; the knock then throws it
        let shift = ((left - *old_l) / self.cell).round() as i32;
        let dx = *old_l - left;
        (*old_l, *old_r) = (left, right);
        panel.setFrame_display(
            NSRect::new(
                NSPoint::new(left, self.strip_y),
                NSSize::new(right - left, self.strip_h),
            ),
            false,
        );
        self.player.x -= shift;
        if dir != 0 {
            self.player.knock(dir, now);
        }
        if let Some(snow) = &mut self.snow {
            snow.moved(dx, 0.0, right - left, self.strip_h);
        }
    }
}

/// Diagnostics to stderr when `CLAWDY_LOG` is set.
fn log(msg: &str) {
    if std::env::var_os("CLAWDY_LOG").is_some() {
        eprintln!("clawdy: {msg}");
    }
}

impl TopBar {
    /// One step: follows the free space and the walking item, advances the animation in `base`
    /// (the controller's state). Returns how long to sleep, at most a second.
    pub fn tick(&mut self, mtm: MainThreadMarker, now: u64, base: Base) -> u64 {
        tick(self, mtm, now, base)
    }

    /// Where a bubble's tail points (screen points): under the pet, the bubble below the bar.
    pub fn anchor(&self, mtm: MainThreadMarker) -> (f64, f64, Toward) {
        let pos = self.player.draw_pos(&self.atlas) as f64 * self.cell;
        match &self.host {
            Host::Panel { left, .. } => {
                (left + pos + self.size.w / 2.0, self.strip_y, Toward::Down)
            }
            Host::Item { item, .. } => {
                let f = item
                    .button(mtm)
                    .and_then(|b| b.window())
                    .map(|w| w.frame())
                    .unwrap_or_default();
                (
                    f.origin.x + GAP / 2.0 + pos + self.size.w / 2.0,
                    f.origin.y,
                    Toward::Down,
                )
            }
        }
    }

    /// The pet on screen for clicks (the panel): its own frame across the bar. None for the
    /// status item, whose button takes its clicks itself (`owns`).
    pub fn pet_rect(&self) -> Option<NSRect> {
        let Host::Panel { left, .. } = &self.host else {
            return None;
        };
        let pos = self.player.draw_pos(&self.atlas) as f64 * self.cell;
        Some(NSRect::new(
            NSPoint::new(left + pos, self.strip_y),
            NSSize::new(self.size.w, self.strip_h),
        ))
    }

    /// A drawn pixel of the pet at screen point `p` (clicks). The status
    /// item takes clicks anywhere on it, like every status item.
    pub fn drawn_at(&self, p: NSPoint) -> bool {
        match &self.host {
            Host::Item { .. } => true,
            Host::Panel { panel, .. } => {
                let o = panel.frame().origin;
                self.pet.drawn_at(&self.atlas, p.x - o.x, p.y - o.y)
            }
        }
    }

    /// The status item's window (its clicks are the pet's).
    pub fn owns(&self, mtm: MainThreadMarker, w: &NSWindow) -> bool {
        match &self.host {
            Host::Item { item, .. } => item
                .button(mtm)
                .and_then(|b| b.window())
                .is_some_and(|bw| std::ptr::eq(&*bw, w)),
            Host::Panel { .. } => false,
        }
    }

    /// A one-shot clip (done, error, wave, …).
    pub fn request(&mut self, shot: Shot) {
        self.player.request(shot);
    }

    /// The controller moves the pet to another place: this one's player goes along.
    pub fn take_player(&mut self) -> Player {
        std::mem::replace(&mut self.player, Player::new(false))
    }

    /// The pet from the previous place, here now: home, facing this place.
    pub fn adopt(&mut self, mut p: Player, now: u64) {
        p.moved(false, now);
        p.atlas_changed(&self.atlas, now);
        self.player = p;
        self.player.x = self.bounds().home;
    }

    /// The pet's window is on the Space shown now. The status item: always (it is in the menu
    /// bar of every Space and slides down with it over a full-screen app).
    pub fn on_active_space(&self) -> bool {
        match &self.host {
            Host::Panel { panel, .. } => panel.isOnActiveSpace(),
            Host::Item { .. } => true,
        }
    }

    /// A full-screen app (`screens::Cover`): the panel, and a status item's snow panel. The
    /// status item itself is never covered: it is in the menu bar and slides down with it over a
    /// full-screen app (app.rs `look`, `item_full`).
    pub fn set_cover(&mut self, cover: Cover) {
        let panels = match &self.host {
            Host::Panel { panel, .. } => Some(panel),
            Host::Item { .. } => None,
        }
        .into_iter()
        .chain(self.snow_panel.as_ref().map(|(p, _, _)| p));
        for p in panels {
            crate::screens::apply_cover(p, cover, true);
        }
        self.shown = cover == Cover::Shown;
    }

    /// Over an app's full-screen Space: a copy of the pet (the panel place) and of its snow in the
    /// slid-down menu bar (`shown`), fading with it; the pet's own windows stay on their desktop
    /// (app.rs `follow_bar`). A status item slides down with the bar itself: only its snow panel
    /// gets a copy.
    pub fn mirror(&mut self, mtm: MainThreadMarker, shown: bool) {
        let to = match (&self.host, &self.snow_panel) {
            (Host::Panel { panel, .. }, _) => panel.frame(),
            (Host::Item { .. }, Some((p, _, _))) => p.frame(),
            (Host::Item { .. }, None) => return,
        };
        let with_pet = !self.in_bar();
        if shown && self.mirror.is_none() {
            let f = to;
            let p = make_panel(
                mtm,
                (f.origin.x, f.origin.x + f.size.width),
                (f.origin.y, f.size.height),
                true,
            );
            let pet = with_pet.then(|| {
                PetLayer::new(
                    self.cell,
                    CGPoint::new(0.0, self.size.bottom_in(self.strip_h)),
                )
            });
            let mut snow = None;
            if let Some(layer) = p.contentView().and_then(|v| v.layer()) {
                if let Some(pet) = &pet {
                    layer.addSublayer(&pet.layer);
                }
                if self.new_year {
                    snow = Some(StepSnow::new(
                        &layer,
                        f.size.width,
                        self.strip_h,
                        self.cell,
                        self.scale,
                        false,
                    ));
                }
            }
            self.mirror = Some((p, pet, snow));
        }
        let Some((p, pet, snow)) = &mut self.mirror else {
            return;
        };
        let want = if shown { 1.0 } else { 0.0 };
        if shown {
            // on the full-screen app's own Space, not on every one: it slides away and back with
            // that Space and its bar (standing still on every Space, it stayed put while the
            // desktop slid in, and the snow seemed replaced)
            if !p.isOnActiveSpace() {
                p.orderFrontRegardless();
            }
            if p.frame() != to {
                p.setFrame_display(to, false);
            }
            let source = match &self.host {
                Host::Panel { .. } => self.snow.as_ref(),
                Host::Item { .. } => self.snow_panel.as_ref().map(|(_, _, s)| s),
            };
            if let (Some(s), Some(source)) = (snow.as_mut(), source) {
                s.copy_from(source);
            }
            if let Some(pet) = pet {
                pet.render(&self.atlas, &self.player);
            }
        }
        if (p.alphaValue() - want).abs() > 0.01 {
            // as the bar: in quickly, out at once
            screens::fade(p, want, if shown { 0.05 } else { 0.03 });
        }
    }

    /// Whether an app's full-screen Space exists now (`screens::Spaces::any_full`; true when
    /// that cannot be read).
    pub fn set_full_spaces(&mut self, mtm: MainThreadMarker, any: bool) {
        if any && !self.full_spaces {
            // the new Space's bar shows the pet as it is now
            self.full_spaces = true;
            self.redraw_item(mtm);
        }
        self.full_spaces = any;
    }

    /// Status item: the button displays again. The menu bar of an app's full-screen Space shows
    /// a copy of the item of its own, and a copy is redrawn only with the button: a bar sliding
    /// in showed the pet as it was first drawn (asleep) and it jumped up to its pose (the user
    /// saw, measured on the M4, macOS 27). So on every new frame while such a Space exists;
    /// not otherwise: a display of the button costs about five wake-ups of the app (measured
    /// on the M1: 8.9 a second asleep against 2.4 without).
    fn redraw_item(&self, mtm: MainThreadMarker) {
        if let Host::Item { item, .. } = &self.host
            && let Some(b) = item.button(mtm)
        {
            objc2_app_kit::NSView::setNeedsDisplay(&b, true);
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
        self.atlas = Atlas::load_for(new_year, self.size.compact, self.light);
        self.player.atlas_changed(&self.atlas, now);
        self.pet.invalidate();
        // the snow comes or goes with the theme; the copy in a full-screen app's bar is made
        // again when it is next shown
        if let Some(s) = self.snow.take()
            && matches!(self.host, Host::Item { .. })
        {
            s.remove_with_parent();
        }
        if let Some((p, _, _)) = self.snow_panel.take() {
            p.orderOut(None);
        }
        if let Some((p, _, _)) = self.mirror.take() {
            p.orderOut(None);
        }
        match &self.host {
            Host::Item { root, .. } => {
                let bar_h = root.bounds().size.height;
                self.snow = self.item_snow(bar_h);
            }
            Host::Panel { panel, left, right } => {
                if new_year && let Some(layer) = panel.contentView().and_then(|v| v.layer()) {
                    self.snow = Some(StepSnow::new(
                        &layer,
                        right - left,
                        self.strip_h,
                        self.cell,
                        self.scale,
                        self.light,
                    ));
                }
            }
        }
    }

    /// Whether the pet moved between the panel and a status item since this was last asked.
    pub fn take_host_changed(&mut self) -> bool {
        std::mem::take(&mut self.host_changed)
    }

    /// Reads the menu bar again now (the screen was unlocked).
    pub fn read_bar(&self) {
        if let Some(bar) = &self.bar {
            bar.poke();
        }
    }

    /// The menu bar's height (points).
    pub fn bar_h(&self) -> f64 {
        self.strip_h
    }

    /// The pet is a status item: in the menu bar itself, shown and hidden with it (also when it
    /// slides down over a full-screen app).
    pub fn in_bar(&self) -> bool {
        matches!(self.host, Host::Item { .. })
    }

    /// A full-screen app in front: the status item's snow panel (not in the bar) is hidden while
    /// it is on the app's Space (a full-screen window over the desktop); once the app is on a
    /// Space of its own the panel stays on its desktop, seen, and slides away and back with it
    /// (hidden, it faded in after the desktop came back: the snow "loaded again", the user saw).
    /// `own_space`: the app's own full-screen Space is shown (`screens::Spaces::current_full`).
    pub fn cover_snow(&mut self, full: bool, own_space: bool) {
        if let Some((p, _, _)) = &self.snow_panel {
            let c = match (full, own_space) {
                (false, _) => Cover::Shown,
                (true, false) => Cover::Pinned,
                (true, true) => Cover::Away,
            };
            crate::screens::apply_cover(p, c, true);
        }
        self.shown = !full;
    }

    /// The pet's windows on every Space or on one (`screens::EVERY` / `FOLLOW`).
    pub fn set_spaces(&self, every: bool) {
        if let Host::Panel { panel, .. } = &self.host {
            screens::set_spaces(panel, every);
        }
        if let Some((p, _, _)) = &self.snow_panel {
            screens::set_spaces(p, every);
        }
    }

    /// A desktop came to the front: the pet's windows go there.
    pub fn follow_space(&self) {
        if let Host::Panel { panel, .. } = &self.host {
            screens::follow(panel);
        }
        if let Some((p, _, _)) = &self.snow_panel {
            screens::follow(p);
        }
    }

    pub fn stop(&mut self) {
        if let Some((p, _, _)) = self.mirror.take() {
            p.orderOut(None);
        }
        if let Some((p, _, _)) = self.snow_panel.take() {
            p.orderOut(None);
        }
        self.drop_probe();
        match &self.host {
            Host::Item { item, .. } => NSStatusBar::systemStatusBar().removeStatusItem(item),
            Host::Panel { panel, .. } => panel.orderOut(None),
        }
        // the bar reader's thread ends when its last sender goes
        self.watch.clear();
        self.bar = None;
    }
}

/// How often the pet's status item looks whether another one came left of it, and how long the
/// empty item it looks with stays (macOS gives it its place in about 0.15 s).
const FRONT_MS: u64 = 10_000;
const PROBE_MS: u64 = 300;

fn tick(t: &mut TopBar, mtm: MainThreadMarker, now: u64, base: Base) -> u64 {
    // the bar's look and the Accessibility permission: at most once a second (each costs a
    // system call; ticks come up to every frame)
    let slow = now >= t.slow_at;
    if slow {
        t.slow_at = now + 1_000;
        t.follow_look(mtm);
    }
    // Accessibility granted later (the system prompt): start reading the bar
    if slow && t.bar.is_none() && t.strip_h > 0.0 && ax::trusted() {
        let bar = Bar::start(Reads::TopBar);
        t.watch = bar.watch();
        t.bar = Some(bar);
    }
    match (t.free_space(), &t.host) {
        (Some((l, r)), Host::Item { .. }) if r - l >= t.size.w => t.move_to_panel(mtm, l, r),
        (Some((l, r)), Host::Panel { .. }) if r - l >= t.size.w => t.follow(l, r, now),
        // shorter than the pet by more than the gap (a clock a digit wider must not send the
        // pet back and forth)
        (Some((l, r)), Host::Panel { .. }) if r - l < t.size.w - GAP => t.move_to_item(mtm),
        _ => {}
    }
    let b = t.bounds();
    t.player.x = t.player.x.clamp(b.min_x, b.max_x);
    t.player.tick(now, base, &t.atlas, &b);
    if let Host::Item { .. } = t.host {
        // Walking (after the first reminder) widens the item; so does a wide clip (the
        // needs-permission scene reaches 45 cells left of the pet). Back home, it narrows.
        let walking = base == Base::Waiting(Phase::Walk);
        t.keep_leftmost(mtm, now);
        let wide = (t.atlas.clip(t.player.clip).w as f64 * t.cell + GAP).ceil();
        if walking && t.len <= t.home_len {
            t.go_leftmost(mtm);
            let len = t.walk_len(mtm);
            t.set_len(len);
        } else if !walking && wide > t.len {
            t.go_leftmost(mtm);
            t.set_len(wide);
        }
        let b = t.bounds();
        if !walking
            && wide <= t.home_len
            && t.len > t.home_len
            && t.player.x == b.home
            && t.player.clip != "walk"
        {
            let home_len = t.home_len;
            t.set_len(home_len);
            t.fronted = false;
        }
    }
    if t.pet.render(&t.atlas, &t.player) && t.full_spaces {
        t.redraw_item(mtm);
    }
    t.place_snow_panel(mtm);
    let mut snow_ms = t.snow.as_mut().map_or(u64::MAX, |s| s.step(now));
    if let Some((_, _, s)) = &mut t.snow_panel {
        snow_ms = snow_ms.min(s.step(now));
    }
    // the copy in a full-screen app's bar: the same flakes as the desktop's snow
    if let Some((p, m, snow)) = &mut t.mirror
        && p.alphaValue() > 0.0
    {
        if let Some(m) = m {
            m.render(&t.atlas, &t.player);
        }
        let source = match &t.host {
            Host::Panel { .. } => t.snow.as_ref(),
            Host::Item { .. } => t.snow_panel.as_ref().map(|(_, _, s)| s),
        };
        if let (Some(s), Some(source)) = (snow.as_mut(), source) {
            s.copy_from(source);
        }
    }
    t.player
        .next_due(&t.atlas)
        .saturating_sub(now)
        .min(snow_ms)
        .clamp(1, 1_000)
}
