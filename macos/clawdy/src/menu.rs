//! The right-click menu (docs/macos.md §1 "Menu"): our own panel on the system glass, grouped
//! like a macOS menu. Short at the top level: where Clawdy lives, pet theme and language each a
//! row with its current value and a submenu opening at the side on hover (a place not available
//! now says why; sides without room are greyed); then start at login, Accessibility (while not
//! granted) and quit, between thin separators.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSColor, NSEvent, NSFont, NSImage, NSImageView, NSPanel,
    NSScreen, NSTextField, NSWindow, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::CALayer;

use clawdy_core::i18n::Language;

use crate::bubble::Toward;
use crate::placement::{PlaceKind, Side};
use crate::settings::Theme;

// metrics read off the system's own menus (macOS 26/27)
const MIN_WIDTH: CGFloat = 200.0;
const ROW: CGFloat = 24.0;
const PAD: CGFloat = 5.0;
/// Text starts here, or after the check mark column when any row can be checked.
const TEXT_X: CGFloat = 21.0;
const TEXT_X_CHECKS: CGFloat = 30.0;
const CHECK_X: CGFloat = 11.0;
const RIGHT: CGFloat = 16.0;
const SEP_INSET: CGFloat = 14.0;
const RADIUS: CGFloat = 12.0;
const LEVEL: isize = 101;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Place(PlaceKind),
    Side(Side),
    Theme(Theme),
    Language(Language),
    Autostart,
    Accessibility,
    /// Check for updates, or install the one found.
    Update,
    Quit,
}

#[derive(Clone, Debug)]
pub enum Item {
    Separator,
    Entry {
        label: String,
        /// The current value, grey on the right (rows with a submenu).
        value: Option<String>,
        /// Why it is greyed out, shown after the label.
        note: Option<String>,
        checked: bool,
        enabled: bool,
        action: Option<Action>,
        submenu: Option<Vec<Item>>,
    },
}

impl Item {
    pub fn entry(label: String, checked: bool, action: Action) -> Item {
        Item::Entry {
            label,
            value: None,
            note: None,
            checked,
            enabled: true,
            action: Some(action),
            submenu: None,
        }
    }

