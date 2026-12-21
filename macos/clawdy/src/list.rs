//! The list of waiting sessions (docs/macos.md §1 "Click"; PROTOCOL §5.4 for its rows and
//! clicks, §5.3 for the snooze that opening it starts): our own panel on the
//! system glass (`glass.rs`) in the light/dark theme, with the menu's metrics (`menu.rs`) and the
//! Windows list's colours: 280 pt wide, a 24 pt header, 40 pt rows (a status dot, the title and
//! the host, "waiting 5 min" on the right). A click on a row brings that session's existing
//! window forward (`focus.rs`) and closes the list; a click anywhere else closes it. Opened away
//! from the pet's bar, like the bubble.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplication, NSColor, NSEvent, NSFont, NSFontWeightRegular, NSFontWeightSemibold, NSPanel,
    NSScreen, NSWindow,
};
use objc2_core_foundation::{CFType, CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::{
    CALayer, CATextLayer, kCAAlignmentLeft, kCAAlignmentRight, kCATruncationEnd,
};

use clawdy_core::i18n::I18n;

use crate::bubble::Toward;
use crate::focus::Target;

// the menu's metrics (menu.rs), so the two read as one design
const WIDTH: CGFloat = 280.0;
const HEADER: CGFloat = 24.0;
const ROW: CGFloat = 40.0;
const MARGIN: CGFloat = 12.0;
const PAD: CGFloat = 6.0;
/// Text starts where the menu's labels do (after its check mark column).
const TEXT_X: CGFloat = MARGIN + 18.0;
const RADIUS: CGFloat = 10.0;
/// Above apps and the menu bar.
const LEVEL: isize = 101;

#[derive(Clone, Debug)]
pub struct Row {
    pub title: String,
    pub subtitle: String,
    /// When it started waiting (Unix ms).
    pub since: u64,
    pub attention: bool,
    pub error: bool,
    pub target: Target,
}

struct Theme {
    fg: u32,
    muted: u32,
    accent: u32,
    attention: u32,
}

/// The Windows list's colours.
fn theme(dark: bool) -> Theme {
    if dark {
        Theme {
            fg: 0xF2F2F2,
            muted: 0xA8A8A8,
            accent: 0x6CB4FF,
            attention: 0xE8896B,
        }
    } else {
        Theme {
            fg: 0x1A1A1A,
            muted: 0x5F5F5F,
            accent: 0x2F7FD1,
            attention: 0xD97757,
        }
    }
}

fn rgb(c: u32) -> Retained<NSColor> {
    let f = |s: u32| ((c >> s) & 0xFF) as CGFloat / 255.0;
    NSColor::colorWithSRGBRed_green_blue_alpha(f(16), f(8), f(0), 1.0)
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> CGRect {
    CGRect::new(CGPoint::new(x, y), CGSize::new(w, h))
}

pub struct List {
    panel: Retained<NSPanel>,
    /// Drawn into, over the glass.
    content: Retained<objc2_app_kit::NSView>,
    rows: Vec<Row>,
    hover: Option<usize>,
    open: bool,
    /// The anchor it was opened at, to keep it there when the rows change.
    anchor: (f64, f64, Toward),
    /// The text drawn last (the durations change every minute): no redraw when equal.
    drawn: Option<String>,
    /// The time the durations shown are counted to (Unix ms).
    clock: u64,
}

impl List {
    pub fn new(mtm: MainThreadMarker) -> List {
        // takes the keyboard while open (Esc closes it) without activating Clawdy
        let panel = crate::glass::key_panel(mtm, NSSize::new(WIDTH, HEADER));
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(true);
        panel.setLevel(LEVEL);
        panel.setCollectionBehavior(crate::screens::EVERY_FULL);
        // the system's own backdrop: Liquid Glass on macOS 26+, the menu material on 15
        let content = crate::glass::install(mtm, &panel, RADIUS);
        List {
            panel,
            content,
            rows: Vec::new(),
            hover: None,
            open: false,
            anchor: (0.0, 0.0, Toward::Down),
            drawn: None,
            clock: 0,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn owns(&self, w: &NSWindow) -> bool {
        self.open && std::ptr::eq(w, &**self.panel as &NSWindow)
    }

    pub fn open(
        &mut self,
        mtm: MainThreadMarker,
        rows: Vec<Row>,
        anchor: (f64, f64, Toward),
        t: &I18n,
    ) {
        self.rows = rows;
        self.anchor = anchor;
        self.hover = None;
        self.open = true;
        self.drawn = None;
        self.clock = unix_ms();
        self.draw(mtm, t);
        self.panel.orderFrontRegardless();
        self.panel.makeKeyWindow();
    }

    pub fn close(&mut self) {
        if self.open {
            self.open = false;
            self.panel.orderOut(None);
        }
    }

    /// New rows (sessions changed) or a new minute: redraw if anything shows differently.
    pub fn refresh(&mut self, mtm: MainThreadMarker, rows: Vec<Row>, t: &I18n) {
        if !self.open {
            return;
        }
        // the durations are as of `clock`: brought up to date every 30 s and when a row came,
        // went or changed (as on Windows, PROTOCOL §5.4), not at each minute's turn
        let same = self.rows.len() == rows.len()
            && self.rows.iter().zip(&rows).all(|(a, b)| {
                (&a.title, &a.subtitle, a.since, a.attention, a.error)
                    == (&b.title, &b.subtitle, b.since, b.attention, b.error)
            });
        let now = unix_ms();
        if !same || now.saturating_sub(self.clock) >= CLOCK_MS {
            self.clock = now;
        }
        self.rows = rows;
        // the row under the mouse
        let p = NSEvent::mouseLocation();
        let hover = self.row_at(p);
        if hover != self.hover {
            self.hover = hover;
            self.drawn = None;
        }
        self.draw(mtm, t);
    }

    /// The row under a screen point.
    fn row_at(&self, p: NSPoint) -> Option<usize> {
        let f = self.panel.frame();
        let top = f.origin.y + f.size.height - PAD - HEADER;
        if p.x < f.origin.x || p.x > f.origin.x + f.size.width || p.y > top {
            return None;
        }
        let i = ((top - p.y) / ROW).floor();
        (i >= 0.0 && (i as usize) < self.rows.len()).then_some(i as usize)
    }

    /// A click in the list: the row's target.
    pub fn clicked(&self, p: NSPoint) -> Option<Target> {
        self.row_at(p).map(|i| self.rows[i].target.clone())
    }

    fn draw(&mut self, mtm: MainThreadMarker, t: &I18n) {
        let now = self.clock;
        let waited: Vec<String> = self.rows.iter().map(|r| waited(r, now, t)).collect();
        let key = format!(
            "{:?}{:?}{:?}",
            self.hover,
            waited,
            self.rows.iter().map(|r| &r.title).collect::<Vec<_>>()
        );
        if self.drawn.as_deref() == Some(key.as_str()) {
            return;
        }
        self.drawn = Some(key);
        let dark = NSApplication::sharedApplication(mtm)
            .effectiveAppearance()
            .name()
            .to_string()
            .contains("Dark");
        let th = theme(dark);
        let n = self.rows.len().max(1) as f64;
        let h = 2.0 * PAD + HEADER + n * ROW;
        let Some(root) = self.content.layer() else {
            return;
        };
        let scale = self
            .panel
            .screen()
            .or_else(|| NSScreen::mainScreen(mtm))
            .map_or(2.0, |s| s.backingScaleFactor());
        let content = CALayer::new();
        content.setFrame(rect(0.0, 0.0, WIDTH, h));
        content.setCornerRadius(RADIUS);
        content.setMasksToBounds(true);
        let text = |s: &str, size: f64, bold: bool, color: u32, frame: CGRect, right: bool| {
            let l = CATextLayer::new();
            let weight = unsafe {
                if bold {
                    NSFontWeightSemibold
                } else {
                    NSFontWeightRegular
                }
            };
            let font = NSFont::systemFontOfSize_weight(size, weight);
            let font: &CFType = unsafe { &*(&*font as *const NSFont).cast() };
            unsafe {
                l.setFont(Some(font));
                l.setString(Some(&NSString::from_str(s)));
                l.setAlignmentMode(if right {
                    kCAAlignmentRight
                } else {
                    kCAAlignmentLeft
                });
                l.setTruncationMode(kCATruncationEnd);
            }
            l.setFontSize(size);
            l.setForegroundColor(Some(&rgb(color).CGColor()));
            l.setContentsScale(scale);
            l.setFrame(frame);
            content.addSublayer(&l);
        };
        // y counts from the bottom: the header is at the top
        text(
            &t.t("list.title"),
            11.0,
            true,
            th.muted,
            rect(MARGIN, h - PAD - HEADER + 4.0, WIDTH - 2.0 * MARGIN, 15.0),
            false,
        );
        if self.rows.is_empty() {
            text(
                &t.t("list.empty"),
                12.0,
                false,
                th.muted,
                rect(
                    TEXT_X,
                    h - PAD - HEADER - ROW + 12.0,
                    WIDTH - TEXT_X - MARGIN,
                    16.0,
                ),
                false,
            );
        }
        for (i, row) in self.rows.iter().enumerate() {
            let top = h - PAD - HEADER - (i as f64 + 1.0) * ROW;
            if self.hover == Some(i) {
                let hl = CALayer::new();
                hl.setFrame(rect(4.0, top, WIDTH - 8.0, ROW));
                hl.setCornerRadius(4.0);
                hl.setBackgroundColor(Some(&highlight(dark).CGColor()));
                content.addSublayer(&hl);
            }
            let dot = CALayer::new();
            // in the menu's check mark column, level with the title
            dot.setFrame(rect(MARGIN + 5.0, top + 24.5, 6.0, 6.0));
            dot.setCornerRadius(3.0);
            let c = if row.attention {
                th.attention
            } else {
                th.accent
            };
            dot.setBackgroundColor(Some(&rgb(c).CGColor()));
            content.addSublayer(&dot);
            let left = TEXT_X;
            // as wide as the text, the title gets the rest, never less than half the row (as on
            // Windows)
            let right_w = text_width(&waited[i], 11.0).min((WIDTH - left - MARGIN) / 2.0);
            text(
                &waited[i],
                11.0,
                false,
                th.muted,
                rect(WIDTH - MARGIN - right_w, top + 19.0, right_w, 15.0),
                true,
            );
            let title_w = WIDTH - left - MARGIN - right_w - 6.0;
            text(
                &row.title,
                13.0,
                true,
                th.fg,
                rect(left, top + 19.0, title_w, 17.0),
                false,
            );
            text(
                &row.subtitle,
                11.0,
                false,
                th.muted,
                rect(left, top + 5.0, title_w, 14.0),
                false,
            );
        }
        if let Some(old) = unsafe { root.sublayers() } {
            for l in old.iter() {
                l.removeFromSuperlayer();
            }
        }
        root.addSublayer(&content);
        // where: away from the pet's bar, on its display
        let (ax, ay, toward) = self.anchor;
        let (mut x, mut y) = match toward {
            Toward::Down => (ax - WIDTH / 2.0, ay - h - 4.0),
            Toward::Up => (ax - WIDTH / 2.0, ay + 4.0),
            // beside a side Dock it hangs above the pet, its bottom a little below it (Windows)
            Toward::Right => (ax + 4.0, ay - 16.0),
            Toward::Left => (ax - WIDTH - 4.0, ay - 16.0),
        };
        if let Some(s) = NSScreen::mainScreen(mtm) {
            let f = s.visibleFrame();
            // a list taller than the display keeps its top on it: the longest waits are there
            let (left, bottom) = (f.origin.x + 4.0, f.origin.y + 4.0);
            let (right, top) = (left + f.size.width - 8.0, f.origin.y + f.size.height);
            x = crate::screens::keep_in(x, WIDTH, (left, right), true);
            y = crate::screens::keep_in(y, h, (bottom, top), false);
        }
        self.panel.setFrame_display(
            NSRect::new(NSPoint::new(x.round(), y.round()), NSSize::new(WIDTH, h)),
            true,
        );
    }
}

/// The durations in the open list are counted again this often (ms).
const CLOCK_MS: u64 = 30_000;

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// "waiting 5 min", "needs approval 2 min", "just now", "error" (the Windows rules).
fn waited(r: &Row, now: u64, t: &I18n) -> String {
    let elapsed = now.saturating_sub(r.since);
    if r.error {
        t.t("list.error")
    } else if elapsed < 60_000 {
        t.t("duration.just_now")
    } else if r.attention {
        t.f("list.attention_for", &[("duration", t.duration(elapsed))])
    } else {
        t.f("list.waiting_for", &[("duration", t.duration(elapsed))])
    }
}

/// The row under the mouse, translucent over the glass (as macOS menus).
fn highlight(dark: bool) -> Retained<NSColor> {
    if dark {
        NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.12)
    } else {
        NSColor::colorWithSRGBRed_green_blue_alpha(0.0, 0.0, 0.0, 0.08)
    }
}

/// The width of a line in the system font (regular), rounded up.
fn text_width(s: &str, size: f64) -> f64 {
    let l = CATextLayer::new();
    let font = NSFont::systemFontOfSize_weight(size, unsafe { NSFontWeightRegular });
    let font: &CFType = unsafe { &*(&*font as *const NSFont).cast() };
    unsafe {
        l.setFont(Some(font));
        l.setString(Some(&NSString::from_str(s)));
    }
    l.setFontSize(size);
    l.preferredFrameSize().width.ceil()
}
