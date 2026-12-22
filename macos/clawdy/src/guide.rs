//! What Accessibility is for and how to allow it (docs/macos.md §1.2): a window shown at every start
//! until the permission is there (not from a copy that cannot stay, `hooks::not_installed`), and from
//! the menu. It stays above System Settings and closes by
//! itself once the permission is there. The steps are those of the system it runs on:
//!
//! - macOS 27.3 and newer: an app that asks gets no window from the system, only a line under
//!   "Recently Requested" in the menu of the "+" in "System & App Protection Override" ("Open
//!   Settings" asks first for that).
//! - Before: asking puts the app into the Accessibility list, with a switch.
//!
//! The app's icon can be dragged into the settings when Clawdy is missing there (on 27.3 into the
//! file window of "Choose App…": the list itself takes no drops).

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

const WIDTH: f64 = 440.0;
const MARGIN: f64 = 20.0;
const ICON: f64 = 72.0;
/// The steps' text starts here, after their numbers.
const STEP_X: f64 = MARGIN + 20.0;

define_class!(
    /// The app's icon: dragging it drags the app's file. Also the target of the two buttons.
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

        /// "Not now": until the next start.
        #[unsafe(method(later:))]
        fn later(&self, _sender: Option<&AnyObject>) {
            if let Some(w) = self.window() {
                w.orderOut(None);
            }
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
    let text = |s: &str, size: f64, muted: bool, x: f64| {
        let l = NSTextField::wrappingLabelWithString(&NSString::from_str(s), mtm);
        l.setSelectable(false);
        l.setFont(Some(&NSFont::systemFontOfSize(size)));
        if muted {
            l.setTextColor(Some(&NSColor::secondaryLabelColor()));
        }
        let w = WIDTH - x - MARGIN;
        let h = l.sizeThatFits(NSSize::new(w, 1000.0)).height.ceil();
        (l, x, w, h)
    };
    let label = |key: &str, size: f64, muted: bool, x: f64| text(&t.t(key), size, muted, x);
    let icon: Retained<DragIcon> =
        unsafe { msg_send![DragIcon::alloc(mtm), initWithFrame: rect(0.0, 0.0, ICON, ICON)] };
    let path = NSBundle::mainBundle().bundlePath();
    icon.setImage(Some(&NSWorkspace::sharedWorkspace().iconForFile(&path)));
    icon.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
    icon.setToolTip(Some(&NSString::from_str(&t.t("guide.drag"))));
    let push = |key: &str, action| {
        let b = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(&t.t(key)),
                Some(&icon),
                Some(action),
                mtm,
            )
        };
        b.setBezelStyle(NSBezelStyle::Push);
        b.sizeToFit();
        b
    };
    let button = push("ax.open", sel!(openSettings:));
    button.setKeyEquivalent(&NSString::from_str("\r"));
    let later = push("ax.later", sel!(later:));
    let button_size = button.frame().size;

    // from the bottom up (AppKit's y)
    let view = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, WIDTH, 100.0));
    let mut y = MARGIN;
    button.setFrameOrigin(NSPoint::new(WIDTH - MARGIN - button_size.width, y));
    view.addSubview(&button);
    later.setFrameOrigin(NSPoint::new(
        WIDTH - MARGIN - button_size.width - 8.0 - later.frame().size.width,
        y,
    ));
    view.addSubview(&later);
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
    // a number or a bullet, the text beside it
    let marked = |mark: &str, item: (Retained<NSTextField>, f64, f64, f64), y: &mut f64, gap| {
        let l = NSTextField::labelWithString(&NSString::from_str(mark), mtm);
        l.setFont(Some(&NSFont::systemFontOfSize(13.0)));
        l.setFrame(rect(MARGIN, *y, STEP_X - MARGIN, item.3));
        view.addSubview(&l);
        put(item, y, gap);
    };
    let steps: &[&str] = if ax::by_hand() {
        &["guide.step1", "guide.step2", "guide.step3", "guide.step4"]
    } else {
        &["guide.old1", "guide.old2", "guide.old3"]
    };
    for (i, key) in steps.iter().enumerate().rev() {
        let n = i + 1;
        let step = label(key, 13.0, false, STEP_X);
        marked(
            &format!("{n}."),
            step,
            &mut y,
            if n == 1 { 8.0 } else { 6.0 },
        );
    }
    let heading = |key: &str| {
        let l = label(key, 13.0, false, MARGIN);
        l.0.setFont(Some(&NSFont::boldSystemFontOfSize(13.0)));
        l
    };
    put(heading("guide.how"), &mut y, 16.0);
    let uses = t.t("guide.uses");
    let uses: Vec<&str> = uses.lines().collect();
    for (i, line) in uses.iter().enumerate().rev() {
        let gap = if i == 0 { 6.0 } else { 3.0 };
        marked("•", text(line, 13.0, false, STEP_X), &mut y, gap);
    }
    put(heading("guide.why"), &mut y, MARGIN);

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
