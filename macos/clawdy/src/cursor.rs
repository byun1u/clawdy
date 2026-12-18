//! The hand cursor over the pet, the bubble, the list and the menu, as on Windows (`IDC_HAND`).
//! Clawdy never becomes the active app, so cursor rects do not apply: a tracking area that is
//! active always sets the cursor when the mouse enters or moves in the window, and the arrow when
//! it leaves. Over the pet only its drawn pixels count.
//!
//! An app in the background may not set the cursor unless its WindowServer connection allows it
//! (`SetsCursorInBackground`, what every app that shows a cursor over its panels uses). That call
//! is not public API: it is looked up at run time, and without it the cursor stays the arrow.

use std::ffi::{CStr, c_void};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSCursor, NSEvent, NSTrackingArea, NSTrackingAreaOptions, NSView};
use objc2_core_foundation::{CFBoolean, CFString};
use objc2_foundation::{NSObject, NSPoint, NSRect};

/// Ivars: over the pet only its drawn pixels show the hand.
pub struct Ivars {
    test: Option<fn(NSPoint) -> bool>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ClawdyHandCursor"]
    #[ivars = Ivars]
    struct Hand;

    impl Hand {
        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _e: &NSEvent) {
            self.update();
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, _e: &NSEvent) {
            self.update();
        }

        #[unsafe(method(cursorUpdate:))]
        fn cursor_update(&self, _e: &NSEvent) {
            self.update();
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _e: &NSEvent) {
            NSCursor::arrowCursor().set();
        }
    }
);

impl Hand {
    fn update(&self) {
        let p = NSEvent::mouseLocation();
        if self.ivars().test.is_none_or(|t| t(p)) {
            NSCursor::pointingHandCursor().set();
        } else {
            NSCursor::arrowCursor().set();
        }
    }
}

/// Lets this app set the cursor while another app is active (once, at the start).
pub fn allow_in_background() {
    type DefaultConnection = unsafe extern "C" fn() -> i32;
    type SetProperty = unsafe extern "C" fn(i32, i32, *const c_void, *const c_void) -> i32;
    let find = |name: &CStr| unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    let (conn, set) = (
        find(c"_CGSDefaultConnection"),
        find(c"CGSSetConnectionProperty"),
    );
    if conn.is_null() || set.is_null() {
        return;
    }
    let conn: DefaultConnection = unsafe { std::mem::transmute(conn) };
    let set: SetProperty = unsafe { std::mem::transmute(set) };
    let key = CFString::from_static_str("SetsCursorInBackground");
    let yes = CFBoolean::new(true);
    unsafe {
        let c = conn();
        set(
            c,
            c,
            (&*key as *const CFString).cast(),
            (yes as *const CFBoolean).cast(),
        );
    }
}

/// What keeps a view's hand cursor working (the tracking area does not own its owner).
pub struct HandCursor {
    _owner: Retained<Hand>,
    _area: Retained<NSTrackingArea>,
}

/// The hand over the whole of `view`, or, with `test`, only where it says yes (screen points).
pub fn hand(mtm: MainThreadMarker, view: &NSView, test: Option<fn(NSPoint) -> bool>) -> HandCursor {
    let owner = mtm.alloc::<Hand>().set_ivars(Ivars { test });
    let owner: Retained<Hand> = unsafe { msg_send![super(owner), init] };
    let options = NSTrackingAreaOptions::MouseEnteredAndExited
        | NSTrackingAreaOptions::MouseMoved
        | NSTrackingAreaOptions::CursorUpdate
        | NSTrackingAreaOptions::ActiveAlways
        | NSTrackingAreaOptions::InVisibleRect;
    let area = unsafe {
        NSTrackingArea::initWithRect_options_owner_userInfo(
            mtm.alloc::<NSTrackingArea>(),
            NSRect::ZERO,
            options,
            Some(&*(&*owner as *const Hand as *const AnyObject)),
            None,
        )
    };
    view.addTrackingArea(&area);
    HandCursor {
        _owner: owner,
        _area: area,
    }
}
