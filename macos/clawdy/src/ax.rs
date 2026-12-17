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

pub fn trusted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

/// Shows the system's Accessibility prompt (once; the menu has an item to ask again, §1.2).
pub fn ask() -> bool {
    let key: &CFString = unsafe { kAXTrustedCheckOptionPrompt };
    let yes = CFBoolean::new(true);
    let options = CFDictionary::from_slices(&[key], &[yes]);
    unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) }
}

fn attr(e: &AXUIElement, name: &str) -> Option<CFRetained<CFType>> {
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

/// An element's left edge and width.
fn span(e: &AXUIElement) -> Option<(f64, f64)> {
    let pos: CGPoint = value(&*attr(e, "AXPosition")?, AXValueType::CGPoint)?;
    let size: CGSize = value(&*attr(e, "AXSize")?, AXValueType::CGSize)?;
    Some((pos.x, size.width))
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

/// The Dock's tiles and separators, counted from its `AXList` (the Dock process). Counts, not
/// frames: magnification and the Dock's grow animation change the frames, never the counts;
/// `placement::dock_length` turns them into the length (exact on the M1).
pub fn dock_counts(pid: i32) -> Option<(usize, usize)> {
    let app = unsafe { AXUIElement::new_application(pid) };
    unsafe { app.set_messaging_timeout(TIMEOUT_S) };
    let kids = attr(&app, "AXChildren")?;
    let kids = kids.downcast_ref::<CFArray>()?;
    let element = |a: &CFArray, i: usize| -> Option<CFRetained<AXUIElement>> {
        let item = unsafe { a.value_at_index(i as _) }.cast::<CFType>();
        let item: &AXUIElement = unsafe { item.as_ref()? }.downcast_ref()?;
        Some(item.retain())
    };
    let text = |e: &AXUIElement, a: &str| -> Option<String> {
        Some(attr(e, a)?.downcast_ref::<CFString>()?.to_string())
    };
    let list = (0..kids.len())
        .filter_map(|i| element(kids, i))
        .find(|e| text(e, "AXRole").as_deref() == Some("AXList"))?;
    let items = attr(&list, "AXChildren")?;
    let items = items.downcast_ref::<CFArray>()?;
    let separators = (0..items.len())
        .filter_map(|i| element(items, i))
        .filter(|e| text(e, "AXSubrole").as_deref() == Some("AXSeparatorDockItem"))
        .count();
    Some((items.len() - separators, separators))
}
