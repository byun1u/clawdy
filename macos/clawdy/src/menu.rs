//! The right-click menu (docs/macos.md §1 "Menu"): our own panel like the list, not `NSMenu`,
//! in the system light/dark theme. Sections: where Clawdy lives (the places this Mac offers; one
//! not available now is greyed with the reason), the side for that place, the pet theme, the
//! language; then start at login, Accessibility (while not granted), copy diagnostics, quit.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSColor, NSEvent, NSFont, NSFontWeightRegular,
    NSFontWeightSemibold, NSPanel, NSScreen, NSWindow, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_core_foundation::{CFType, CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::{CALayer, CATextLayer, kCAAlignmentLeft, kCATruncationEnd};

use clawdy_core::i18n::Language;

use crate::bubble::Toward;
use crate::placement::{PlaceKind, Side};
use crate::settings::Theme;

const WIDTH: CGFloat = 280.0;
const ROW: CGFloat = 26.0;
const HEADER: CGFloat = 24.0;
const MARGIN: CGFloat = 12.0;
const PAD: CGFloat = 6.0;
const RADIUS: CGFloat = 10.0;
const LEVEL: isize = 101;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Place(PlaceKind),
    Side(Side),
    Theme(Theme),
    Language(Language),
    Autostart,
    Accessibility,
    Diagnostics,
    Quit,
}

#[derive(Clone, Debug)]
pub enum Item {
    Header(String),
    Entry {
        label: String,
        /// Why it is greyed out, shown after the label.
        note: Option<String>,
        checked: bool,
        enabled: bool,
        action: Action,
    },
}

