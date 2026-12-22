//! Accessibility readings (docs/macos.md §1.2, needs the user's permission):
//!
//! - The menu bar: the right edge of the frontmost app's menus (`AXMenuBar`) and every app's
//!   status items (`AXExtrasMenuBar`). On macOS 27 these are the only way to see other apps'
//!   status items (step 0b rule 6). Only x matters there, and x is the same in AX (top-left
//!   origin) and AppKit coordinates.
//! - The Dock's icon list (`AXList`): its tile and separator counts (`dock_counts`), its frame
//!   now (`dock_frame`) and at rest with one tile's size (`dock_rest`). These frames have y from
//!   the top of the main display; `dock.rs` turns them into AppKit points.
//! - `attr`, `element` and `text`: helpers for `desktop.rs` (Claude Desktop's chats) and
//!   `focus.rs` (raising a window by its title).
//!
//! Each call may wait on another app, so they run off the main thread, with a short messaging
//! timeout (`TIMEOUT_S`); a full scan of every app took ~3 s on the M1, so it runs rarely and in
//! the background, and a launched app is read on its own. An app that did not answer in time is
//! `Silent`, not an app with no menus or items: `menubar.rs` keeps its last reading and asks
//! again.

use std::ffi::c_void;
use std::ptr::NonNull;

use objc2_application_services::{
    AXError, AXIsProcessTrusted, AXIsProcessTrustedWithOptions, AXUIElement, AXValue, AXValueType,
    kAXTrustedCheckOptionPrompt,
};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFRetained, CFString, CFType, CGPoint, CGRect, CGSize, Type,
};

/// How long one AX call may wait for an app that does not answer.
const TIMEOUT_S: f32 = 0.05;

/// `CLAWDY_NO_AX=1` makes the app behave as without the permission (testing those paths from a
/// terminal that has it).
pub fn trusted() -> bool {
    std::env::var_os("CLAWDY_NO_AX").is_none()
        && unsafe { AXIsProcessTrusted() }
        // since 27.3 that is also true with access to a few chosen apps only
        && all_apps().is_none_or(|(key, all)| {
            let options = CFDictionary::from_slices(&[key], &[all]);
            unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) }
        })
}

/// macOS 27.3 and newer: the option that names the apps access is asked for, and its value for all
/// apps (`kAXTrustedCheckOptionTargetBundleIdentifier`, `kAXTrustedCheckTargetAllApplications`).
/// Looked up at run time: older systems do not have them.
fn all_apps() -> Option<(&'static CFString, &'static CFString)> {
    let constant = |name: &std::ffi::CStr| -> Option<&'static CFString> {
        let p = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
        // the symbol is a variable that holds the string
        unsafe { p.cast::<*const CFString>().as_ref()?.as_ref() }
    };
    Some((
        constant(c"kAXTrustedCheckOptionTargetBundleIdentifier")?,
        constant(c"kAXTrustedCheckTargetAllApplications")?,
    ))
}

/// The user has to add Clawdy to the settings' list by hand (macOS 27.3 and newer: asking shows
/// no window, §1.2), so the steps `guide.rs` shows differ.
/// `CLAWDY_OLD_AX=1` shows the steps of the older systems (to look at them on a new one).
pub fn by_hand() -> bool {
    std::env::var_os("CLAWDY_OLD_AX").is_none() && all_apps().is_some()
}

/// Asks macOS for the permission: that puts Clawdy into the settings (§1.2).
fn ask() {
    let key: &CFString = unsafe { kAXTrustedCheckOptionPrompt };
    let yes = CFBoolean::new(true);
    let options = CFDictionary::from_slices(&[key], &[yes]);
    unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) };
}

/// An app did not answer in time (`TIMEOUT_S`; busy, napping, just woken): nothing is known of
/// it now, and what was read before still holds. Not the same as an app that has no such thing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Silent;

/// An attribute's value (None: the element has none), or `Silent`.
fn read(e: &AXUIElement, name: &str) -> Result<Option<CFRetained<CFType>>, Silent> {
    let name = CFString::from_str(name);
    let mut out: *const CFType = std::ptr::null();
    let asked = std::time::Instant::now();
    let err = unsafe { e.copy_attribute_value(&name, NonNull::from(&mut out)) };
    // "cannot complete" at once is a process that takes no such questions at all (widgets,
    // helpers: a third of the processes on the M1); after the wait it is an app that was busy
    if err == AXError::CannotComplete && asked.elapsed().as_secs_f32() >= TIMEOUT_S / 2.0 {
        return Err(Silent);
    }
    if err != AXError::Success || out.is_null() {
        return Ok(None);
    }
    // Copy rule: we own the value.
    Ok(Some(unsafe {
        CFRetained::from_raw(NonNull::new_unchecked(out.cast_mut()))
    }))
}

pub(crate) fn attr(e: &AXUIElement, name: &str) -> Option<CFRetained<CFType>> {
    read(e, name).ok().flatten()
}

