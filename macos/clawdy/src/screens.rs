//! What the system says about each display, in points (docs/macos.md step 0b rules): the frame,
//! the visible frame, the menu bar strip, the notch from the auxiliary areas, the Dock's strip and
//! preferences, the WindowServer's menu bar and Dock windows, and the pet size the bar allows.
//! `--print-screen` prints it; `--debug-layout` draws it. Reading only: no permission needed.

use objc2::MainThreadMarker;
use objc2::runtime::AnyObject;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2_app_kit::{
    NSAnimatablePropertyContainer, NSAnimationContext, NSApplicationActivationPolicy, NSScreen,
    NSWindow, NSWindowCollectionBehavior, NSWorkspace,
};
use objc2_core_foundation::{CFArray, CFString};
use objc2_core_graphics::{
    CGDisplayIsBuiltin, CGWindowListCopyWindowInfo, CGWindowListOption, kCGNullWindowID,
    kCGWindowAlpha, kCGWindowBounds, kCGWindowIsOnscreen, kCGWindowLayer, kCGWindowName,
    kCGWindowOwnerName, kCGWindowOwnerPID,
};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSRect, NSString, NSUserDefaults};

use crate::placement::{
    Choice, DockPrefs, Geometry, PlaceKind, Readings, Rect, Screen, Side, default_place,
    dock_sides, layout, offered,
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
        // no key: never changed; the strip (visible frame) or AX gives the real size anyway
        tile_size: num("tilesize").map_or(48.0, |n| n.doubleValue()),
        autohide: num("autohide").is_some_and(|n| n.boolValue()),
        magnification: num("magnification").is_some_and(|n| n.boolValue()),
        large_size: num("largesize").map_or(128.0, |n| n.doubleValue()),
    }
}

/// Everything `placement::layout` needs, read now. Status items, app menus and Dock icons come
/// in steps 4–5 (window list, Accessibility); until then they are unknown.
pub fn readings(mtm: MainThreadMarker) -> Readings {
    let status_left = system_windows(mtm)
        .iter()
        .filter(|w| w.layer == 25)
        .map(|w| w.bounds.x)
        .reduce(f64::min);
    Readings {
        status_left,
        ..dock_readings(mtm)
    }
}

/// The readings the Dock place needs: no window list (status items do not matter there).
pub fn dock_readings(mtm: MainThreadMarker) -> Readings {
    let status_left = None;
    let (dock_tiles, dock_separators) = dock_tiles();
    Readings {
        screens: screens(mtm),
        dock: dock_prefs(),
        status_left,
        menus_right: None,
        dock_icons: None,
        dock_icon: None,
        dock_tiles,
        dock_separators,
    }
}

/// The Dock's tiles and separators, without AX (placement::dock_length): kept apps, running
/// apps that are not kept (Finder among them), recent apps when shown, folders and files, the
/// Trash; one separator before the folders, one more before a recent apps section.
/// Matches AX exactly on the M1 (24 tiles, 1 separator, 1032 pt).
fn dock_tiles() -> (usize, usize) {
    let defaults = NSUserDefaults::standardUserDefaults();
    let Some(d) = defaults.persistentDomainForName(&NSString::from_str("com.apple.dock")) else {
        return (0, 0);
    };
    let list = |k: &str| {
        d.objectForKey(&NSString::from_str(k))
            .and_then(|v| v.downcast::<NSArray>().ok())
    };
    let bundle_id = |item: &AnyObject| -> Option<String> {
        let item = item.downcast_ref::<NSDictionary>()?;
        let tile = item.objectForKey(&NSString::from_str("tile-data"))?;
        let tile = tile.downcast_ref::<NSDictionary>()?;
        let id = tile.objectForKey(&NSString::from_str("bundle-identifier"))?;
        Some(id.downcast_ref::<NSString>()?.to_string())
    };
    let ids = |k: &str| -> Vec<String> {
        list(k).map_or(Vec::new(), |a| {
            a.iter().filter_map(|i| bundle_id(&i)).collect()
        })
    };
    let kept = ids("persistent-apps");
    let others = list("persistent-others").map_or(0, |a| a.count());
    let running: Vec<String> = NSWorkspace::sharedWorkspace()
        .runningApplications()
        .iter()
        .filter(|a| a.activationPolicy() == NSApplicationActivationPolicy::Regular)
        .filter_map(|a| a.bundleIdentifier().map(|b| b.to_string()))
        .filter(|b| !kept.contains(b))
        .collect();
    let show_recents = d
        .objectForKey(&NSString::from_str("show-recents"))
        .and_then(|v| v.downcast::<NSNumber>().ok())
        .is_none_or(|n| n.boolValue());
    let recents = if show_recents {
        ids("recent-apps")
            .iter()
            .filter(|b| !kept.contains(b) && !running.contains(b))
            .count()
    } else {
        0
    };
    let tiles = kept.len() + running.len() + recents + others + 1;
    let separators = 1 + usize::from(recents > 0);
    (tiles, separators)
}

