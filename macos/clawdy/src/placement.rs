//! Where the pet lives (docs/macos.md §1–4 and the step 0b rules): one pure function from what the
//! system reported (plain values, in points) to frames. No AppKit here, so it is unit-tested with
//! a table of Macs and displays; `screens.rs` fills the values in.
//!
//! Coordinates are AppKit global points: origin at the bottom left of the main display, y up.

use clawdy_core::anim::{COMPACT, FULL, WIDEST};
use clawdy_core::fit::pet_size;

/// Space kept between the pet and the status items, app menus or Dock icons.
pub const GAP: f64 = 4.0;
/// A bottom Dock's glass ends this far above the screen's bottom edge, whatever its size
/// (measured on macOS 27: 11 px at scale 2 with tilesize 24, 40 and 64). The pet stands there,
/// on the line where the Dock starts (the user's choice), sized from the icons' line.
pub const DOCK_FLOOR: f64 = 5.5;
/// Rule 9: a bar thicker than this is an odd reading.
const MAX_BAR: f64 = 60.0;
/// A Dock's thickness when only its preferences are known (auto-hidden): icons plus padding.
/// An estimate, to check against the visible frame on the Mac.
const DOCK_PADDING: f64 = 16.0;
/// Dock icons along the Dock (measured with AX on the M1, tilesize 40): each tile takes
/// tilesize + 2, a separator 0.4725 × tilesize, and the list has 2.55 pt at each end.
pub const DOCK_TILE_GAP: f64 = 2.0;
const DOCK_SEPARATOR: f64 = 0.4725;
pub const DOCK_ENDS: f64 = 5.1;
/// A bottom Dock's strip is its icons + this (tilesize 16, 28, 40 on the M1: 36, 48, 60 pt).
const DOCK_STRIP_EXTRA: f64 = 20.0;
/// A Dock too long for the display stops this far from each edge (M1: tilesize 64+ → 41..1399).
const DOCK_MARGIN: f64 = 41.0;

/// A rectangle in AppKit global points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn max_x(&self) -> f64 {
        self.x + self.w
    }
    pub fn max_y(&self) -> f64 {
        self.y + self.h
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }
}

impl std::fmt::Display for Rect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}x{} at ({}, {})", self.w, self.h, self.x, self.y)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockEdge {
    Bottom,
    Left,
    Right,
}

/// What `NSScreen` reports for one display.
#[derive(Clone, Copy, Debug, Default)]
pub struct Geometry {
    pub frame: Rect,
    pub visible: Rect,
    pub scale: f64,
    pub safe_top: f64,
    pub aux_left: Rect,
    pub aux_right: Rect,
    pub builtin: bool,
    pub main: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Screen {
    pub name: String,
    pub display_id: u32,
    pub builtin: bool,
    pub main: bool,
    pub frame: Rect,
    pub visible: Rect,
    pub scale: f64,
    pub safe_top: f64,
    pub aux_left: Rect,
    pub aux_right: Rect,
    /// The camera housing (rule 2: safe top and both auxiliary areas), else None.
    pub notch: Option<Rect>,
    /// `frame.maxY - visibleFrame.maxY` (rule 3); 0 when the menu bar hides itself.
    pub menu_bar_h: f64,
    /// The Dock's strip from frame vs visible frame (rule 5), when it is on this display.
    pub dock: Option<(DockEdge, f64)>,
}

impl Screen {
    pub fn from_geometry(g: Geometry) -> Screen {
        let (frame, visible) = (g.frame, g.visible);
        let notch =
            (g.safe_top > 0.0 && !g.aux_left.is_empty() && !g.aux_right.is_empty()).then(|| Rect {
                x: g.aux_left.max_x(),
                y: frame.max_y() - g.safe_top,
                w: g.aux_right.x - g.aux_left.max_x(),
                h: g.safe_top,
            });
        let bottom = visible.y - frame.y;
        let left = visible.x - frame.x;
        let right = frame.max_x() - visible.max_x();
        let dock = if bottom > 0.0 {
            Some((DockEdge::Bottom, bottom))
        } else if left > 0.0 {
            Some((DockEdge::Left, left))
        } else if right > 0.0 {
            Some((DockEdge::Right, right))
        } else {
            None
        };
        Screen {
            builtin: g.builtin,
            main: g.main,
            frame,
            visible,
            scale: g.scale,
            safe_top: g.safe_top,
            aux_left: g.aux_left,
            aux_right: g.aux_right,
            notch,
            menu_bar_h: frame.max_y() - visible.max_y(),
            dock,
            ..Screen::default()
        }
    }

    /// The pet in the menu bar: standing on the icons' line (`menu_ground`).
    pub fn top_bar_pet(&self) -> Pet {
        Pet::menu_bar(self.menu_bar_h, self.scale)
    }

