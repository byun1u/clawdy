//! The speech bubble next to the pet (PROTOCOL §5.3, docs/macos.md §1): a small click-through
//! panel with a rounded body and a tail pointing at the pet, away from its bar: below the menu
//! bar, above a bottom Dock, beside a side Dock. System light/dark colours, the same sizes as the
//! Windows bubble (13 pt semibold, padding 12 × 7, tail 6, radius 7). Shown for 8 s by the app.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSColor, NSFont, NSFontWeightSemibold, NSPanel, NSScreen,
    NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_core_foundation::{CFType, CGFloat, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGMutablePath, CGPath};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::{CAShapeLayer, CATextLayer, kCAAlignmentCenter};

const FONT: CGFloat = 13.0;
const PAD_X: CGFloat = 12.0;
const PAD_Y: CGFloat = 7.0;
const TAIL: CGFloat = 6.0;
const RADIUS: CGFloat = 7.0;
/// Above apps and the menu bar (NSPopUpMenuWindowLevel).
const LEVEL: isize = 101;

/// Which way the bubble lies from the pet's anchor point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toward {
    /// Below the anchor (the pet is in the menu bar).
    Down,
    /// Above it (a bottom Dock).
    Up,
    /// To its right (a Dock on the left).
    Right,
    /// To its left (a Dock on the right).
    Left,
}

pub struct Bubble {
    panel: Retained<NSPanel>,
    shape: Retained<CAShapeLayer>,
    text: Retained<CATextLayer>,
    shown: Option<(String, Toward)>,
    size: (CGFloat, CGFloat),
}

fn rgb(c: u32) -> Retained<NSColor> {
    let f = |s: u32| ((c >> s) & 0xFF) as CGFloat / 255.0;
    NSColor::colorWithSRGBRed_green_blue_alpha(f(16), f(8), f(0), 1.0)
}