fn rgb(c: u32) -> Retained<NSColor> {
    let f = |s: u32| ((c >> s) & 0xFF) as CGFloat / 255.0;
    NSColor::colorWithSRGBRed_green_blue_alpha(f(16), f(8), f(0), 1.0)
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> CGRect {
    CGRect::new(CGPoint::new(x, y), CGSize::new(w, h))
}

fn height(i: &Item) -> f64 {
    match i {
        Item::Header(_) => HEADER,
        Item::Entry { .. } => ROW,
    }
}

pub struct Menu {
    panel: Retained<NSPanel>,
    /// Drawn into, over the glass.
    content: Retained<objc2_app_kit::NSView>,
    items: Vec<Item>,
    hover: Option<usize>,
    open: bool,
    anchor: (f64, f64, Toward),
    drawn_hover: Option<Option<usize>>,
}

impl Menu {
    pub fn new(mtm: MainThreadMarker) -> Menu {
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            mtm.alloc(),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WIDTH, ROW)),
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(true);
        panel.setLevel(LEVEL);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        // the system's own backdrop: Liquid Glass on macOS 26+, the menu material on 15
        let content = crate::glass::install(mtm, &panel, RADIUS);
        Menu {
            panel,
            content,
            items: Vec::new(),
            hover: None,
            open: false,
            anchor: (0.0, 0.0, Toward::Down),
            drawn_hover: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn owns(&self, w: &NSWindow) -> bool {
        self.open && std::ptr::eq(w, &**self.panel as &NSWindow)
    }

    pub fn open(&mut self, mtm: MainThreadMarker, items: Vec<Item>, anchor: (f64, f64, Toward)) {
        self.items = items;
        self.anchor = anchor;
        self.hover = None;
        self.drawn_hover = None;
        self.open = true;
        self.draw(mtm);
        self.panel.orderFrontRegardless();
    }

    pub fn close(&mut self) {
        if self.open {
            self.open = false;
            self.panel.orderOut(None);
        }
    }

    /// Follows the mouse (hover).
    pub fn refresh(&mut self, mtm: MainThreadMarker) {
        if !self.open {
            return;
        }
        self.hover = self.item_at(NSEvent::mouseLocation());
        self.draw(mtm);
    }

    fn item_at(&self, p: NSPoint) -> Option<usize> {
        let f = self.panel.frame();
        if p.x < f.origin.x || p.x > f.origin.x + f.size.width {
            return None;
        }
        let mut top = f.origin.y + f.size.height - PAD;
        for (i, it) in self.items.iter().enumerate() {
            let h = height(it);
            if p.y <= top && p.y > top - h {
                return matches!(it, Item::Entry { enabled: true, .. }).then_some(i);
            }
            top -= h;
        }
        None
    }

    /// A click in the menu: the entry's action.
    pub fn clicked(&self, p: NSPoint) -> Option<Action> {
        match self.items.get(self.item_at(p)?)? {
            Item::Entry { action, .. } => Some(*action),
            Item::Header(_) => None,
        }
    }

    fn draw(&mut self, mtm: MainThreadMarker) {
        if self.drawn_hover == Some(self.hover) {
            return;
        }
        self.drawn_hover = Some(self.hover);
        let dark = NSApplication::sharedApplication(mtm)
            .effectiveAppearance()
            .name()
            .to_string()
            .contains("Dark");
        // text in the list's (and the Windows menu's) colours, over the system glass
        let (fg, muted) = if dark {
            (0xF2F2F2, 0xA8A8A8)
        } else {
            (0x1A1A1A, 0x5F5F5F)
        };
        let h = self.items.iter().map(height).sum::<f64>() + 2.0 * PAD;
        let Some(root) = self.content.layer() else {
            return;
        };
        let scale = NSScreen::mainScreen(mtm).map_or(2.0, |s| s.backingScaleFactor());
        let content = CALayer::new();
        content.setFrame(rect(0.0, 0.0, WIDTH, h));
        content.setCornerRadius(RADIUS);
        content.setMasksToBounds(true);
        let text = |s: &str, size: f64, bold: bool, color: u32, frame: CGRect| {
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
                l.setAlignmentMode(kCAAlignmentLeft);
                l.setTruncationMode(kCATruncationEnd);
            }
            l.setFontSize(size);
            l.setForegroundColor(Some(&rgb(color).CGColor()));
            l.setContentsScale(scale);
            l.setFrame(frame);
            content.addSublayer(&l);
        };
        let mut top = h - PAD;
        for (i, it) in self.items.iter().enumerate() {
            let ih = height(it);
            let y = top - ih;
            match it {
                Item::Header(label) => {
                    text(
                        label,
                        11.0,
                        true,
                        muted,
                        rect(MARGIN, y + 4.0, WIDTH - 2.0 * MARGIN, 15.0),
                    );
                }
                Item::Entry {
                    label,
                    note,
                    checked,
                    enabled,
                    ..
                } => {
                    if self.hover == Some(i) {
                        let hl = CALayer::new();
                        hl.setFrame(rect(4.0, y, WIDTH - 8.0, ih));
                        hl.setCornerRadius(4.0);
                        hl.setBackgroundColor(Some(&highlight(dark).CGColor()));
                        content.addSublayer(&hl);
                    }
                    let color = if *enabled { fg } else { muted };
                    if *checked {
                        text("✓", 13.0, true, color, rect(MARGIN, y + 5.0, 16.0, 17.0));
                    }
                    let shown = match note {
                        Some(n) => format!("{label} — {n}"),
                        None => label.clone(),
                    };
                    let w = WIDTH - 2.0 * MARGIN - 18.0;
                    text(
                        &shown,
                        13.0,
                        false,
                        color,
                        rect(MARGIN + 18.0, y + 5.0, w, 17.0),
                    );
                }
            }
            top = y;
        }
        if let Some(old) = unsafe { root.sublayers() } {
            for l in old.iter() {
                l.removeFromSuperlayer();
            }
        }
        root.addSublayer(&content);
        let (ax, ay, toward) = self.anchor;
        let (mut x, mut y) = match toward {
            Toward::Down => (ax - WIDTH / 2.0, ay - h - 4.0),
            Toward::Up => (ax - WIDTH / 2.0, ay + 4.0),
            Toward::Right => (ax + 4.0, ay - h / 2.0),
            Toward::Left => (ax - WIDTH - 4.0, ay - h / 2.0),
        };
        if let Some(s) = NSScreen::mainScreen(mtm) {
            let f = s.visibleFrame();
            x = x.clamp(f.origin.x + 4.0, f.origin.x + f.size.width - WIDTH - 4.0);
            y = y.clamp(f.origin.y + 4.0, f.origin.y + f.size.height - h);
        }
        self.panel.setFrame_display(
            NSRect::new(NSPoint::new(x.round(), y.round()), NSSize::new(WIDTH, h)),
            true,
        );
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