    /// The pet beside the Dock (§4): on a bottom Dock sized from the icons' line, on a side
    /// Dock the whole frame across the strip. As on Windows (PROTOCOL §5.4) at most the
    /// display's scale in pixels per cell, the full pet first at each scale: the full art at
    /// 2 px beats the compact one blown up to 3 px.
    pub fn dock_pet(&self, tile: f64) -> Option<Pet> {
        let (edge, t) = self.dock?;
        Some(match edge {
            DockEdge::Bottom => Pet::on_ground(t - dock_ground(t, tile), self.scale, 1.0),
            _ => Pet::fit(t, self.scale, false, 1.0),
        })
    }
}

/// The Dock's preferences (rule 5), as `defaults read com.apple.dock` shows them.
#[derive(Clone, Debug, Default)]
pub struct DockPrefs {
    pub orientation: String,
    pub tile_size: f64,
    pub autohide: bool,
    pub magnification: bool,
    /// The magnified icon size (`largesize`, points).
    pub large_size: f64,
}

impl DockPrefs {
    /// How far from the screen edge the mouse still magnifies the Dock: its strip, plus what
    /// the magnified icons rise above it (the mouse on a magnified icon's top keeps the Dock
    /// magnified, M1, macOS 27.3) and a margin.
    pub fn hover_depth(&self, strip: f64) -> f64 {
        if self.magnification {
            strip + (self.large_size - self.tile_size).max(0.0) + 8.0
        } else {
            strip
        }
    }
}

/// The Dock icons' length along the Dock, from what the preferences and running apps say.
pub fn dock_length(tile: f64, tiles: usize, separators: usize) -> f64 {
    tiles as f64 * (tile + DOCK_TILE_GAP) + separators as f64 * DOCK_SEPARATOR * tile + DOCK_ENDS
}

/// The Dock icons' bottom above the screen's bottom edge in a bottom Dock strip `strip` high:
/// the icons sit centred on the Dock (2 pt above the strip's middle) and their art ends at about
/// 0.41 × tilesize below the centre (M1, tilesize 40: icons end 15.5 pt above the edge).
pub fn dock_ground(strip: f64, tile: f64) -> f64 {
    (strip / 2.0 + 2.0 - 0.41 * tile).max(0.0).round()
}

/// The menu bar's ground line above its bottom edge: the status icons and the clock sit centred
/// in the bar, about 17.5 pt tall, and the pet's feet stand where they end, not on the bar's
/// edge. Measured on the M1 (macOS 27.3, 30 pt bar): icons and clock from 6.5 to 24 pt below
/// the top, so their bottom is 6 pt above the bar's bottom edge.
pub fn menu_ground(bar_h: f64) -> f64 {
    (bar_h / 2.0 - 9.0).max(0.0).round()
}

/// Empty art rows under the feet at the bottom of every frame (full and compact atlases).
fn rows_below_feet(compact: bool) -> i32 {
    if compact { 1 } else { 2 }
}

/// Rows above the head that may be cut by the bar's top edge (PROTOCOL §5.4: 3 empty rows;
/// in the atlases only the peaks of jumps and, New Year, the pompom's top row use them).
const CUT_ROWS: i32 = 3;

/// The pet's size on a bar: full or compact, pixels per art cell, and its frame in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pet {
    pub compact: bool,
    pub px: i32,
    pub w: f64,
    pub h: f64,
    /// How far the frame reaches under the feet (its empty bottom rows), in points: the frame's
    /// bottom goes this much below the ground line.
    pub below: f64,
    /// The room every animation needs along the bar (the widest clip), in points.
    pub room: f64,
}

impl Pet {
    /// In the menu bar or a notch ear: feet on the icons' line (`menu_ground`), the biggest pet
    /// whose body fits up to the bar's top (up to `CUT_ROWS` cut), at most 1 pt per cell.
    /// In the menu bar or a notch ear: nothing cut above the head in either theme (the jump
    /// peaks and the New Year pompom use the top rows), standing up to 3 pt below the icons'
    /// line to keep the size (the user's choice: the whole frame in the bar).
    pub fn menu_bar(bar_h: f64, scale: f64) -> Pet {
        Pet::sized(bar_h - menu_ground(bar_h), scale, 1.0, 0, 3.0)
    }

    /// Feet on a ground line with `band` points above it: the biggest pet whose body fits (up
    /// to `CUT_ROWS` cut above the head), at most `max_pt` points per cell.
    pub fn on_ground(band: f64, scale: f64, max_pt: f64) -> Pet {
        Pet::sized(band, scale, max_pt, CUT_ROWS, 0.0)
    }

    /// `on_ground` with `cut` rows allowed above the head, and up to `slack` points of standing
    /// lower than the ground line to keep a size.
    fn sized(band: f64, scale: f64, max_pt: f64, cut: i32, slack: f64) -> Pet {
        let band_pt = band;
        let band = (band * scale).round() as i32;
        let cap = (max_pt * scale).round().max(1.0) as i32;
        for px in (1..=cap).rev() {
            for compact in [false, true] {
                let (cw, ch) = if compact { COMPACT } else { FULL };
                let need = (ch - cut - rows_below_feet(compact)) * px;
                let lower = (need - band).max(0) as f64 / scale;
                if lower <= slack {
                    return Pet {
                        compact,
                        px,
                        w: (cw * px) as f64 / scale,
                        h: (ch * px) as f64 / scale,
                        below: (rows_below_feet(compact) * px) as f64 / scale + lower,
                        room: widest(compact, px, scale),
                    };
                }
            }
        }
        Pet::fit(band_pt, scale, true, max_pt)
    }

    /// The frame's bottom in a bar `bar_h` high, from the bar's bottom edge.
    pub fn bottom_in(&self, bar_h: f64) -> f64 {
        menu_ground(bar_h) - self.below
    }

    /// PROTOCOL §5.4 counted in pixels: the biggest pet for a bar `thickness` points thick, at
    /// most `max_pt` points per art cell.
    pub fn fit(thickness: f64, scale: f64, horizontal: bool, max_pt: f64) -> Pet {
        let px_cap = (max_pt * scale).round().max(1.0) as i32;
        let (compact, px) = pet_size((thickness * scale).round() as i32, horizontal, px_cap);
        let (cw, ch) = if compact { COMPACT } else { FULL };
        Pet {
            compact,
            px,
            w: (cw * px) as f64 / scale,
            h: (ch * px) as f64 / scale,
            below: 0.0,
            room: widest(compact, px, scale),
        }
    }
}