impl Bubble {
    pub fn new(mtm: MainThreadMarker) -> Bubble {
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            mtm.alloc(),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(10.0, 10.0)),
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(true);
        panel.setIgnoresMouseEvents(true);
        panel.setLevel(LEVEL);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        let shape = CAShapeLayer::new();
        let text = CATextLayer::new();
        if let Some(root) = panel.contentView().and_then(|v| {
            v.setWantsLayer(true);
            v.layer()
        }) {
            root.addSublayer(&shape);
            root.addSublayer(&text);
        }
        let font = NSFont::systemFontOfSize_weight(FONT, unsafe { NSFontWeightSemibold });
        // NSFont is toll-free bridged to CTFont, which the layer takes as a CFType
        let font: &CFType = unsafe { &*(&*font as *const NSFont).cast() };
        unsafe { text.setFont(Some(font)) };
        text.setFontSize(FONT);
        unsafe { text.setAlignmentMode(kCAAlignmentCenter) };
        Bubble {
            panel,
            shape,
            text,
            shown: None,
            size: (0.0, 0.0),
        }
    }

    /// Shows `text` with the tail's tip at `anchor` (screen points), lying `toward` from it.
    /// Called again each tick while shown: redrawn only when the text or the side changes.
    pub fn show(&mut self, mtm: MainThreadMarker, text: &str, anchor: (f64, f64), toward: Toward) {
        if self.shown.as_ref() != Some(&(text.to_owned(), toward)) {
            self.draw(mtm, text, toward);
            self.shown = Some((text.to_owned(), toward));
        }
        let (w, h) = self.size;
        let (ax, ay) = anchor;
        let (mut x, mut y) = match toward {
            Toward::Down => (ax - w / 2.0, ay - h),
            Toward::Up => (ax - w / 2.0, ay),
            Toward::Right => (ax, ay - h / 2.0),
            Toward::Left => (ax - w, ay - h / 2.0),
        };
        // keep it on the display
        if let Some(screen) = self.panel.screen().or_else(|| NSScreen::mainScreen(mtm)) {
            let f = screen.frame();
            x = x.clamp(f.origin.x, f.origin.x + f.size.width - w);
            y = y.clamp(f.origin.y, f.origin.y + f.size.height - h);
        }
        self.panel.setFrame_display(
            NSRect::new(NSPoint::new(x.round(), y.round()), NSSize::new(w, h)),
            false,
        );
        self.panel.orderFrontRegardless();
    }

    pub fn hide(&mut self) {
        if self.shown.take().is_some() {
            self.panel.orderOut(None);
        }
    }

    fn draw(&mut self, mtm: MainThreadMarker, text: &str, toward: Toward) {
        let dark = NSApplication::sharedApplication(mtm)
            .effectiveAppearance()
            .name()
            .to_string()
            .contains("Dark");
        // the Windows bubble's colours
        let (bg, fg, border) = if dark {
            (0x2B2B2B, 0xF2F2F2, 0x454545)
        } else {
            (0xF9F9F9, 0x1A1A1A, 0xD0D0D0)
        };
        let scale = self
            .panel
            .screen()
            .or_else(|| NSScreen::mainScreen(mtm))
            .map_or(2.0, |s| s.backingScaleFactor());
        self.text.setContentsScale(scale);
        self.text.setForegroundColor(Some(&rgb(fg).CGColor()));
        unsafe { self.text.setString(Some(&NSString::from_str(text))) };
        let t = self.text.preferredFrameSize();
        let (bw, bh) = (
            (t.width + 2.0 * PAD_X).ceil(),
            (t.height + 2.0 * PAD_Y).ceil(),
        );
        let at =
            |x: f64, y: f64, w: f64, h: f64| CGRect::new(CGPoint::new(x, y), CGSize::new(w, h));
        // the body, then the tail on the side facing the pet
        let (w, h, body) = match toward {
            Toward::Down => (bw, bh + TAIL, at(0.0, 0.0, bw, bh)),
            Toward::Up => (bw, bh + TAIL, at(0.0, TAIL, bw, bh)),
            Toward::Right => (bw + TAIL, bh, at(TAIL, 0.0, bw, bh)),
            Toward::Left => (bw + TAIL, bh, at(0.0, 0.0, bw, bh)),
        };
        self.size = (w, h);
        let tail = match toward {
            Toward::Down => [(w / 2.0 - TAIL, bh), (w / 2.0, h), (w / 2.0 + TAIL, bh)],
            Toward::Up => [
                (w / 2.0 - TAIL, TAIL),
                (w / 2.0, 0.0),
                (w / 2.0 + TAIL, TAIL),
            ],
            Toward::Right => [
                (TAIL, h / 2.0 - TAIL),
                (0.0, h / 2.0),
                (TAIL, h / 2.0 + TAIL),
            ],
            Toward::Left => [(bw, h / 2.0 - TAIL), (w, h / 2.0), (bw, h / 2.0 + TAIL)],
        };
        let path = CGMutablePath::new();
        unsafe {
            CGMutablePath::add_rounded_rect(Some(&path), std::ptr::null(), body, RADIUS, RADIUS);
            CGMutablePath::move_to_point(Some(&path), std::ptr::null(), tail[0].0, tail[0].1);
            CGMutablePath::add_line_to_point(Some(&path), std::ptr::null(), tail[1].0, tail[1].1);
            CGMutablePath::add_line_to_point(Some(&path), std::ptr::null(), tail[2].0, tail[2].1);
        }
        CGMutablePath::close_subpath(Some(&path));
        let path: &CGPath = &path;
        self.shape.setPath(Some(path));
        self.shape.setFillColor(Some(&rgb(bg).CGColor()));
        self.shape.setStrokeColor(Some(&rgb(border).CGColor()));
        self.shape.setLineWidth(1.0);
        self.text.setFrame(at(
            body.origin.x + PAD_X,
            body.origin.y + PAD_Y - 1.0,
            t.width,
            t.height,
        ));
    }
}
