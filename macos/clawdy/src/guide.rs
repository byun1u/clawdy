//! How to allow Accessibility on macOS 27.3 and newer (docs/macos.md §1.2). There an app that asks
//! gets no window from the system, only a line under "Recently Requested" in the menu of the "+" in
//! "System & App Protection Override" ("Open Settings" asks first for that): the user adds it. This window, opened from the menu only, shows the steps and the app's
//! icon, which can be dragged into the file window that "+" opens (the list itself takes no
//! drops). It stays above System Settings and closes by itself once the permission is there.

use std::cell::RefCell;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSBezelStyle, NSButton, NSColor, NSDragOperation,
    NSDraggingContext, NSDraggingItem, NSDraggingSession, NSDraggingSource, NSEvent,
    NSFloatingWindowLevel, NSFont, NSImageScaling, NSImageView, NSPanel, NSPasteboardWriting,
    NSScreen, NSTextField, NSView, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{
    NSArray, NSBundle, NSObjectProtocol, NSPoint, NSRect, NSRunLoop, NSRunLoopCommonModes, NSSize,
    NSString, NSTimer, NSURL,
};

use clawdy_core::i18n::I18n;

use crate::ax;

const WIDTH: f64 = 380.0;
const MARGIN: f64 = 20.0;
const ICON: f64 = 72.0;
/// The steps' text starts here, after their numbers.
const STEP_X: f64 = MARGIN + 20.0;

define_class!(
    /// The app's icon: dragging it drags the app's file.
    #[unsafe(super(NSImageView))]
    #[thread_kind = MainThreadOnly]
    #[name = "ClawdyDragIcon"]
    struct DragIcon;

    unsafe impl NSObjectProtocol for DragIcon {}

    impl DragIcon {
        /// Drags at once: System Settings is in front, not Clawdy.
        #[unsafe(method(acceptsFirstMouse:))]
        fn first_mouse(&self, _e: Option<&NSEvent>) -> bool {
            true
        }

        /// Taken here, or the image view keeps the drag to itself.
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _e: &NSEvent) {}

        #[unsafe(method(mouseDragged:))]
        fn dragged(&self, e: &NSEvent) {
            let url = NSURL::fileURLWithPath(&NSBundle::mainBundle().bundlePath());
            let writer: &ProtocolObject<dyn NSPasteboardWriting> = ProtocolObject::from_ref(&*url);
            let item = NSDraggingItem::initWithPasteboardWriter(NSDraggingItem::alloc(), writer);
            let image = self.image();
            let contents: Option<&AnyObject> = image.as_deref().map(|i| i as &AnyObject);
            unsafe { item.setDraggingFrame_contents(self.bounds(), contents) };
            self.beginDraggingSessionWithItems_event_source(
                &NSArray::from_retained_slice(&[item]),
                e,
                ProtocolObject::from_ref(self),
            );
        }

        /// "Open Settings".
        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _sender: Option<&AnyObject>) {
            std::thread::spawn(ax::open_settings);
        }
    }

    unsafe impl NSDraggingSource for DragIcon {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn mask(&self, _s: &NSDraggingSession, _c: NSDraggingContext) -> NSDragOperation {
            // never a move: the file must stay where it is
            NSDragOperation::Copy | NSDragOperation::Link | NSDragOperation::Generic
        }
    }
);

thread_local! {
    /// The window, while it is open (one at a time).
    static OPEN: RefCell<Option<Retained<NSPanel>>> = const { RefCell::new(None) };
}

/// Shows the window (brings it forward when it is open). `granted` runs once the permission is
/// there.
pub fn show(mtm: MainThreadMarker, t: &I18n, granted: impl Fn() + 'static) {
    let open = OPEN.with(|o| o.borrow().clone());
    if let Some(panel) = open {
        front(mtm, &panel);
        return;
    }
    let panel = build(mtm, t);
    front(mtm, &panel);
    OPEN.with(|o| *o.borrow_mut() = Some(panel.clone()));
    let block = RcBlock::new(move |timer: NonNull<NSTimer>| {
        let trusted = ax::trusted();
        if !trusted && panel.isVisible() {
            return;
        }
        unsafe { timer.as_ref() }.invalidate();
        panel.orderOut(None);
        OPEN.with(|o| *o.borrow_mut() = None);
        if trusted {
            granted();
        }
    });
    let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(1.0, true, &block) };
    unsafe { NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes) };
}