fn value<T: Default>(v: &CFType, kind: AXValueType) -> Option<T> {
    let v = v.downcast_ref::<AXValue>()?;
    let mut out = T::default();
    let ok = unsafe { v.value(kind, NonNull::from(&mut out).cast::<c_void>()) };
    ok.then_some(out)
}

/// An element's frame: x, y (from the top of the main display), width, height. One call to the
/// app (`AXFrame`) where it answers that, else two.
fn ask_frame(e: &AXUIElement) -> Result<Option<(f64, f64, f64, f64)>, Silent> {
    if let Some(r) = read(e, "AXFrame")?.and_then(|v| value::<CGRect>(&v, AXValueType::CGRect)) {
        return Ok(Some((r.origin.x, r.origin.y, r.size.width, r.size.height)));
    }
    let (Some(pos), Some(size)) = (read(e, "AXPosition")?, read(e, "AXSize")?) else {
        return Ok(None);
    };
    let pos: Option<CGPoint> = value(&pos, AXValueType::CGPoint);
    let size: Option<CGSize> = value(&size, AXValueType::CGSize);
    Ok(pos.zip(size).map(|(p, s)| (p.x, p.y, s.width, s.height)))
}

fn frame(e: &AXUIElement) -> Option<(f64, f64, f64, f64)> {
    ask_frame(e).ok().flatten()
}

/// The children of an app's menu bar (`AXMenuBar` or `AXExtrasMenuBar`) as (left edge, width):
/// none when it has no such bar.
fn bar_items(pid: i32, bar: &str) -> Result<Vec<(f64, f64)>, Silent> {
    let app = unsafe { AXUIElement::new_application(pid) };
    unsafe { app.set_messaging_timeout(TIMEOUT_S) };
    let Some(bar) = read(&app, bar)? else {
        return Ok(Vec::new());
    };
    let Some(bar) = bar.downcast_ref::<AXUIElement>() else {
        return Ok(Vec::new());
    };
    let Some(kids) = read(bar, "AXChildren")? else {
        return Ok(Vec::new());
    };
    let Some(kids) = kids.downcast_ref::<CFArray>() else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for i in 0..kids.len() {
        // a borrowed element of the array (Get rule), valid while `kids` lives
        let item = unsafe { kids.value_at_index(i as _) }.cast::<CFType>();
        let Some(item) = (unsafe { item.as_ref() }).and_then(|i| i.downcast_ref::<AXUIElement>())
        else {
            continue;
        };
        if let Some(f) = ask_frame(item)? {
            out.push((f.0, f.2));
        }
    }
    Ok(out)
}

/// The menu bar item that macOS shows while a Focus (Do Not Disturb, Work, Sleep…) is on.
const FOCUS_ITEM: &str = "com.apple.menuextra.focusmode";

/// Whether the process that owns the system's status items (`MenuBarAgent` on macOS 27, Control
/// Centre before it) shows the Focus item now. With the system's default, "show when active",
/// the item is there only while a Focus is on (checked on the M1, macOS 27.3: it comes 0.3–0.4 s
/// after Do Not Disturb is switched on, and stays about 6 s after it is switched off). It lies
/// one level under the bar's own children. Nothing else tells an app that a Focus is on
/// without a permission of its own (docs/macos.md §1.2).
pub fn shows_focus(pid: i32) -> Result<bool, Silent> {
    let app = unsafe { AXUIElement::new_application(pid) };
    unsafe { app.set_messaging_timeout(TIMEOUT_S) };
    let Some(bar) = read(&app, "AXExtrasMenuBar")? else {
        return Ok(false);
    };
    let Some(bar) = bar.downcast_ref::<AXUIElement>() else {
        return Ok(false);
    };
    focus_under(bar, 2)
}

