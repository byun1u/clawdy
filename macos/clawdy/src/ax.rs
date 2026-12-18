//! Accessibility readings (docs/macos.md §1.2, needs the user's permission): the right edge of
//! the frontmost app's menus (`AXMenuBar`) and every app's status items (`AXExtrasMenuBar`).
//! On macOS 27 these are the only way to see other apps' status items (step 0b rule 6).
//!
//! Each call may wait on another app, so they run off the main thread, with a short messaging
//! timeout; a full scan of every app took ~3 s on the M1, so it runs rarely and in the
//! background, and a launched app is read on its own.
//!
//! Only x matters here, and x is the same in AX (top-left origin) and AppKit coordinates.

use std::ffi::c_void;
use std::ptr::NonNull;

use objc2_application_services::{
    AXError, AXIsProcessTrusted, AXIsProcessTrustedWithOptions, AXUIElement, AXValue, AXValueType,
    kAXTrustedCheckOptionPrompt,
};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFDictionary, CFRetained, CFString, CFType, CGPoint, CGSize, Type,
};

/// How long one AX call may wait for an app that does not answer.
const TIMEOUT_S: f32 = 0.05;

/// `CLAWDY_NO_AX=1` makes the app behave as without the permission (testing those paths from a
/// terminal that has it).
pub fn trusted() -> bool {
    std::env::var_os("CLAWDY_NO_AX").is_none() && unsafe { AXIsProcessTrusted() }
}

/// Shows the system's Accessibility prompt (once; the menu has an item to ask again, §1.2).
pub fn ask() -> bool {
    let key: &CFString = unsafe { kAXTrustedCheckOptionPrompt };
    let yes = CFBoolean::new(true);
    let options = CFDictionary::from_slices(&[key], &[yes]);
    unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) }
}

pub(crate) fn attr(e: &AXUIElement, name: &str) -> Option<CFRetained<CFType>> {
    let name = CFString::from_str(name);
    let mut out: *const CFType = std::ptr::null();
    let err = unsafe { e.copy_attribute_value(&name, NonNull::from(&mut out)) };
    if err != AXError::Success || out.is_null() {
        return None;
    }
    // Copy rule: we own the value.
    Some(unsafe { CFRetained::from_raw(NonNull::new_unchecked(out.cast_mut())) })
}

fn value<T: Default>(v: &CFType, kind: AXValueType) -> Option<T> {
    let v = v.downcast_ref::<AXValue>()?;
    let mut out = T::default();
    let ok = unsafe { v.value(kind, NonNull::from(&mut out).cast::<c_void>()) };
    ok.then_some(out)
}

/// An element's frame: x, y (from the top of the main display), width, height.
fn frame(e: &AXUIElement) -> Option<(f64, f64, f64, f64)> {
    let pos: CGPoint = value(&*attr(e, "AXPosition")?, AXValueType::CGPoint)?;
    let size: CGSize = value(&*attr(e, "AXSize")?, AXValueType::CGSize)?;
    Some((pos.x, pos.y, size.width, size.height))
}

/// An element's left edge and width.
fn span(e: &AXUIElement) -> Option<(f64, f64)> {
    frame(e).map(|f| (f.0, f.2))
}

/// The children of an app's menu bar (`AXMenuBar` or `AXExtrasMenuBar`).
fn bar_items(pid: i32, bar: &str) -> Vec<(f64, f64)> {
    let app = unsafe { AXUIElement::new_application(pid) };
    unsafe { app.set_messaging_timeout(TIMEOUT_S) };
    let Some(bar) = attr(&app, bar) else {
        return Vec::new();
    };
    let Some(bar) = bar.downcast_ref::<AXUIElement>() else {
        return Vec::new();
    };
    let Some(kids) = attr(bar, "AXChildren") else {
        return Vec::new();
    };
    let Some(kids) = kids.downcast_ref::<CFArray>() else {
        return Vec::new();
    };
    (0..kids.len())
        .filter_map(|i| {
            // a borrowed element of the array (Get rule), valid while `kids` lives
            let item = unsafe { kids.value_at_index(i as _) }.cast::<CFType>();
            let item: &CFType = unsafe { item.as_ref()? };
            span(item.downcast_ref::<AXUIElement>()?)
        })
        .collect()
}

/// The right edge of an app's menus (Apple menu included), when it has any.
pub fn menus_right(pid: i32) -> Option<f64> {
    bar_items(pid, "AXMenuBar")
        .into_iter()
        .map(|(x, w)| x + w)
        .reduce(f64::max)
}

/// An app's status items as (left edge, width).
pub fn status_items(pid: i32) -> Vec<(f64, f64)> {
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
    let tile = frame(&first)?;
    Some((frame(&list)?, (tile.2, tile.3)))
}

/// Lists Clawdy in Privacy & Security → Accessibility and opens that pane (the system's own
/// prompt did not show on macOS 27.3).
pub fn open_settings() {
    ask();
    let url = "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";
    let _ = std::process::Command::new("/usr/bin/open")
        .arg(url)
        .status();
}
