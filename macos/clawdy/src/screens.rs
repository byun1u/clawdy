//! What the system says about each display, in points (docs/macos.md step 0b rules): the frame,
//! the visible frame, the menu bar strip, the notch from the auxiliary areas, the Dock's strip and
//! preferences, the WindowServer's menu bar and Dock windows, and the pet size the bar allows.
//! `--print-screen` prints it; `--debug-layout` draws it. Reading only: no permission needed.

use objc2::MainThreadMarker;
use objc2::runtime::AnyObject;
use objc2_app_kit::NSScreen;
use objc2_core_foundation::{CFArray, CFString};
use objc2_core_graphics::{
    CGDisplayIsBuiltin, CGWindowListCopyWindowInfo, CGWindowListOption, kCGNullWindowID,
    kCGWindowAlpha, kCGWindowBounds, kCGWindowIsOnscreen, kCGWindowLayer, kCGWindowName,
    kCGWindowOwnerName,
};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSRect, NSString, NSUserDefaults};

use crate::placement::{
    Choice, DockPrefs, Geometry, PlaceKind, Readings, Rect, Screen, Side, default_place, layout,
    offered,
};

pub fn screens(mtm: MainThreadMarker) -> Vec<Screen> {
    let main = NSScreen::mainScreen(mtm);
    NSScreen::screens(mtm)
        .iter()
        .map(|s| {
            let display_id = display_id(&s);
            let mut sc = Screen::from_geometry(Geometry {
                frame: rect(s.frame()),
                visible: rect(s.visibleFrame()),
                scale: s.backingScaleFactor(),
                safe_top: s.safeAreaInsets().top,
                aux_left: rect(s.auxiliaryTopLeftArea()),
                aux_right: rect(s.auxiliaryTopRightArea()),
                builtin: CGDisplayIsBuiltin(display_id),
                main: main.as_ref().is_some_and(|m| **m == *s),
            });
            sc.name = s.localizedName().to_string();
            sc.display_id = display_id;
            sc
        })
        .collect()
}

fn rect(r: NSRect) -> Rect {
    Rect {
        x: r.origin.x,
        y: r.origin.y,
        w: r.size.width,
        h: r.size.height,
    }
}

fn display_id(s: &NSScreen) -> u32 {
    let key = NSString::from_str("NSScreenNumber");
    s.deviceDescription()
        .objectForKey(&key)
        .and_then(|v| v.downcast::<NSNumber>().ok())
        .map_or(0, |n| n.unsignedIntValue())
}

pub fn dock_prefs() -> DockPrefs {
    let defaults = NSUserDefaults::standardUserDefaults();
    let Some(d) = defaults.persistentDomainForName(&NSString::from_str("com.apple.dock")) else {
        return DockPrefs::default();
    };
    let get = |k: &str| d.objectForKey(&NSString::from_str(k));
    let num = |k: &str| get(k).and_then(|v| v.downcast::<NSNumber>().ok());
    DockPrefs {
        orientation: get("orientation")
            .and_then(|v| v.downcast::<NSString>().ok())
            .map_or("bottom".into(), |s| s.to_string()),
        tile_size: num("tilesize").map_or(48.0, |n| n.doubleValue()),
        autohide: num("autohide").is_some_and(|n| n.boolValue()),
        magnification: num("magnification").is_some_and(|n| n.boolValue()),
    }
}

/// Everything `placement::layout` needs, read now. Status items, app menus and Dock icons come
/// in steps 4–5 (window list, Accessibility); until then they are unknown.
pub fn readings(mtm: MainThreadMarker) -> Readings {
    let wins = system_windows(mtm);
    let status_left = wins
        .iter()
        .filter(|w| w.layer == 25)
        .map(|w| w.bounds.x)
        .reduce(f64::min);
    Readings {
        screens: screens(mtm),
        dock: dock_prefs(),
        status_left,
        menus_right: None,
        dock_icons: None,
        dock_items: dock_items(),
    }
}

/// Items kept in the Dock plus the Trash (running apps not kept there come with AX, step 5).
fn dock_items() -> usize {
    let defaults = NSUserDefaults::standardUserDefaults();
    let Some(d) = defaults.persistentDomainForName(&NSString::from_str("com.apple.dock")) else {
        return 0;
    };
    let count = |k: &str| {
        d.objectForKey(&NSString::from_str(k))
            .and_then(|v| v.downcast::<NSArray>().ok())
            .map_or(0, |a| a.count())
    };
    count("persistent-apps") + count("persistent-others") + 1
}

/// A window of the WindowServer's list, bounds in AppKit global points.
#[derive(Clone, Debug)]
pub struct SysWindow {
    pub layer: i64,
    pub owner: String,
    pub name: String,
    pub bounds: Rect,
    pub on_screen: bool,
    pub alpha: f64,
}