/// A window of the WindowServer's list, bounds in AppKit global points.
#[derive(Clone, Debug)]
pub struct SysWindow {
    pub layer: i64,
    pub pid: i64,
    pub owner: String,
    pub name: String,
    pub bounds: Rect,
    pub on_screen: bool,
    pub alpha: f64,
}

/// On-screen windows at the Dock (20), menu bar (24), status item (25) and pop-up menu (101)
/// levels.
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
        if !matches!(layer, 20 | 24 | 25 | 101) {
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
            pid: num(unsafe { kCGWindowOwnerPID }).map_or(0, |n| n.longLongValue()),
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

/// An app shows a window over the whole main display: its own full-screen Space, or a full-screen
/// mode of its own (video calls, games, presentations). The Dock and the menu bar are hidden then,
/// and the pet hides with them, as on Windows (a child of the taskbar). A normal window never
/// covers the menu bar, so a layer-0 window as big as the display is full screen. Reading only:
/// bounds, layers and owners need no permission. About 1 ms on the M1.
pub fn full_screen_app(mtm: MainThreadMarker) -> bool {
    let Some(main) = NSScreen::screens(mtm).firstObject() else {
        return false;
    };
    // an app's own full-screen Space: on a Mac with a notch its window starts below the camera's
    // strip (M4: 1710×1073 under a 1107 pt display), so the window's size alone misses it
    if spaces().is_some_and(|s| s.current_full) {
        return true;
    }
    let size = main.frame().size;
    // kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements
    let Some(list) = CGWindowListCopyWindowInfo(CGWindowListOption(1 | 16), kCGNullWindowID) else {
        return false;
    };
    let list: &NSArray<NSDictionary<NSString, AnyObject>> =
        unsafe { &*(&*list as *const CFArray).cast() };
    let key = |k: &CFString| -> &NSString { unsafe { &*(k as *const CFString).cast() } };
    let me = std::process::id() as i64;
    list.iter().any(|w| {
        let num = |k: &CFString| {
            w.objectForKey(key(k))
                .and_then(|v| v.downcast::<NSNumber>().ok())
        };
        if num(unsafe { kCGWindowLayer }).map_or(-1, |n| n.longLongValue()) != 0
            || num(unsafe { kCGWindowOwnerPID }).map_or(me, |n| n.longLongValue()) == me
            || num(unsafe { kCGWindowAlpha }).is_some_and(|n| n.doubleValue() <= 0.0)
        {
            return false;
        }
        let Some(b) = w
            .objectForKey(key(unsafe { kCGWindowBounds }))
            .and_then(|v| v.downcast::<NSDictionary>().ok())
        else {
            return false;
        };
        let field = |k: &str| {
            b.objectForKey(&NSString::from_str(k))
                .and_then(|v| v.downcast::<NSNumber>().ok())
                .map_or(f64::NAN, |n| n.doubleValue())
        };
        // CoreGraphics bounds: from the main display's top left
        field("X") <= 0.0
            && field("Y") <= 0.0
            && field("X") + field("Width") >= size.width
            && field("Y") + field("Height") >= size.height
    })
}

/// How the pet's windows meet Spaces. On every Space (`EVERY`) they stay put while desktops
/// switch, as the user likes, but they also show in apps' full-screen Spaces: macOS draws them
/// there as a switch ends, before any notice, for 2–3 frames (recorded at 60 fps on the M1,
/// macOS 27.3). No setting is "every desktop but not full-screen Spaces" (eight tried, every
/// window level too; adding a window to chosen Spaces is refused on macOS 27). So next to a
/// full-screen Space, and from the moment an app comes to the front, they live on one Space
/// (`FOLLOW`) and the app brings them to each desktop (`follow`), never into a full-screen one.
pub const EVERY: NSWindowCollectionBehavior = NSWindowCollectionBehavior(
    NSWindowCollectionBehavior::CanJoinAllSpaces.0
        | NSWindowCollectionBehavior::Stationary.0
        | NSWindowCollectionBehavior::IgnoresCycle.0,
);
pub const FOLLOW: NSWindowCollectionBehavior = NSWindowCollectionBehavior(
    NSWindowCollectionBehavior::MoveToActiveSpace.0 | NSWindowCollectionBehavior::IgnoresCycle.0,
);

/// The main display's Spaces as the WindowServer lists them: is any an app's full-screen Space,
/// and is one next to the Space shown (Ctrl+arrow and swipes go to a neighbour, with no notice
/// until they end). Not public API: looked up at run time; None without it.
pub struct Spaces {
    pub any_full: bool,
    pub next_to_full: bool,
    /// The Space shown now is an app's full-screen Space.
    pub current_full: bool,
}

pub fn spaces() -> Option<Spaces> {
    type MainConnection = unsafe extern "C" fn() -> i32;
    type CopySpaces = unsafe extern "C" fn(i32) -> *const CFArray;
    let find = |n: &std::ffi::CStr| unsafe { libc::dlsym(libc::RTLD_DEFAULT, n.as_ptr()) };
    let (conn, copy) = (
        find(c"CGSMainConnectionID"),
        find(c"CGSCopyManagedDisplaySpaces"),
    );
    if conn.is_null() || copy.is_null() {
        return None;
    }
    let conn: MainConnection = unsafe { std::mem::transmute(conn) };
    let copy: CopySpaces = unsafe { std::mem::transmute(copy) };
    let list = unsafe { copy(conn()) };
    let list = std::ptr::NonNull::new(list.cast_mut())?;
    // Copy rule: ours to release
    let list = unsafe { objc2_core_foundation::CFRetained::from_raw(list) };
    let displays: &NSArray<NSDictionary<NSString, AnyObject>> =
        unsafe { &*(&*list as *const CFArray).cast() };
    let id = |d: &NSDictionary<NSString, AnyObject>| {
        d.objectForKey(&NSString::from_str("ManagedSpaceID"))
            .and_then(|v| v.downcast::<NSNumber>().ok())
            .map(|n| n.longLongValue())
    };
    let mut any_full = false;
    let mut next_to_full = false;
    let mut current_full = false;
    for d in displays.iter() {
        let current = d
            .objectForKey(&NSString::from_str("Current Space"))
            .and_then(|v| v.downcast::<NSDictionary>().ok())
            .and_then(|c| {
                let c: &NSDictionary<NSString, AnyObject> =
                    unsafe { &*(&*c as *const NSDictionary).cast() };
                id(c)
            });
        let Some(spaces) = d
            .objectForKey(&NSString::from_str("Spaces"))
            .and_then(|v| v.downcast::<NSArray>().ok())
        else {
            continue;
        };
        let spaces: &NSArray<NSDictionary<NSString, AnyObject>> =
            unsafe { &*(&*spaces as *const NSArray).cast() };
        let kinds: Vec<(Option<i64>, bool)> = spaces
            .iter()
            .map(|s| {
                let full = s
                    .objectForKey(&NSString::from_str("type"))
                    .and_then(|v| v.downcast::<NSNumber>().ok())
                    .is_some_and(|n| n.longLongValue() != 0);
                (id(&s), full)
            })
            .collect();
        any_full |= kinds.iter().any(|k| k.1);
        if let Some(i) = kinds.iter().position(|k| k.0.is_some() && k.0 == current) {
            let full = |j: Option<usize>| j.and_then(|j| kinds.get(j)).is_some_and(|k| k.1);
            next_to_full |= full(i.checked_sub(1)) || full(Some(i + 1));
            current_full |= full(Some(i));
        }
    }
    Some(Spaces {
        any_full,
        next_to_full,
        current_full,
    })
}

/// The mouse and the menu bar over a full-screen app (app.rs `follow_bar`).
pub struct BarMouse {
    /// "Show the menu bar in full screen" is on: it never hides.
    pub always: bool,
    /// At the screen's top edge (the bar slides down).
    pub at_top: bool,
    /// Where a shown bar stays (the bar and the app's title bar under it).
    pub in_bar: bool,
}

/// `keep`: how far down from the screen's top a shown bar stays (`full_screen_keep`).
pub fn bar_mouse(mtm: MainThreadMarker, keep: f64) -> BarMouse {
    let always = NSUserDefaults::standardUserDefaults()
        .persistentDomainForName(&NSString::from_str("NSGlobalDomain"))
        .and_then(|d| d.objectForKey(&NSString::from_str("AppleMenuBarVisibleInFullscreen")))
        .and_then(|v| v.downcast::<NSNumber>().ok())
        .is_some_and(|n| n.boolValue());
    let top = NSScreen::screens(mtm)
        .firstObject()
        .map_or(0.0, |s| s.frame().origin.y + s.frame().size.height);
    let y = objc2_app_kit::NSEvent::mouseLocation().y;
    BarMouse {
        always,
        at_top: y >= top - 1.0,
        in_bar: y >= top - keep,
    }
}

/// How far down from the screen's top the menu bar of a full-screen app stays shown: macOS slides
/// the app's title bar and toolbar down with it and keeps both while the mouse is over them and
/// about a bar's height below (TextEdit on the M4: bar 34, title bar window 34..102; the bar went
/// with the mouse between 136 and 142 when still, at about 144 in a slow move: so 144). That
/// title bar is a window of its own, the width of the display, at the bar's bottom. Without one:
/// 4 bars.
pub fn full_screen_keep(mtm: MainThreadMarker, bar_h: f64) -> f64 {
    let Some(pid) = NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .map(|a| a.processIdentifier() as i64)
    else {
        return 4.0 * bar_h;
    };
    let Some(main) = NSScreen::screens(mtm).firstObject() else {
        return 4.0 * bar_h;
    };
    let width = main.frame().size.width;
    // kCGWindowListOptionOnScreenOnly
    let Some(list) = CGWindowListCopyWindowInfo(CGWindowListOption(1), kCGNullWindowID) else {
        return 4.0 * bar_h;
    };
    let list: &NSArray<NSDictionary<NSString, AnyObject>> =
        unsafe { &*(&*list as *const CFArray).cast() };
    let key = |k: &CFString| -> &NSString { unsafe { &*(k as *const CFString).cast() } };
    let bottom = list.iter().find_map(|w| {
        let num = |k: &CFString| {
            w.objectForKey(key(k))
                .and_then(|v| v.downcast::<NSNumber>().ok())
                .map(|n| n.doubleValue())
        };
        if num(unsafe { kCGWindowOwnerPID }) != Some(pid as f64)
            || num(unsafe { kCGWindowLayer }) != Some(0.0)
        {
            return None;
        }
        let b = w
            .objectForKey(key(unsafe { kCGWindowBounds }))
            .and_then(|v| v.downcast::<NSDictionary>().ok())?;
        let field = |k: &str| {
            b.objectForKey(&NSString::from_str(k))
                .and_then(|v| v.downcast::<NSNumber>().ok())
                .map_or(f64::NAN, |n| n.doubleValue())
        };
        // CoreGraphics bounds, from the top: right under the bar, the display's width, short
        ((field("Y") - bar_h).abs() <= 2.0
            && field("Width") >= width - 1.0
            && field("Height") < 200.0)
            .then(|| field("Y") + field("Height"))
    });
    bottom.map_or(4.0 * bar_h, |b| b + bar_h + 8.0)
}

/// A pop-up menu of another app is open (one of the menu bar's menus keeps the bar shown). Our
/// own bubble, list and menu are at that level too: not counted.
pub fn menu_open(mtm: MainThreadMarker) -> bool {
    let me = std::process::id() as i64;
    system_windows(mtm)
        .iter()
        .any(|w| w.layer == 101 && w.pid != me)
}

/// The pet's windows and a full-screen app (app.rs): shown (`Shown`); invisible at once when a
/// window as big as the display shows on the pet's desktop (`Pinned`); visible again once that
/// app is in its own full-screen Space, where the pet is not (`Away`: it stays on its desktop
/// and slides back in with it); still on the pet's desktop a moment later, a full-screen mode on
/// the desktop itself (a call, a game): ordered out (`Hidden`). It never shows over either.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cover {
    Shown,
    Pinned,
    Away,
    Hidden,
}

