//! `--debug-layout`: a click-through overlay on every display that outlines what the app reads
//! (docs/macos.md step 0b rule 11), so one screenshot shows what went wrong:
//! red = display frame, green = visible frame, blue = menu bar strip, yellow = notch,
//! magenta = Dock strip, cyan = WindowServer windows (menu bar, Dock, status items).
//! Quit with Ctrl+C in the terminal.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSWindow, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::{CALayer, CATextLayer};

use crate::screens::{self, Rect};

/// Above the menu bar, the Dock and every app window.
const LEVEL: isize = 1000;

pub fn show(mtm: MainThreadMarker) -> Vec<Retained<NSWindow>> {
    let report = screens::report(mtm);
    let wins = screens::system_windows(mtm);
    let mut out = Vec::new();
    for s in screens::screens(mtm) {
        let f = s.frame;
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                mtm.alloc(),
                NSRect::new(NSPoint::new(f.x, f.y), NSSize::new(f.w, f.h)),
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setHasShadow(false);
        window.setIgnoresMouseEvents(true);
        window.setLevel(LEVEL);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        let view = window.contentView().expect("content view");
        view.setWantsLayer(true);
        let root = view.layer().expect("layer");
        // to this display's local points
        let local =
            |r: Rect| CGRect::new(CGPoint::new(r.x - f.x, r.y - f.y), CGSize::new(r.w, r.h));
        let outline = |r: Rect, c: (f64, f64, f64), width: f64| {
            let l = CALayer::new();
            l.setFrame(local(r));
            let color = NSColor::colorWithSRGBRed_green_blue_alpha(c.0, c.1, c.2, 1.0);
            l.setBorderColor(Some(&color.CGColor()));
            l.setBorderWidth(width);
            root.addSublayer(&l);
        };
        outline(s.frame, (1.0, 0.2, 0.2), 4.0);
        outline(s.visible, (0.2, 0.9, 0.3), 2.0);
        outline(
            Rect {
                x: f.x,
                y: f.max_y() - s.menu_bar_h,
                w: f.w,
                h: s.menu_bar_h,
            },
            (0.25, 0.5, 1.0),
            2.0,
        );
        if let Some(n) = s.notch {
            outline(n, (1.0, 0.85, 0.1), 2.0);
        }
        if let Some((edge, t)) = s.dock {
            let r = match edge {
                screens::DockEdge::Bottom => Rect {
                    x: f.x,
                    y: f.y,
                    w: f.w,
                    h: t,
                },
                screens::DockEdge::Left => Rect {
                    x: f.x,
                    y: f.y,
                    w: t,
                    h: f.h,
                },
                screens::DockEdge::Right => Rect {
                    x: f.max_x() - t,
                    y: f.y,
                    w: t,
                    h: f.h,
                },
            };
            outline(r, (0.9, 0.2, 0.9), 2.0);
        }
        for w in &wins {
            outline(w.bounds, (0.1, 0.9, 0.9), 1.0);
        }
        // the report in the middle of the display
        let text = CATextLayer::new();
        unsafe { text.setString(Some(&NSString::from_str(&report))) };
        text.setFontSize(11.0);
        text.setContentsScale(s.scale);
        let fg = NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 1.0);
        let bg = NSColor::colorWithSRGBRed_green_blue_alpha(0.0, 0.0, 0.0, 0.75);
        text.setForegroundColor(Some(&fg.CGColor()));
        text.setBackgroundColor(Some(&bg.CGColor()));
        let (tw, th) = (620.0_f64.min(f.w - 40.0), 420.0_f64.min(f.h - 120.0));
        text.setFrame(CGRect::new(
            CGPoint::new((f.w - tw) / 2.0, (f.h - th) / 2.0),
            CGSize::new(tw, th),
        ));
        root.addSublayer(&text);
        window.orderFrontRegardless();
        out.push(window);
    }
    out
}