    pub fn group(label: String, value: String, submenu: Vec<Item>) -> Item {
        Item::Entry {
            label,
            value: Some(value),
            note: None,
            checked: false,
            enabled: true,
            action: None,
            submenu: Some(submenu),
        }
    }
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> CGRect {
    CGRect::new(CGPoint::new(x, y), CGSize::new(w, h))
}

const SEPARATOR: CGFloat = 11.0;

fn height(i: &Item) -> f64 {
    match i {
        Item::Separator => SEPARATOR,
        Item::Entry { .. } => ROW,
    }
}

pub struct Menu {
    /// The hand cursor over it (rows are clicked, as on Windows).
    _hand: Option<crate::cursor::HandCursor>,
    panel: Retained<NSPanel>,
    /// Drawn into, over the glass.
    content: Retained<objc2_app_kit::NSView>,
    items: Vec<Item>,
    hover: Option<usize>,
    open: bool,
    anchor: (f64, f64, Toward),
    drawn_hover: Option<Option<usize>>,
    /// The width of the last drawing (it follows the content).
    width: f64,
    /// The open submenu and the row it belongs to.
    child: Option<(usize, Box<Menu>)>,
}

impl Menu {
    pub fn new(mtm: MainThreadMarker) -> Menu {
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            mtm.alloc(),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(MIN_WIDTH, ROW)),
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
        let hand = panel
            .contentView()
            .map(|v| crate::cursor::hand(mtm, &v, None));
        Menu {
            _hand: hand,
            panel,
            content,
            items: Vec::new(),
            hover: None,
            open: false,
            anchor: (0.0, 0.0, Toward::Down),
            drawn_hover: None,
            width: MIN_WIDTH,
            child: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn owns(&self, w: &NSWindow) -> bool {
        self.open
            && (std::ptr::eq(w, &**self.panel as &NSWindow)
                || self.child.as_ref().is_some_and(|(_, c)| c.owns(w)))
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
        if let Some((_, mut c)) = self.child.take() {
            c.close();
        }
        if self.open {
            self.open = false;
            self.panel.orderOut(None);
        }
    }

    fn contains(&self, p: NSPoint) -> bool {
        let f = self.panel.frame();
        self.open
            && p.x >= f.origin.x
            && p.x <= f.origin.x + f.size.width
            && p.y >= f.origin.y
            && p.y <= f.origin.y + f.size.height
    }

    /// A row's top and bottom on screen.
    fn row_span(&self, i: usize) -> (f64, f64) {
        let f = self.panel.frame();
        let top =
            f.origin.y + f.size.height - PAD - self.items[..i].iter().map(height).sum::<f64>();
        (top, top - height(&self.items[i]))
    }

    /// Follows the mouse: hover, and the submenu of the row under it (as macOS menus do).
    pub fn refresh(&mut self, mtm: MainThreadMarker) {
        if !self.open {
            return;
        }
        let p = NSEvent::mouseLocation();
        if let Some((_, c)) = self.child.as_mut()
            && c.contains(p)
        {
            c.refresh(mtm);
            return;
        }
        self.hover = self.item_at(p);
        if let Some(i) = self.hover {
            let wants = matches!(
                &self.items[i],
                Item::Entry {
                    submenu: Some(_),
                    ..
                }
            );
            if self.child.as_ref().map(|(row, _)| *row) != Some(i) {
                if let Some((_, mut c)) = self.child.take() {
                    c.close();
                }
                if wants
                    && let Item::Entry {
                        submenu: Some(sub), ..
                    } = &self.items[i]
                {
                    let (top, bottom) = self.row_span(i);
                    let f = self.panel.frame();
                    let mut c = Box::new(Menu::new(mtm));
                    // beside the row, its first row level with it
                    let sub_h = sub.iter().map(height).sum::<f64>() + 2.0 * PAD;
                    let anchor = (
                        f.origin.x + f.size.width - 2.0,
                        (top + bottom) / 2.0 + sub_h / 2.0 - ROW / 2.0 - PAD,
                        Toward::Right,
                    );
                    c.open(mtm, sub.clone(), anchor);
                    self.child = Some((i, c));
                }
            }
        }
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

    /// A click in the menu or its submenu: the entry's action (a group row only opens).
    pub fn clicked(&self, p: NSPoint) -> Option<Action> {
        if let Some((_, c)) = &self.child
            && c.contains(p)
        {
            return c.clicked(p);
        }
        match self.items.get(self.item_at(p)?)? {
            // a disabled row or a group row (it only opens its submenu) does nothing
            Item::Entry {
                action,
                enabled: true,
                ..
            } => *action,
            _ => None,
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
        // AppKit labels in the system's menu font and label colours (vibrant on the glass), SF
        // Symbols for the check mark and the chevron: what macOS menus are made of
        let font = NSFont::menuFontOfSize(0.0);
        let label = |s: &str, color: &NSColor| {
            let l = NSTextField::labelWithString(&NSString::from_str(s), mtm);
            l.setFont(Some(&font));
            l.setTextColor(Some(color));
            l
        };
        let checks = self
            .items
            .iter()
            .any(|i| matches!(i, Item::Entry { checked: true, .. }));
        let text_x = if checks { TEXT_X_CHECKS } else { TEXT_X };
        // as wide as the longest row, like a system menu
        let mut widest: f64 = 0.0;
        for it in &self.items {
            if let Item::Entry {
                label: l,
                value,
                note,
                submenu,
                ..
            } = it
            {
                let shown = match note {
                    Some(n) => format!("{l} — {n}"),
                    None => l.clone(),
                };
                let mut w = label(&shown, &NSColor::labelColor()).fittingSize().width;
                if submenu.is_some() {
                    w += 26.0;
                    if let Some(v) = value {
                        w += label(v, &NSColor::labelColor()).fittingSize().width + 14.0;
                    }
                }
                widest = widest.max(w);
            }
        }
        let width = (text_x + widest + RIGHT).max(MIN_WIDTH).ceil();
        self.width = width;
        let h = self.items.iter().map(height).sum::<f64>() + 2.0 * PAD;
        let content = &self.content;
        // copy first: the arrays change as the views and layers go
        let views: Vec<_> = content.subviews().iter().collect();
        for v in views {
            v.removeFromSuperview();
        }
        let Some(root) = content.layer() else {
            return;
        };
        if let Some(old) = unsafe { root.sublayers() } {
            let old: Vec<_> = old.iter().collect();
            for l in old {
                l.removeFromSuperlayer();
            }
        }
        let frame =
            |x: f64, y: f64, w: f64, h: f64| NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));
        let mut top = h - PAD;
        for (i, it) in self.items.iter().enumerate() {
            let ih = height(it);
            let y = top - ih;
            match it {
                Item::Separator => {
                    let line = CALayer::new();
                    line.setFrame(rect(SEP_INSET, y + ih / 2.0, width - 2.0 * SEP_INSET, 1.0));
                    let c = if dark {
                        NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 1.0, 1.0, 0.12)
                    } else {
                        NSColor::colorWithSRGBRed_green_blue_alpha(0.0, 0.0, 0.0, 0.10)
                    };
                    line.setBackgroundColor(Some(&c.CGColor()));
                    root.addSublayer(&line);
                }
                Item::Entry {
                    label: text,
                    value,
                    note,
                    checked,
                    enabled,
                    submenu,
                    ..
                } => {
                    if self.hover == Some(i) {
                        let hl = CALayer::new();
                        hl.setFrame(rect(5.0, y, width - 10.0, ih));
                        hl.setCornerRadius(6.0);
                        hl.setBackgroundColor(Some(&highlight(dark).CGColor()));
                        root.addSublayer(&hl);
                    }
                    let color = if *enabled {
                        NSColor::labelColor()
                    } else {
                        NSColor::tertiaryLabelColor()
                    };
                    let symbol = |name: &str, x: f64, tint: &NSColor| {
                        if let Some(img) =
                            NSImage::imageWithSystemSymbolName_accessibilityDescription(
                                &NSString::from_str(name),
                                None,
                            )
                        {
                            let v = NSImageView::imageViewWithImage(&img, mtm);
                            v.setContentTintColor(Some(tint));
                            v.setFrame(frame(x, y + 5.0, 12.0, 14.0));
                            content.addSubview(&v);
                        }
                    };
                    if *checked {
                        symbol("checkmark", CHECK_X, &color);
                    }
                    let mut right = width - RIGHT + 6.0;
                    if submenu.is_some() {
                        symbol(
                            "chevron.right",
                            width - 20.0,
                            &NSColor::secondaryLabelColor(),
                        );
                        right = width - 26.0;
                        if let Some(v) = value {
                            let l = label(v, &NSColor::secondaryLabelColor());
                            let vw = l.fittingSize().width;
                            l.setFrame(frame(right - vw, y + 3.0, vw, 18.0));
                            content.addSubview(&l);
                            right -= vw + 14.0;
                        }
                    }
                    let shown = match note {
                        Some(n) => format!("{text} — {n}"),
                        None => text.clone(),
                    };
                    let l = label(&shown, &color);
                    l.setFrame(frame(text_x, y + 3.0, (right - text_x).max(10.0), 18.0));
                    content.addSubview(&l);
                }
            }
            top = y;
        }
        let (ax, ay, toward) = self.anchor;
        let (mut x, mut y) = match toward {
            Toward::Down => (ax - width / 2.0, ay - h - 4.0),
            Toward::Up => (ax - width / 2.0, ay + 4.0),
            Toward::Right => (ax + 4.0, ay - h / 2.0),
            Toward::Left => (ax - width - 4.0, ay - h / 2.0),
        };
        if let Some(s) = NSScreen::mainScreen(mtm) {
            let f = s.visibleFrame();
            x = x.clamp(f.origin.x + 4.0, f.origin.x + f.size.width - width - 4.0);
            y = y.clamp(f.origin.y + 4.0, f.origin.y + f.size.height - h);
        }
        self.panel.setFrame_display(
            NSRect::new(NSPoint::new(x.round(), y.round()), NSSize::new(width, h)),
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
