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

use clawdy_core::fit::pet_size;

/// A rectangle in AppKit global points (origin at the bottom left of the main display).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    fn from_ns(r: NSRect) -> Rect {
        Rect {
            x: r.origin.x,
            y: r.origin.y,
            w: r.size.width,
            h: r.size.height,
        }
    }
    pub fn max_x(&self) -> f64 {
        self.x + self.w
    }
    pub fn max_y(&self) -> f64 {
        self.y + self.h
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }
}

impl std::fmt::Display for Rect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}x{} at ({}, {})", self.w, self.h, self.x, self.y)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockEdge {
    Bottom,
    Left,
    Right,
}

#[derive(Clone, Debug)]
pub struct Screen {
    pub name: String,
    pub display_id: u32,
    pub builtin: bool,
    pub main: bool,
    pub frame: Rect,
    pub visible: Rect,
    pub scale: f64,
    pub safe_top: f64,
    pub aux_left: Rect,
    pub aux_right: Rect,
    /// The camera housing, when the display has one (rule 2: safe top and both areas).
    pub notch: Option<Rect>,
    /// `frame.maxY - visibleFrame.maxY` (rule 3), 0 when the menu bar is hidden.
    pub menu_bar_h: f64,
    /// The Dock's strip from frame vs visible frame (rule 5), when the Dock is on this display.
    pub dock: Option<(DockEdge, f64)>,
}

impl Screen {
    /// The pet in the menu bar: (compact, pixels per art cell), PROTOCOL §5.4 counted in pixels,
    /// at most 1 pt per cell (docs/macos.md §1 size rule).
    pub fn top_bar_pet(&self) -> (bool, i32) {
        let px = (self.menu_bar_h * self.scale).round() as i32;
        pet_size(px, true, self.scale.round() as i32)
    }

    /// The pet beside the Dock: at most 2 pt per cell (docs/macos.md §4).
    pub fn dock_pet(&self) -> Option<(bool, i32)> {
        let (edge, t) = self.dock?;
        let px = (t * self.scale).round() as i32;
        Some(pet_size(
            px,
            edge == DockEdge::Bottom,
            (2.0 * self.scale).round() as i32,
        ))
    }
}

pub fn screens(mtm: MainThreadMarker) -> Vec<Screen> {
    let main = NSScreen::mainScreen(mtm);
    NSScreen::screens(mtm)
        .iter()
        .map(|s| {
            let frame = Rect::from_ns(s.frame());
            let visible = Rect::from_ns(s.visibleFrame());
            let safe_top = s.safeAreaInsets().top;
            let aux_left = Rect::from_ns(s.auxiliaryTopLeftArea());
            let aux_right = Rect::from_ns(s.auxiliaryTopRightArea());
            let notch =
                (safe_top > 0.0 && !aux_left.is_empty() && !aux_right.is_empty()).then(|| Rect {
                    x: aux_left.max_x(),
                    y: frame.max_y() - safe_top,
                    w: aux_right.x - aux_left.max_x(),
                    h: safe_top,
                });
            let display_id = display_id(&s);
            let bottom = visible.y - frame.y;
            let left = visible.x - frame.x;
            let right = frame.max_x() - visible.max_x();
            let dock = if bottom > 0.0 {
                Some((DockEdge::Bottom, bottom))
            } else if left > 0.0 {
                Some((DockEdge::Left, left))
            } else if right > 0.0 {
                Some((DockEdge::Right, right))
            } else {
                None
            };
            Screen {
                name: s.localizedName().to_string(),
                display_id,
                builtin: CGDisplayIsBuiltin(display_id),
                main: main.as_ref().is_some_and(|m| **m == *s),
                frame,
                visible,
                scale: s.backingScaleFactor(),
                safe_top,
                aux_left,
                aux_right,
                notch,
                menu_bar_h: frame.max_y() - visible.max_y(),
                dock,
            }
        })
        .collect()
}

fn display_id(s: &NSScreen) -> u32 {
    let key = NSString::from_str("NSScreenNumber");
    s.deviceDescription()
        .objectForKey(&key)
        .and_then(|v| v.downcast::<NSNumber>().ok())
        .map_or(0, |n| n.unsignedIntValue())
}

/// The Dock's preferences (rule 5), as `defaults read com.apple.dock` shows them.
#[derive(Clone, Debug, Default)]
pub struct DockPrefs {
    pub orientation: String,
    pub tile_size: f64,
    pub autohide: bool,
    pub magnification: bool,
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
        let (compact, px) = sc.top_bar_pet();
        let kind = |c: bool| if c { "compact" } else { "full" };
        let _ = writeln!(s, "  top bar pet {} at {px} px per cell", kind(compact));
        match (sc.dock, sc.dock_pet()) {
            (Some((edge, t)), Some((compact, px))) => {
                let _ = writeln!(
                    s,
                    "  dock strip  {edge:?} {t} pt; pet {} at {px} px per cell",
                    kind(compact)
                );
            }
            _ => {
                let _ = writeln!(s, "  dock strip  none");
            }
        }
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