/// The widest clip in points for a pet of this size (`core::anim::WIDEST`).
fn widest(compact: bool, px: i32, scale: f64) -> f64 {
    ((if compact { WIDEST.1 } else { WIDEST.0 }) * px) as f64 / scale
}

/// Which way from the notch or the Dock icons. On a side Dock: Left = above the icons, Right =
/// below them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceKind {
    Notch,
    TopBar,
    Dock,
}

/// The user's settings: the place and a side for each place that has one.
#[derive(Clone, Copy, Debug)]
pub struct Choice {
    pub place: PlaceKind,
    pub notch_side: Side,
    pub dock_side: Side,
}

/// Everything read from the system besides the screens.
#[derive(Clone, Debug, Default)]
pub struct Readings {
    pub screens: Vec<Screen>,
    pub dock: DockPrefs,
    /// Left edge of the status items on the main display (x), when it could be read.
    pub status_left: Option<f64>,
    /// Right edge of the frontmost app's menus (x), with Accessibility permission only.
    pub menus_right: Option<f64>,
    /// The Dock icons' extent along the Dock (x on a bottom Dock, y on a side one), from AX.
    pub dock_icons: Option<(f64, f64)>,
    /// The icons' real size from AX (a tile's width − 2): smaller than the setting when macOS
    /// shrinks a Dock that would not fit the display.
    pub dock_icon: Option<f64>,
    /// Tiles in the Dock (kept apps, running apps that are not kept, folders, Trash) and its
    /// separators, for an estimate without AX.
    pub dock_tiles: usize,
    pub dock_separators: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placed {
    /// The ear beside the notch; `panel` covers the notch and the ear (a black shape).
    Notch {
        side: Side,
        panel: Rect,
    },
    /// A panel in the menu bar's free space.
    TopBar,
    /// No room or no reading: an `NSStatusItem` of fixed width (macOS places it).
    StatusItem,
    Dock {
        edge: DockEdge,
        side: Side,
    },
}

/// Why the pet is not where the user chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The chosen place does not exist on this Mac right now (no notch, lid closed, no Dock).
    Unavailable,
    /// Both notch ears would cover status items or app menus.
    EarsTaken,
    /// The free space is narrower than the pet.
    NoRoom,
    /// The status items' edge could not be read (rule 6).
    NoStatusEdge,
    /// A reading made no sense (rule 9).
    Odd(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub place: Placed,
    /// Index into `Readings::screens`.
    pub screen: usize,
    /// Where the pet may stand and walk (empty for a status item).
    pub zone: Rect,
    /// The pet's bottom left corner at home.
    pub home: (f64, f64),
    /// The pet hops along y (side Dock) instead of walking along x.
    pub vertical: bool,
    pub pet: Pet,
    /// Set when the pet is not where the user chose, with the reason.
    pub fallback: Option<Why>,
    /// Dock: the icons' extent along the Dock and an icon's size (for the side Dock's scenes).
    pub icons: Option<(f64, f64, f64)>,
}

/// The places Settings offers: the notch only on a Mac with a notch (on its built-in display).
pub fn offered(screens: &[Screen]) -> Vec<PlaceKind> {
    let notch = screens.iter().any(|s| s.builtin && s.notch.is_some());
    let mut out = Vec::new();
    if notch {
        out.push(PlaceKind::Notch);
    }
    out.extend([PlaceKind::TopBar, PlaceKind::Dock]);
    out
}

/// The Dock's sides Settings may offer now: those with room for every animation (a side without
/// it is not offered, and a chosen one falls back).
pub fn dock_sides(r: &Readings) -> Vec<Side> {
    [Side::Left, Side::Right]
        .into_iter()
        .filter(|&side| {
            matches!(dock(r, side), Ok(Layout { place: Placed::Dock { side: s, .. }, .. }) if s == side)
        })
        .collect()
}

/// First run: next to the notch on a Mac with a notch, else the top bar.
pub fn default_place(screens: &[Screen]) -> PlaceKind {
    offered(screens)[0]
}

/// Where the pet goes now. Falls back as docs/macos.md §1 says: a place that is not available
/// right now → the top bar; no room or odd readings → the status item, which always works.
pub fn layout(r: &Readings, c: Choice) -> Layout {
    let main = r.screens.iter().position(|s| s.main).unwrap_or(0);
    let placed = match c.place {
        PlaceKind::Notch => notch(r, c.notch_side),
        PlaceKind::TopBar => Err(None),
        PlaceKind::Dock => dock(r, c.dock_side),
    };
    match placed {
        Ok(l) => l,
        Err(why) => {
            // Settings says why the chosen place is not used: its own reason comes first
            let mut l = top_bar(r, main);
            if why.is_some() {
                l.fallback = why;
            }
            l
        }
    }
}

/// A status item on `screen`, with a reason.
fn status_item(r: &Readings, screen: usize, why: Why) -> Layout {
    let pet = r.screens.get(screen).map_or(Pet::menu_bar(24.0, 2.0), |s| {
        // as high as the bar; with no reading, 24 pt as macOS 15 draws it
        let bar = if s.menu_bar_h > 0.0 && s.menu_bar_h <= MAX_BAR {
            s.menu_bar_h
        } else {
            24.0
        };
        Pet::menu_bar(bar, s.scale.max(1.0))
    });
    Layout {
        place: Placed::StatusItem,
        screen,
        zone: Rect::default(),
        home: (0.0, 0.0),
        vertical: false,
        pet,
        fallback: Some(why),
        icons: None,
    }
}

fn odd_screen(s: &Screen) -> Option<&'static str> {
    if s.frame.is_empty() || s.scale <= 0.0 {
        Some("display size")
    } else {
        None
    }
}