/// On-screen windows at the Dock (20), menu bar (24) and status item (25) levels.
pub fn system_windows(mtm: MainThreadMarker) -> Vec<SysWindow> {
    // kCGWindowListOptionOnScreenOnly
    let Some(list) = CGWindowListCopyWindowInfo(CGWindowListOption(1), kCGNullWindowID) else {
        return Vec::new();
    };
    // CFArray of CFDictionary is toll-free bridged to NSArray of NSDictionary.
    let list: &NSArray<NSDictionary<NSString, AnyObject>> =
        unsafe { &*(&*list as *const CFArray).cast() };
    let primary_h = NSScreen::screens(mtm)
        .firstObject()
        .map_or(0.0, |s| s.frame().size.height);
    let key = |k: &CFString| -> &NSString { unsafe { &*(k as *const CFString).cast() } };
    let mut out = Vec::new();
    for w in list.iter() {
        let num = |k: &CFString| {
            w.objectForKey(key(k))
                .and_then(|v| v.downcast::<NSNumber>().ok())
        };
        let text = |k: &CFString| {
            w.objectForKey(key(k))
                .and_then(|v| v.downcast::<NSString>().ok())
                .map(|s| s.to_string())
                .unwrap_or_default()
        };
        let layer = num(unsafe { kCGWindowLayer }).map_or(0, |n| n.longLongValue());
        if !matches!(layer, 20 | 24 | 25) {
            continue;
        }
        let b = w
            .objectForKey(key(unsafe { kCGWindowBounds }))
            .and_then(|v| v.downcast::<NSDictionary>().ok());
        let field = |k: &str| {
            b.as_ref()
                .and_then(|b| b.objectForKey(&NSString::from_str(k)))
                .and_then(|v| v.downcast::<NSNumber>().ok())
                .map_or(0.0, |n| n.doubleValue())
        };
        let (x, y, bw, bh) = (field("X"), field("Y"), field("Width"), field("Height"));
        out.push(SysWindow {
            layer,
            owner: text(unsafe { kCGWindowOwnerName }),
            name: text(unsafe { kCGWindowName }),
            // CoreGraphics counts from the top left of the primary display.
            bounds: Rect {
                x,
                y: primary_h - y - bh,
                w: bw,
                h: bh,
            },
            on_screen: num(unsafe { kCGWindowIsOnscreen }).is_some_and(|n| n.boolValue()),
            alpha: num(unsafe { kCGWindowAlpha }).map_or(1.0, |n| n.doubleValue()),
        });
    }
    out
}

/// The `--print-screen` report (later also "Copy diagnostics"): no personal data.
pub fn report(mtm: MainThreadMarker) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    let os = objc2_foundation::NSProcessInfo::processInfo().operatingSystemVersionString();
    let _ = writeln!(s, "Clawdy {} on macOS {os}", env!("CARGO_PKG_VERSION"));
    for (i, sc) in screens(mtm).iter().enumerate() {
        let _ = writeln!(
            s,
            "display {i}: {}{}{} (id {})",
            sc.name,
            if sc.main { ", main" } else { "" },
            if sc.builtin { ", built-in" } else { "" },
            sc.display_id
        );
        let _ = writeln!(s, "  frame       {}", sc.frame);
        let _ = writeln!(s, "  visible     {}", sc.visible);
        let _ = writeln!(s, "  scale       {}", sc.scale);
        let _ = writeln!(s, "  safe top    {}", sc.safe_top);
        let _ = writeln!(s, "  aux left    {}", sc.aux_left);
        let _ = writeln!(s, "  aux right   {}", sc.aux_right);
        let notch = sc.notch.map_or("none".to_owned(), |n| n.to_string());
        let _ = writeln!(s, "  notch       {notch}");
        let _ = writeln!(s, "  menu bar    {} pt", sc.menu_bar_h);
        let p = sc.top_bar_pet();
        let kind = |c: bool| if c { "compact" } else { "full" };
        let _ = writeln!(
            s,
            "  top bar pet {} at {} px per cell",
            kind(p.compact),
            p.px
        );
        match (sc.dock, sc.dock_pet()) {
            (Some((edge, t)), Some(p)) => {
                let _ = writeln!(
                    s,
                    "  dock strip  {edge:?} {t} pt; pet {} at {} px per cell",
                    kind(p.compact),
                    p.px
                );
            }
            _ => {
                let _ = writeln!(s, "  dock strip  none");
            }
        }
    }
    let r = readings(mtm);
    let names: Vec<_> = offered(&r.screens)
        .iter()
        .map(|p| format!("{p:?}"))
        .collect();
    let _ = writeln!(
        s,
        "places offered: {} (default {:?})",
        names.join(", "),
        default_place(&r.screens)
    );
    for place in [PlaceKind::Notch, PlaceKind::TopBar, PlaceKind::Dock] {
        let c = Choice {
            place,
            notch_side: Side::Right,
            dock_side: Side::Right,
        };
        let l = layout(&r, c);
        let _ = writeln!(
            s,
            "  {place:?} → {:?} on display {}, zone {}, home ({}, {}), fallback {:?}",
            l.place, l.screen, l.zone, l.home.0, l.home.1, l.fallback
        );
    }
    let d = dock_prefs();
    let _ = writeln!(
        s,
        "dock prefs: orientation {}, tilesize {}, autohide {}, magnification {}",
        d.orientation, d.tile_size, d.autohide, d.magnification
    );
    let _ = writeln!(
        s,
        "status bar thickness (not used, rule 3): {}",
        objc2_app_kit::NSStatusBar::systemStatusBar().thickness()
    );
    let wins = system_windows(mtm);
    let status = wins.iter().filter(|w| w.layer == 25).count();
    let _ = writeln!(s, "status item windows (layer 25): {status}");
    for w in wins.iter().filter(|w| w.layer != 25) {
        let _ = writeln!(
            s,
            "window layer {} {} \"{}\": {}, on screen {}, alpha {}",
            w.layer, w.owner, w.name, w.bounds, w.on_screen, w.alpha
        );
    }
    s
}