/// The Focus item among an element's children, `depth` levels down.
fn focus_under(e: &AXUIElement, depth: u32) -> Result<bool, Silent> {
    let Some(kids) = read(e, "AXChildren")? else {
        return Ok(false);
    };
    let Some(kids) = kids.downcast_ref::<CFArray>() else {
        return Ok(false);
    };
    for kid in (0..kids.len()).filter_map(|i| element(kids, i)) {
        let id = read(&kid, "AXIdentifier")?;
        if id
            .as_deref()
            .and_then(|v| v.downcast_ref::<CFString>())
            .is_some_and(|s| s.to_string() == FOCUS_ITEM)
        {
            return Ok(true);
        }
        if depth > 1 && focus_under(&kid, depth - 1)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The right edge of an app's menus (Apple menu included), when it has any.
pub fn menus_right(pid: i32) -> Result<Option<f64>, Silent> {
    Ok(bar_items(pid, "AXMenuBar")?
        .into_iter()
        .map(|(x, w)| x + w)
        .reduce(f64::max))
}

/// An app's status items as (left edge, width).
pub fn status_items(pid: i32) -> Result<Vec<(f64, f64)>, Silent> {
    bar_items(pid, "AXExtrasMenuBar")
}

pub(crate) fn element(a: &CFArray, i: usize) -> Option<CFRetained<AXUIElement>> {
    let item = unsafe { a.value_at_index(i as _) }.cast::<CFType>();
    let item: &AXUIElement = unsafe { item.as_ref()? }.downcast_ref()?;
    Some(item.retain())
}

pub(crate) fn text(e: &AXUIElement, a: &str) -> Option<String> {
    Some(attr(e, a)?.downcast_ref::<CFString>()?.to_string())
}

/// The Dock process's `AXList`: every icon, the separators and the Trash.
fn dock_list(pid: i32) -> Option<CFRetained<AXUIElement>> {
    let app = unsafe { AXUIElement::new_application(pid) };
    unsafe { app.set_messaging_timeout(TIMEOUT_S) };
    let kids = attr(&app, "AXChildren")?;
    let kids = kids.downcast_ref::<CFArray>()?;
    (0..kids.len())
        .filter_map(|i| element(kids, i))
        // the timeout is each element's own; the default is seconds
        .inspect(|e| unsafe {
            e.set_messaging_timeout(TIMEOUT_S);
        })
        .find(|e| text(e, "AXRole").as_deref() == Some("AXList"))
}

/// The Dock's tiles and separators. Counts, not frames: magnification and the Dock's grow
/// animation change the frames, never the counts; `placement::dock_length` turns them into the
/// length at rest (exact on the M1).
pub fn dock_counts(pid: i32) -> Option<(usize, usize)> {
    let list = dock_list(pid)?;
    let items = attr(&list, "AXChildren")?;
    let items = items.downcast_ref::<CFArray>()?;
    let separators = (0..items.len())
        .filter_map(|i| element(items, i))
        .filter(|e| text(e, "AXSubrole").as_deref() == Some("AXSeparatorDockItem"))
        .count();
    Some((items.len() - separators, separators))
}

/// The Dock's icon list frame now (x, y from the top of the main display, width, height): grows
/// while the mouse magnifies it. Under 1 ms on the M1.
pub fn dock_frame(pid: i32) -> Option<(f64, f64, f64, f64)> {
    frame(&*dock_list(pid)?)
}

/// The Dock at rest: its list frame and one app tile's width and height (icon + 2 pt along the
/// Dock: macOS shrinks the icons when the Dock would not fit the display, so the tile size setting
/// is not enough).
#[allow(clippy::type_complexity)]
pub fn dock_rest(pid: i32) -> Option<((f64, f64, f64, f64), (f64, f64))> {
    let list = dock_list(pid)?;
    let items = attr(&list, "AXChildren")?;
    let items = items.downcast_ref::<CFArray>()?;
    let first = element(items, 0)?;
    unsafe { first.set_messaging_timeout(TIMEOUT_S) };
    let tile = frame(&first)?;
    Some((frame(&list)?, (tile.2, tile.3)))
}

/// Asks for the permission, then opens its page in Privacy & Security (on macOS 27.3 asking alone
/// shows nothing).
pub fn open_settings() {
    ask();
    let url = "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";
    let _ = std::process::Command::new("/usr/bin/open")
        .arg(url)
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `AXFrame` must say what `AXPosition` and `AXSize` say, for the elements read here.
    /// Needs Accessibility: `cargo test -- --ignored ax_frame` from a terminal that has it.
    #[test]
    #[ignore]
    fn ax_frame_is_position_and_size() {
        assert!(trusted(), "this terminal has no Accessibility permission");
        let two_calls = |e: &AXUIElement| {
            let pos: CGPoint = value(&*attr(e, "AXPosition")?, AXValueType::CGPoint)?;
            let size: CGSize = value(&*attr(e, "AXSize")?, AXValueType::CGSize)?;
            Some((pos.x, pos.y, size.width, size.height))
        };
        let out = std::process::Command::new("/usr/bin/pgrep")
            .args(["-x", "Dock|ControlCenter|SystemUIServer|Finder"])
            .output()
            .expect("pgrep");
        let pids: Vec<i32> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| l.trim().parse().ok())
            .collect();
        let mut compared = 0;
        for pid in pids {
            let app = unsafe { AXUIElement::new_application(pid) };
            let mut elements = Vec::new();
            for bar in ["AXMenuBar", "AXExtrasMenuBar", "AXChildren"] {
                let Some(v) = attr(&app, bar) else { continue };
                let kids = match v.downcast_ref::<AXUIElement>() {
                    Some(b) => attr(b, "AXChildren"),
                    None => Some(v),
                };
                let Some(kids) = kids else { continue };
                let Some(kids) = kids.downcast_ref::<CFArray>() else {
                    continue;
                };
                elements.extend((0..kids.len()).filter_map(|i| element(kids, i)));
            }
            for e in elements {
                if let Some(two) = two_calls(&e) {
                    assert_eq!(frame(&e), Some(two), "pid {pid}");
                    compared += 1;
                }
            }
        }
        assert!(compared > 5, "only {compared} elements compared");
        println!("{compared} elements: AXFrame = AXPosition + AXSize");
    }
}