/// §2: the free space between the app menus and the status items, home next to the status items.
fn top_bar(r: &Readings, screen: usize) -> Layout {
    let Some(s) = r.screens.get(screen) else {
        return status_item(r, screen, Why::Odd("no display"));
    };
    if let Some(odd) = odd_screen(s) {
        return status_item(r, screen, Why::Odd(odd));
    }
    if s.menu_bar_h <= 0.0 {
        // the menu bar hides itself: a status item shows and hides with it
        return status_item(r, screen, Why::Odd("menu bar hidden"));
    }
    if s.menu_bar_h > MAX_BAR {
        return status_item(r, screen, Why::Odd("menu bar thicker than 60 pt"));
    }
    let Some(status_left) = r.status_left else {
        return status_item(r, screen, Why::NoStatusEdge);
    };
    let pet = s.top_bar_pet();
    let f = s.frame;
    // without the app menus' edge (no Accessibility), keep to the right half (§2)
    let left = r.menus_right.map_or(f.x + f.w / 2.0, |m| m + GAP).max(f.x);
    let right = (status_left - GAP).min(f.max_x());
    if right - left < pet.w {
        return status_item(r, screen, Why::NoRoom);
    }
    let strip = Rect {
        x: left,
        y: f.max_y() - s.menu_bar_h,
        w: right - left,
        h: s.menu_bar_h,
    };
    Layout {
        place: Placed::TopBar,
        screen,
        zone: strip,
        home: (right - pet.w, strip.y + pet.bottom_in(strip.h)),
        vertical: false,
        pet,
        fallback: None,
        icons: None,
    }
}

fn other(side: Side) -> Side {
    match side {
        Side::Left => Side::Right,
        Side::Right => Side::Left,
    }
}

/// §3: an ear beside the notch on the built-in display.
fn notch(r: &Readings, side: Side) -> Result<Layout, Option<Why>> {
    let Some((i, s)) = r
        .screens
        .iter()
        .enumerate()
        .find(|(_, s)| s.builtin && s.notch.is_some())
    else {
        return Err(Some(Why::Unavailable)); // no notch, or the lid is closed
    };
    let Some(n) = s.notch else {
        return Err(Some(Why::Unavailable));
    };
    if odd_screen(s).is_some() || n.w <= 0.0 || n.w > s.frame.w / 2.0 || n.h > MAX_BAR {
        return Err(Some(Why::Odd("notch size")));
    }
    let pet = Pet::menu_bar(n.h, s.scale);
    let ear_w = pet.w + GAP;
    let ear = |side: Side| match side {
        Side::Right => Rect {
            x: n.max_x(),
            w: ear_w,
            ..n
        },
        Side::Left => Rect {
            x: n.x - ear_w,
            w: ear_w,
            ..n
        },
    };
    // An ear stays inside its auxiliary area and off the status items or app menus (§3). Those
    // are in the main display's menu bar: they matter when the notched display is the main one.
    let free = |side: Side| {
        let e = ear(side);
        match side {
            Side::Right => {
                e.max_x() <= s.aux_right.max_x()
                    && !(s.main && r.status_left.is_some_and(|x| x < e.max_x()))
            }
            Side::Left => {
                e.x >= s.aux_left.x && !(s.main && r.menus_right.is_some_and(|x| x > e.x))
            }
        }
    };
    let Some(side) = [side, other(side)].into_iter().find(|&sd| free(sd)) else {
        return Err(Some(Why::EarsTaken));
    };
    let e = ear(side);
    let panel = Rect {
        x: n.x.min(e.x),
        w: n.w + ear_w,
        ..n
    };
    // home: next to the notch, half the gap from its edge
    let home_x = match side {
        Side::Right => e.x + GAP / 2.0,
        Side::Left => e.max_x() - GAP / 2.0 - pet.w,
    };
    Ok(Layout {
        place: Placed::Notch { side, panel },
        screen: i,
        zone: e,
        home: (home_x, e.y + pet.bottom_in(e.h)),
        vertical: false,
        pet,
        fallback: None,
        icons: None,
    })
}