/// How long the pet takes to fade back in where it was hidden or invisible (s): it comes back
/// only once the check says the full-screen app is gone, so it fades in instead of popping up.
const FADE_IN_S: f64 = 0.25;

/// Applies `cover` to one of the pet's windows; `show`: order it in again when shown (onto the
/// Space shown now).
pub fn apply_cover(w: &NSWindow, cover: Cover, show: bool) {
    match cover {
        Cover::Shown => {
            let hidden = !w.isVisible();
            if hidden && !show {
                w.setAlphaValue(1.0); // ordered in later by its owner
                return;
            }
            if hidden || w.alphaValue() < 1.0 {
                if hidden {
                    w.setAlphaValue(0.0);
                    w.orderFrontRegardless();
                }
                let block = RcBlock::new(|ctx: NonNull<NSAnimationContext>| {
                    unsafe { ctx.as_ref() }.setDuration(motion(FADE_IN_S));
                    w.animator().setAlphaValue(1.0);
                });
                NSAnimationContext::runAnimationGroup(&block);
            }
        }
        Cover::Pinned => w.setAlphaValue(0.0),
        Cover::Away => w.setAlphaValue(1.0),
        Cover::Hidden => w.orderOut(None),
    }
}

/// A UI transition's length: none with the system's Reduce Motion (the pet's own animations stay:
/// they are what it is for).
fn motion(secs: f64) -> f64 {
    if NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion() {
        0.0
    } else {
        secs
    }
}