fn front(mtm: MainThreadMarker, panel: &NSPanel) {
    NSApplication::sharedApplication(mtm).activate();
    panel.makeKeyAndOrderFront(None);
}

fn build(mtm: MainThreadMarker, t: &I18n) -> Retained<NSPanel> {
    let label = |key: &str, size: f64, muted: bool, x: f64| {
        let l = NSTextField::wrappingLabelWithString(&NSString::from_str(&t.t(key)), mtm);
        l.setSelectable(false);
        l.setFont(Some(&NSFont::systemFontOfSize(size)));
        if muted {
            l.setTextColor(Some(&NSColor::secondaryLabelColor()));
        }
        let w = WIDTH - x - MARGIN;
        let h = l.sizeThatFits(NSSize::new(w, 1000.0)).height.ceil();
        (l, x, w, h)
    };
    let icon: Retained<DragIcon> =
        unsafe { msg_send![DragIcon::alloc(mtm), initWithFrame: rect(0.0, 0.0, ICON, ICON)] };
    let path = NSBundle::mainBundle().bundlePath();
    icon.setImage(Some(&NSWorkspace::sharedWorkspace().iconForFile(&path)));
    icon.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
    icon.setToolTip(Some(&NSString::from_str(&t.t("guide.drag"))));
    let button = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str(&t.t("ax.open")),
            Some(&icon),
            Some(sel!(openSettings:)),
            mtm,
        )
    };
    button.setBezelStyle(NSBezelStyle::Push);
    button.setKeyEquivalent(&NSString::from_str("\r"));
    button.sizeToFit();
    let button_size = button.frame().size;

    // from the bottom up (AppKit's y)
    let view = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, WIDTH, 100.0));
    let mut y = MARGIN;
    button.setFrameOrigin(NSPoint::new(WIDTH - MARGIN - button_size.width, y));
    view.addSubview(&button);
    y += button_size.height + 14.0;
    let put = |(l, x, w, h): (Retained<NSTextField>, f64, f64, f64), y: &mut f64, gap: f64| {
        l.setFrame(rect(x, *y, w, h));
        view.addSubview(&l);
        *y += h + gap;
    };
    put(label("guide.note", 11.0, true, MARGIN), &mut y, 14.0);
    icon.setFrameOrigin(NSPoint::new((WIDTH - ICON) / 2.0, y));
    view.addSubview(&icon);
    y += ICON + 12.0;
    for (n, key) in [
        (4, "guide.step4"),
        (3, "guide.step3"),
        (2, "guide.step2"),
        (1, "guide.step1"),
    ] {
        let number = NSTextField::labelWithString(&NSString::from_str(&format!("{n}.")), mtm);
        number.setFont(Some(&NSFont::systemFontOfSize(13.0)));
        let step = label(key, 13.0, false, STEP_X);
        number.setFrame(rect(MARGIN, y, STEP_X - MARGIN, step.3));
        view.addSubview(&number);
        put(step, &mut y, if n == 1 { 14.0 } else { 8.0 });
    }
    put(label("guide.why", 13.0, false, MARGIN), &mut y, MARGIN);

    let size = NSSize::new(WIDTH, y);
    view.setFrameSize(size);
    let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
        NSPanel::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), size),
        NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
        NSBackingStoreType::Buffered,
        false,
    );
    unsafe { panel.setReleasedWhenClosed(false) };
    panel.setTitle(&NSString::from_str(&t.t("guide.title")));
    panel.setLevel(NSFloatingWindowLevel);
    panel.setHidesOnDeactivate(false);
    panel.setContentView(Some(&view));
    // at the right edge, off System Settings, which opens in the middle
    if let Some(s) = NSScreen::mainScreen(mtm) {
        let v = s.visibleFrame();
        panel.setFrameTopLeftPoint(NSPoint::new(
            v.origin.x + v.size.width - WIDTH - MARGIN,
            v.origin.y + v.size.height - MARGIN,
        ));
    }
    panel
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}
