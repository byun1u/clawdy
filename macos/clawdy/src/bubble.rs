//! The speech bubble next to the pet (PROTOCOL §5.3, docs/macos.md §1): a small panel (a click
//! on it opens the list) with a rounded body and a tail pointing at the pet, away from its bar:
//! below the menu bar, above a bottom Dock, beside a side Dock. System light/dark colours, the
//! same sizes as the Windows bubble (13 pt semibold, padding 12 × 7, tail 6, radius 7). Shown
//! for 8 s by the app.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSColor, NSFont, NSFontWeightSemibold, NSPanel, NSScreen,
    NSWindowStyleMask,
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
    /// What is drawn: the text, the side, dark.
    shown: Option<(String, Toward, bool)>,
    /// Device pixels per point of the display it is on.
    scale: CGFloat,
    size: (CGFloat, CGFloat),
    /// Where the tail is drawn along its side when not in the middle (`tail_at`).
    tail: Option<f64>,
}

/// Where the tail's tip goes on a side `len` long when the pet is at `at` along it: None in
/// the middle (the usual case, drawn as always); else at the pet, kept on the straight part of
/// the side (a corner's radius and the tail's half width from each end).
fn tail_at(len: f64, at: f64) -> Option<f64> {
    let end = RADIUS + TAIL;
    if (at - len / 2.0).abs() < 0.5 || len < 2.0 * end {
        return None;
    }
    Some(at.max(end).min(len - end))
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
        panel.setHasShadow(false); // flat, as on Windows
        // a click on it opens the list (as on Windows)
        panel.setIgnoresMouseEvents(false);
        panel.setLevel(LEVEL);
        panel.setCollectionBehavior(crate::screens::EVERY_FULL);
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
            tail: None,
            scale: 2.0,
            size: (0.0, 0.0),
        }
    }

    /// Shows `text` with the tail's tip at `anchor` (screen points), lying `toward` from it.
    /// Called again each tick while shown: redrawn only when the text or the side changes.
    pub fn show(&mut self, mtm: MainThreadMarker, text: &str, anchor: (f64, f64), toward: Toward) {
        let dark = NSApplication::sharedApplication(mtm)
            .effectiveAppearance()
            .name()
            .to_string()
            .contains("Dark");
        // redrawn for a new text, side or light/dark look (as Windows redraws on a theme switch)
        let key = (text.to_owned(), toward, dark);
        if self.shown.as_ref() != Some(&key) {
            self.draw(mtm, text, toward, dark, None);
            self.shown = Some(key);
            self.tail = None;
        }
        let (w, h) = self.size;
        // the tail's tip 2 device pixels off the bar, as on Windows
        let gap = 2.0 / self.scale;
        let (ax, ay) = match toward {
            Toward::Down => (anchor.0, anchor.1 - gap),
            Toward::Up => (anchor.0, anchor.1 + gap),
            Toward::Right => (anchor.0 + gap, anchor.1),
            Toward::Left => (anchor.0 - gap, anchor.1),
        };
        let (mut x, mut y) = match toward {
            Toward::Down => (ax - w / 2.0, ay - h),
            Toward::Up => (ax - w / 2.0, ay),
            Toward::Right => (ax, ay - h / 2.0),
            Toward::Left => (ax - w, ay - h / 2.0),
        };
        // keep it on the display
        if let Some(screen) = self.panel.screen().or_else(|| NSScreen::mainScreen(mtm)) {
            let f = screen.frame();
            x = crate::screens::keep_in(x, w, (f.origin.x, f.origin.x + f.size.width), true);
            y = crate::screens::keep_in(y, h, (f.origin.y, f.origin.y + f.size.height), false);
        }
        let (x, y) = (x.round(), y.round());
        // Held at the display's edge, the body no longer has the pet under its middle: the tail
        // goes to where the pet is, along the straight part of that side (as on Windows).
        let (len, at) = match toward {
            Toward::Down | Toward::Up => (w, ax - x),
            Toward::Right | Toward::Left => (h, ay - y),
        };
        let tail = tail_at(len, at);
        let px = |t: Option<f64>| t.map(|t| (t * self.scale).round() as i64);
        if px(tail) != px(self.tail) {
            self.draw(mtm, text, toward, dark, tail);
            self.tail = tail;
        }
        self.panel
            .setFrame_display(NSRect::new(NSPoint::new(x, y), NSSize::new(w, h)), false);
        self.panel.orderFrontRegardless();
    }

    /// The bubble's window (its clicks open the list).
    pub fn owns(&self, w: &objc2_app_kit::NSWindow) -> bool {
        self.shown.is_some() && std::ptr::eq(w, &**self.panel as &objc2_app_kit::NSWindow)
    }

    pub fn hide(&mut self) {
        if self.shown.take().is_some() {
            self.panel.orderOut(None);
        }
    }

    /// `tail`: where the tail's tip is along the side that faces the pet (points from that
    /// side's start); None: in its middle.
    fn draw(
        &mut self,
        mtm: MainThreadMarker,
        text: &str,
        toward: Toward,
        dark: bool,
        tail: Option<f64>,
    ) {
        // the Windows bubble's colours (gfx::theme: bg, fg, and `muted` for the border)
        let (bg, fg, border) = if dark {
            (0x2B2B2B, 0xF2F2F2, 0xA8A8A8)
        } else {
            (0xF9F9F9, 0x1A1A1A, 0x5F5F5F)
        };
        let scale = self
            .panel
            .screen()
            .or_else(|| NSScreen::mainScreen(mtm))
            .map_or(2.0, |s| s.backingScaleFactor());
        self.scale = scale;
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
        // One outline around the body and the tail (no line across the tail's base), one device
        // pixel wide and just inside the shape, as on Windows.
        let half = 0.5 / scale;
        let (l, r) = (body.origin.x + half, body.origin.x + bw - half);
        let (b, t_) = (body.origin.y + half, body.origin.y + bh - half);
        let (mut cx, mut cy) = (body.origin.x + bw / 2.0, body.origin.y + bh / 2.0);
        match (toward, tail) {
            (Toward::Down | Toward::Up, Some(t)) => cx = t,
            (Toward::Right | Toward::Left, Some(t)) => cy = t,
            _ => {}
        }
        let rad = RADIUS - half;
        let path = CGMutablePath::new();
        let p = Some(&*path);
        let n = std::ptr::null();
        unsafe {
            CGMutablePath::move_to_point(p, n, l + rad, t_);
            if toward == Toward::Down {
                // the pet is above: the tail on the top edge
                CGMutablePath::add_line_to_point(p, n, cx - TAIL, t_);
                CGMutablePath::add_line_to_point(p, n, cx, h - half);
                CGMutablePath::add_line_to_point(p, n, cx + TAIL, t_);
            }
            CGMutablePath::add_arc_to_point(p, n, r, t_, r, t_ - rad, rad);
            if toward == Toward::Left {
                CGMutablePath::add_line_to_point(p, n, r, cy + TAIL);
                CGMutablePath::add_line_to_point(p, n, w - half, cy);
                CGMutablePath::add_line_to_point(p, n, r, cy - TAIL);
            }
            CGMutablePath::add_arc_to_point(p, n, r, b, r - rad, b, rad);
            if toward == Toward::Up {
                CGMutablePath::add_line_to_point(p, n, cx + TAIL, b);
                CGMutablePath::add_line_to_point(p, n, cx, half);
                CGMutablePath::add_line_to_point(p, n, cx - TAIL, b);
            }
            CGMutablePath::add_arc_to_point(p, n, l, b, l, b + rad, rad);
            if toward == Toward::Right {
                CGMutablePath::add_line_to_point(p, n, l, cy - TAIL);
                CGMutablePath::add_line_to_point(p, n, half, cy);
                CGMutablePath::add_line_to_point(p, n, l, cy + TAIL);
            }
            CGMutablePath::add_arc_to_point(p, n, l, t_, l + rad, t_, rad);
        }
        CGMutablePath::close_subpath(p);
        let path: &CGPath = &path;
        self.shape.setPath(Some(path));
        self.shape.setFillColor(Some(&rgb(bg).CGColor()));
        self.shape.setStrokeColor(Some(&rgb(border).CGColor()));
        self.shape.setLineWidth(1.0 / scale);
        self.shape.setContentsScale(scale);
        self.text.setFrame(at(
            body.origin.x + PAD_X,
            body.origin.y + PAD_Y - 1.0,
            t.width,
            t.height,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tail_stays_at_the_pet_when_the_bubble_is_held_at_an_edge() {
        // the pet under the bubble's middle: the tail as always
        assert_eq!(tail_at(200.0, 100.0), None);
        assert_eq!(tail_at(200.0, 100.3), None);
        // the bubble held at the display's left edge, the pet 40 pt from it
        assert_eq!(tail_at(200.0, 40.0), Some(40.0));
        // the pet right at the edge, or past the bubble: on the straight part of the side
        assert_eq!(tail_at(200.0, 2.0), Some(RADIUS + TAIL));
        assert_eq!(tail_at(200.0, -30.0), Some(RADIUS + TAIL));
        assert_eq!(tail_at(200.0, 260.0), Some(200.0 - RADIUS - TAIL));
        // a bubble too short to move the tail along
        assert_eq!(tail_at(20.0, 3.0), None);
    }
}