/// Fades one of the pet's windows to `alpha` over `secs`.
pub fn fade(w: &NSWindow, alpha: f64, secs: f64) {
    let block = RcBlock::new(|ctx: NonNull<NSAnimationContext>| {
        unsafe { ctx.as_ref() }.setDuration(motion(secs));
        w.animator().setAlphaValue(alpha);
    });
    NSAnimationContext::runAnimationGroup(&block);
}

/// Brings one of the pet's windows to the Space shown now (a desktop came to the front).
pub fn follow(w: &NSWindow) {
    if w.isVisible() {
        w.orderFrontRegardless();
    }
}

/// One of the pet's windows on every Space or on one (`EVERY` / `FOLLOW`).
pub fn set_spaces(w: &NSWindow, every: bool) {
    w.setCollectionBehavior(if every { EVERY } else { FOLLOW });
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
        match (sc.dock, sc.dock_pet(dock_prefs().tile_size)) {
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
    let names: Vec<_> = offered().iter().map(|p| format!("{p:?}")).collect();
    let _ = writeln!(
        s,
        "places offered: {} (default {:?})",
        names.join(", "),
        default_place()
    );
    let _ = writeln!(
        s,
        "dock sides with room for every animation: {:?}",
        dock_sides(&r)
    );
    for place in [PlaceKind::TopBar, PlaceKind::Dock] {
        let c = Choice {
            place,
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