/// §4: beside the Dock's icons, on the display that has the Dock.
fn dock(r: &Readings, side: Side) -> Result<Layout, Option<Why>> {
    let found = r
        .screens
        .iter()
        .enumerate()
        .find_map(|(i, s)| s.dock.map(|d| (i, s, d)));
    let (i, s, (edge, thickness)) = match found {
        Some(f) => f,
        None if r.dock.autohide => {
            // auto-hidden: no strip in the visible frame; estimate from the preferences
            let i = r.screens.iter().position(|s| s.main).unwrap_or(0);
            let Some(s) = r.screens.get(i) else {
                return Err(Some(Why::Odd("no display")));
            };
            let edge = match r.dock.orientation.as_str() {
                "left" => DockEdge::Left,
                "right" => DockEdge::Right,
                _ => DockEdge::Bottom,
            };
            (i, s, (edge, r.dock.tile_size + DOCK_PADDING))
        }
        None => return Err(Some(Why::Unavailable)),
    };
    if odd_screen(s).is_some() {
        return Err(Some(Why::Odd("display size")));
    }
    let f = s.frame;
    let vertical = edge != DockEdge::Bottom;
    let across = if vertical { f.w } else { f.h };
    if thickness <= 0.0 || thickness > across / 3.0 {
        return Err(Some(Why::Odd("Dock thickness")));
    }
    // The icons' real size: from AX, else the setting, never more than the strip allows (the
    // strip is the icons + 20 pt up to tilesize 40, measured on the M1).
    let tile = r
        .dock_icon
        .unwrap_or_else(|| r.dock.tile_size.min(thickness - DOCK_STRIP_EXTRA));
    // the icons along the Dock: AX frames, else an estimate centred on the display
    let (lo, hi) = match r.dock_icons {
        Some(e) => e,
        None => {
            if r.dock_tiles == 0 || tile <= 0.0 {
                return Err(Some(Why::Odd("Dock size unknown")));
            }
            let (start, size) = if vertical { (f.y, f.h) } else { (f.x, f.w) };
            // macOS keeps a full Dock DOCK_MARGIN from each display edge, shrinking its icons
            let len =
                dock_length(tile, r.dock_tiles, r.dock_separators).min(size - 2.0 * DOCK_MARGIN);
            let mid = start + size / 2.0;
            (mid - len / 2.0, mid + len / 2.0)
        }
    };
    let ground = dock_ground(thickness, tile);
    let pet = if vertical {
        Pet::fit(thickness, s.scale, false, 1.0)
    } else {
        Pet::on_ground(thickness - ground, s.scale, 1.0)
    };
    // every animation must fit beside the icons: the widest clip along a bottom Dock, two pets
    // (a hop) along a side one; else the side is not offered (`dock_sides`)
    let need = if vertical { 2.0 * pet.h } else { pet.room };
    let pet_len = if vertical { pet.h } else { pet.w };
    // the free range along the Dock; a side Dock stops below the menu bar
    let (start, end) = if vertical {
        (f.y, f.max_y() - s.menu_bar_h.max(0.0))
    } else {
        (f.x, f.max_x())
    };
    // Side::Left = before the icons: left of them, or above them on a side Dock (higher y)
    let range = |sd: Side| -> (f64, f64) {
        match (sd, vertical) {
            (Side::Left, false) => (start, lo - GAP),
            (Side::Right, false) => (hi + GAP, end),
            (Side::Left, true) => (hi + GAP, end),
            (Side::Right, true) => (start, lo - GAP),
        }
    };
    let Some(side) = [side, other(side)]
        .into_iter()
        .find(|&sd| range(sd).1 - range(sd).0 >= need)
    else {
        return Err(Some(Why::NoRoom));
    };
    let (a, b) = range(side);
    // home: beside a bottom Dock at the zone's far end (the screen's edge), as on the Windows
    // taskbar (next to the tray, or the taskbar's left end); beside a side Dock at the bottom
    // of the zone, as on a vertical Windows taskbar (PROTOCOL §5.4; above the icons that is
    // next to them, below them the screen's bottom)
    let home_along = match (side, vertical) {
        (Side::Right, false) => b - pet_len,
        (Side::Left, false) | (_, true) => a,
    };
    let (zone, home) = match edge {
        DockEdge::Bottom => (
            Rect {
                x: a,
                y: f.y,
                w: b - a,
                h: thickness,
            },
            // feet where the Dock's glass ends at the bottom, on the pixel grid
            (
                home_along,
                f.y + (DOCK_FLOOR * s.scale).round() / s.scale - pet.below,
            ),
        ),
        DockEdge::Left | DockEdge::Right => {
            let x = if edge == DockEdge::Left {
                f.x
            } else {
                f.max_x() - thickness
            };
            (
                Rect {
                    x,
                    y: a,
                    w: thickness,
                    h: b - a,
                },
                (x + (thickness - pet.w) / 2.0, home_along),
            )
        }
    };
    Ok(Layout {
        place: Placed::Dock { edge, side },
        screen: i,
        zone,
        home,
        vertical,
        pet,
        fallback: None,
        icons: Some((lo, hi, tile)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    /// A display as `NSScreen` reports it: size, scale, menu bar, Dock strip, notch.
    struct Mac {
        w: f64,
        h: f64,
        scale: f64,
        menu: f64,
        dock: Option<(DockEdge, f64)>,
        /// (safe top, notch width): the auxiliary areas are the rest of the top strip
        notch: Option<(f64, f64)>,
        builtin: bool,
        main: bool,
    }

    impl Mac {
        fn screen(&self) -> Screen {
            let frame = rect(0.0, 0.0, self.w, self.h);
            let mut visible = rect(0.0, 0.0, self.w, self.h - self.menu);
            match self.dock {
                Some((DockEdge::Bottom, t)) => {
                    visible.y = t;
                    visible.h -= t;
                }
                Some((DockEdge::Left, t)) => {
                    visible.x = t;
                    visible.w -= t;
                }
                Some((DockEdge::Right, t)) => visible.w -= t,
                None => {}
            }
            let (safe_top, aux_left, aux_right) = match self.notch {
                Some((top, nw)) => {
                    let side = (self.w - nw) / 2.0;
                    (
                        top,
                        rect(0.0, self.h - top, side, top),
                        rect(side + nw, self.h - top, side, top),
                    )
                }
                None => (0.0, Rect::default(), Rect::default()),
            };
            Screen::from_geometry(Geometry {
                frame,
                visible,
                scale: self.scale,
                safe_top,
                aux_left,
                aux_right,
                builtin: self.builtin,
                main: self.main,
            })
        }
    }

    fn mac(w: f64, h: f64, menu: f64) -> Mac {
        Mac {
            w,
            h,
            scale: 2.0,
            menu,
            dock: Some((DockEdge::Bottom, 60.0)),
            notch: None,
            builtin: true,
            main: true,
        }
    }

    /// Our MacBook Air M1, macOS 27.3, "Looks like" 1440×900 (measured, docs/macos.md step 0).
    fn m1() -> Mac {
        mac(1440.0, 900.0, 30.0)
    }

    /// MacBook Air M5 13.6", 1470×956: safe top 32, notch ≈ 179 (boring.notch#1760).
    fn air_m5() -> Mac {
        Mac {
            notch: Some((32.0, 179.0)),
            ..mac(1470.0, 956.0, 32.0)
        }
    }

    fn external() -> Mac {
        Mac {
            builtin: false,
            scale: 1.0,
            ..mac(2560.0, 1440.0, 24.0)
        }
    }

    fn readings(screens: Vec<Screen>) -> Readings {
        Readings {
            screens,
            dock: DockPrefs {
                orientation: "bottom".into(),
                tile_size: 40.0,
                autohide: false,
                magnification: true,
                large_size: 64.0,
            },
            status_left: Some(1100.0),
            menus_right: None,
            dock_icons: Some((500.0, 940.0)),
            dock_tiles: 11,
            dock_separators: 1,
            dock_icon: None,
        }
    }

    fn choice(place: PlaceKind) -> Choice {
        Choice {
            place,
            notch_side: Side::Right,
            dock_side: Side::Right,
        }
    }

    #[test]
    fn places_offered_and_default_follow_the_notch() {
        let m1 = vec![m1().screen()];
        assert_eq!(offered(&m1), vec![PlaceKind::TopBar, PlaceKind::Dock]);
        assert_eq!(default_place(&m1), PlaceKind::TopBar);
        let m5 = vec![air_m5().screen()];
        assert_eq!(
            offered(&m5),
            vec![PlaceKind::Notch, PlaceKind::TopBar, PlaceKind::Dock]
        );
        assert_eq!(default_place(&m5), PlaceKind::Notch);
        // an external display never offers the notch
        assert_eq!(default_place(&[external().screen()]), PlaceKind::TopBar);
    }

    #[test]
    fn pet_sizes_on_known_bars() {
        // M1, macOS 27: 30 pt bar, the icons' line 6 pt up; the whole compact frame at 2 px
        // (28 pt) fits when it stands 3 pt lower: frame from 2 to 30 pt, nothing cut
        assert_eq!(menu_ground(30.0), 6.0);
        let p = m1().screen().top_bar_pet();
        assert_eq!(
            (p.compact, p.px, p.w, p.h, p.below),
            (true, 2, 39.0, 28.0, 4.0)
        );
        assert_eq!(p.bottom_in(30.0), 2.0);
        assert_eq!(p.bottom_in(30.0) + p.h, 30.0);
        // a 24 pt bar (macOS 15 look): ground 3, 21 pt = 42 px → full at 1 px per cell
        let p = mac(1440.0, 900.0, 24.0).screen().top_bar_pet();
        assert_eq!((p.compact, p.px, p.w, p.h), (false, 1, 26.0, 19.0));
        // Dock strip 60 pt, tilesize 40: icons end 16 pt up, 44 pt = 88 px above → the full pet
        // at 2 px (the display's scale, like Windows at 150 %): (38 - 3 - 2) × 2 = 66 px
        assert_eq!(dock_ground(60.0, 40.0), 16.0);
        let p = m1().screen().dock_pet(40.0).unwrap();
        assert_eq!((p.compact, p.px, p.w, p.below), (false, 2, 52.0, 2.0));
        // the M1's Dock measured with AX: 22 apps + Downloads + Trash, 1 separator = 1032 pt
        assert!((dock_length(40.0, 24, 1) - 1032.0).abs() < 0.1);
        // non-Retina external display, 24 px bar: the smallest pet, never nothing
        let p = external().screen().top_bar_pet();
        assert_eq!((p.compact, p.px), (true, 1));
    }

    #[test]
    fn top_bar_sits_left_of_the_status_items() {
        let r = readings(vec![m1().screen()]);
        let l = layout(&r, choice(PlaceKind::TopBar));
        assert_eq!(l.place, Placed::TopBar);
        assert_eq!(l.fallback, None);
        // no Accessibility: the right half, up to the status items
        assert_eq!(l.zone, rect(720.0, 870.0, 376.0, 30.0));
        assert_eq!(l.home, (1096.0 - 39.0, 872.0));
        // with Accessibility the zone starts after the app menus
        let r = Readings {
            menus_right: Some(400.0),
            ..r
        };
        assert_eq!(layout(&r, choice(PlaceKind::TopBar)).zone.x, 404.0);
    }

    #[test]
    fn top_bar_falls_back_to_a_status_item() {
        let r = readings(vec![m1().screen()]);
        // the status items' edge unknown (rule 6)
        let unknown = Readings {
            status_left: None,
            ..r.clone()
        };
        let l = layout(&unknown, choice(PlaceKind::TopBar));
        assert_eq!(
            (l.place, l.fallback),
            (Placed::StatusItem, Some(Why::NoStatusEdge))
        );
        // app menus reach the status items
        let full = Readings {
            menus_right: Some(1090.0),
            ..r
        };
        let l = layout(&full, choice(PlaceKind::TopBar));
        assert_eq!(
            (l.place, l.fallback),
            (Placed::StatusItem, Some(Why::NoRoom))
        );
        // auto-hidden menu bar, odd thickness
        for (menu, why) in [
            (0.0, "menu bar hidden"),
            (80.0, "menu bar thicker than 60 pt"),
        ] {
            let r = readings(vec![mac(1440.0, 900.0, menu).screen()]);
            let l = layout(&r, choice(PlaceKind::TopBar));
            assert_eq!(
                (l.place, l.fallback),
                (Placed::StatusItem, Some(Why::Odd(why)))
            );
        }
    }

    #[test]
    fn notch_ear_beside_the_camera() {
        let r = readings(vec![air_m5().screen()]);
        let l = layout(&r, choice(PlaceKind::Notch));
        let n = r.screens[0].notch.unwrap();
        assert_eq!(n, rect(645.5, 924.0, 179.0, 32.0));
        // 32 pt, ground 7 → 25 pt = 50 px → compact at 2 px; ear = pet + 4 pt
        assert_eq!((l.pet.compact, l.pet.px, l.pet.w), (true, 2, 39.0));
        let Placed::Notch { side, panel } = l.place else {
            panic!("{l:?}")
        };
        assert_eq!(side, Side::Right);
        assert_eq!(panel, rect(645.5, 924.0, 179.0 + 43.0, 32.0));
        assert_eq!(l.zone, rect(824.5, 924.0, 43.0, 32.0));
        assert_eq!(l.home, (826.5, 928.0)); // the whole frame in the 32 pt ear: 4..32
    }

    #[test]
    fn notch_takes_the_other_ear_then_the_top_bar() {
        let r = readings(vec![air_m5().screen()]);
        // status items reach the right ear: the left one
        let right_taken = Readings {
            status_left: Some(830.0),
            menus_right: Some(300.0),
            ..r.clone()
        };
        let l = layout(&right_taken, choice(PlaceKind::Notch));
        assert!(matches!(
            l.place,
            Placed::Notch {
                side: Side::Left,
                ..
            }
        ));
        assert_eq!(l.zone, rect(602.5, 924.0, 43.0, 32.0));
        // both ears taken: the top bar, between the menus and the status items
        let both = Readings {
            status_left: Some(830.0),
            menus_right: Some(640.0),
            ..r.clone()
        };
        let l = layout(&both, choice(PlaceKind::Notch));
        assert_eq!(
            (l.place, l.fallback),
            (Placed::TopBar, Some(Why::EarsTaken))
        );
        assert_eq!(l.zone, rect(644.0, 924.0, 182.0, 32.0));
        // and with the menus reaching the status items there too: the status item, and the
        // reason given is still the notch's own
        let none = Readings {
            menus_right: Some(800.0),
            ..both
        };
        let l = layout(&none, choice(PlaceKind::Notch));
        assert_eq!(
            (l.place, l.fallback),
            (Placed::StatusItem, Some(Why::EarsTaken))
        );
        // left ear under the menus, right ear free: the right one even when Left was chosen
        let left_taken = Readings {
            status_left: Some(1200.0),
            menus_right: Some(1000.0),
            ..r
        };
        let c = Choice {
            notch_side: Side::Left,
            ..choice(PlaceKind::Notch)
        };
        assert!(matches!(
            layout(&left_taken, c).place,
            Placed::Notch {
                side: Side::Right,
                ..
            }
        ));
    }

    #[test]
    fn no_notch_or_lid_closed_uses_the_top_bar() {
        // the M1 has no notch
        let l = layout(&readings(vec![m1().screen()]), choice(PlaceKind::Notch));
        assert_eq!(
            (l.place, l.fallback),
            (Placed::TopBar, Some(Why::Unavailable))
        );
        // MacBook with the lid closed: only an external display is left
        let r = Readings {
            status_left: Some(2200.0),
            ..readings(vec![external().screen()])
        };
        let l = layout(&r, choice(PlaceKind::Notch));
        assert_eq!(
            (l.place, l.fallback),
            (Placed::TopBar, Some(Why::Unavailable))
        );
        // lid open, external display main: the ear still goes on the built-in display
        let mut m5 = air_m5();
        m5.main = false;
        let r = readings(vec![external().screen(), m5.screen()]);
        let l = layout(&r, choice(PlaceKind::Notch));
        assert_eq!(l.screen, 1);
        assert!(matches!(
            l.place,
            Placed::Notch {
                side: Side::Right,
                ..
            }
        ));
    }

    #[test]
    fn odd_notch_readings_fall_back() {
        // a "notch" wider than half the display
        let odd = Mac {
            notch: Some((32.0, 900.0)),
            ..mac(1470.0, 956.0, 32.0)
        };
        let l = layout(&readings(vec![odd.screen()]), choice(PlaceKind::Notch));
        assert_eq!(
            (l.place, l.fallback),
            (Placed::TopBar, Some(Why::Odd("notch size")))
        );
    }

    #[test]
    fn notched_macs_at_their_scalings() {
        // known and fixture values: (w, h, safe top, notch width)
        for (w, h, top, nw) in [
            (1470.0, 956.0, 32.0, 179.0),  // Air 13.6" M5 (boring.notch#1760)
            (1512.0, 982.0, 32.0, 186.0),  // Pro 14" (fixture, dmyersdev/claude-notch)
            (1512.0, 982.0, 34.0, 186.0),  // Pro 14" M2 Pro safe top (Apple forum 779268)
            (1280.0, 832.0, 32.0, 160.0),  // a smaller "Looks like": the notch shrinks in points
            (1710.0, 1112.0, 32.0, 208.0), // a larger "Looks like"
        ] {
            let m = Mac {
                notch: Some((top, nw)),
                ..mac(w, h, top)
            };
            let r = Readings {
                status_left: Some(w - 300.0),
                ..readings(vec![m.screen()])
            };
            let l = layout(&r, choice(PlaceKind::Notch));
            let Placed::Notch { panel, .. } = l.place else {
                panic!("{w}x{h}: {l:?}")
            };
            // the panel starts at the notch, the ear right after it, all in the top strip
            assert_eq!(panel.x, (w - nw) / 2.0, "{w}x{h}");
            assert_eq!(l.zone.x, (w + nw) / 2.0, "{w}x{h}");
            assert!(
                l.pet.h - l.pet.below <= top + 3.0,
                "{w}x{h}: pet {} tall",
                l.pet.h
            );
            assert!(l.home.1 >= h - top, "{w}x{h}: below the menu bar");
        }
    }

    #[test]
    fn dock_bottom_both_sides() {
        let r = readings(vec![m1().screen()]);
        let l = layout(&r, choice(PlaceKind::Dock));
        assert_eq!(
            l.place,
            Placed::Dock {
                edge: DockEdge::Bottom,
                side: Side::Right
            }
        );
        assert_eq!(l.zone, rect(944.0, 0.0, 496.0, 60.0));
        // at the zone's far end (as on Windows), feet where the glass ends (5.5)
        assert_eq!(l.home, (1440.0 - l.pet.w, 3.5));
        let left = Choice {
            dock_side: Side::Left,
            ..choice(PlaceKind::Dock)
        };
        let l = layout(&r, left);
        assert_eq!(l.zone, rect(0.0, 0.0, 496.0, 60.0));
        assert_eq!(l.home.0, 0.0);
    }

    #[test]
    fn dock_takes_the_other_side_then_the_top_bar() {
        let left = Choice {
            dock_side: Side::Left,
            ..choice(PlaceKind::Dock)
        };
        // icons reach the left edge: the right side
        let r = Readings {
            dock_icons: Some((10.0, 900.0)),
            ..readings(vec![m1().screen()])
        };
        assert!(matches!(
            layout(&r, left).place,
            Placed::Dock {
                side: Side::Right,
                ..
            }
        ));
        // a Dock across the whole display: no room, the top bar
        let r = Readings {
            dock_icons: Some((10.0, 1430.0)),
            ..r
        };
        let l = layout(&r, left);
        assert_eq!((l.place, l.fallback), (Placed::TopBar, Some(Why::NoRoom)));
    }

    #[test]
    fn side_dock_hops_above_or_below_the_icons() {
        let m = Mac {
            dock: Some((DockEdge::Left, 60.0)),
            ..m1()
        };
        let r = Readings {
            dock_icons: Some((200.0, 650.0)),
            ..readings(vec![m.screen()])
        };
        let above = Choice {
            dock_side: Side::Left,
            ..choice(PlaceKind::Dock)
        };
        let l = layout(&r, above);
        assert!(l.vertical);
        // above the icons, below the menu bar; home next to the icons
        assert_eq!(l.zone, rect(0.0, 654.0, 60.0, 870.0 - 654.0));
        assert_eq!(l.home.1, 654.0);
        // below: home at the bottom of the zone, as on a vertical Windows taskbar
        let l = layout(&r, choice(PlaceKind::Dock));
        assert_eq!(l.zone, rect(0.0, 0.0, 60.0, 196.0));
        assert_eq!(l.home.1, 0.0);
    }

    #[test]
    fn a_dock_too_long_for_the_display_is_kept_off_its_edges() {
        // tilesize 64 with 24 tiles would be 1600 pt: macOS shrinks it to 41..1399 (M1); the
        // strip was 77 pt there
        let m = Mac {
            dock: Some((DockEdge::Bottom, 77.0)),
            ..m1()
        };
        let mut r = Readings {
            dock_icons: None,
            dock_tiles: 24,
            ..readings(vec![m.screen()])
        };
        r.dock.tile_size = 64.0;
        // 41 pt left on each side: no room for the animations, so no Dock place at all
        assert!(dock_sides(&r).is_empty());
        let l = layout(&r, choice(PlaceKind::Dock));
        assert_eq!((l.place, l.fallback), (Placed::TopBar, Some(Why::NoRoom)));
        // with 20 tiles it is not shrunk (1212 pt), but 110 pt a side is less than the widest
        // clip (112 cells at 1 pt = 112): still no room
        r.dock_tiles = 20;
        assert!(dock_sides(&r).is_empty());
        // with 15 tiles (917 pt) both sides fit
        r.dock_tiles = 15;
        assert_eq!(dock_sides(&r), vec![Side::Left, Side::Right]);
        let l = layout(&r, choice(PlaceKind::Dock));
        assert_eq!(l.pet.room, 112.0);
        assert!((l.zone.x - (720.0 + 458.5 + GAP)).abs() < 0.5, "{}", l.zone);
    }

    #[test]
    fn dock_estimates_without_accessibility_or_when_hidden() {
        let r = Readings {
            dock_icons: None,
            ..readings(vec![m1().screen()])
        };
        let l = layout(&r, choice(PlaceKind::Dock));
        // no AX: 11 tiles × 42 + one separator + ends = 486 pt, centred on 1440
        assert_eq!(l.zone.x, 720.0 + 243.0 + GAP);
        // auto-hidden Dock: no strip in the visible frame, size from tilesize
        let hidden = Mac { dock: None, ..m1() };
        let mut r = Readings {
            dock_icons: None,
            ..readings(vec![hidden.screen()])
        };
        r.dock.autohide = true;
        let l = layout(&r, choice(PlaceKind::Dock));
        assert_eq!(l.zone.h, 56.0);
        // no Dock reading at all: the top bar
        r.dock.autohide = false;
        let l = layout(&r, choice(PlaceKind::Dock));
        assert_eq!(
            (l.place, l.fallback),
            (Placed::TopBar, Some(Why::Unavailable))
        );
    }
}
