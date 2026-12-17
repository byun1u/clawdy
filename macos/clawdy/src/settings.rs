//! The user's settings in `UserDefaults` (domain `io.github.byun1u.clawdy`): where Clawdy lives
//! and the side for each place (docs/macos.md §1). The first run stores the default for this
//! Mac (`placement::default_place`: the notch on a Mac with one, else the top bar); after that
//! the user's choice is kept. Values are plain strings, so they can be set from a terminal:
//! `defaults write io.github.byun1u.clawdy place dock` (the app picks it up within 5 s).

use objc2_foundation::{NSString, NSUserDefaults};

use clawdy_core::i18n::Language;

use crate::placement::{self, Choice, PlaceKind, Screen, Side};

const PLACE: &str = "place";
const NOTCH_SIDE: &str = "notchSide";
const DOCK_SIDE: &str = "dockSide";
const THEME: &str = "theme";
const LANGUAGE: &str = "language";

fn get(key: &str) -> Option<String> {
    NSUserDefaults::standardUserDefaults()
        .stringForKey(&NSString::from_str(key))
        .map(|s| s.to_string())
}

fn set(key: &str, value: &str) {
    unsafe {
        NSUserDefaults::standardUserDefaults()
            .setObject_forKey(Some(&NSString::from_str(value)), &NSString::from_str(key));
    }
}

fn place_name(p: PlaceKind) -> &'static str {
    match p {
        PlaceKind::Notch => "notch",
        PlaceKind::TopBar => "topbar",
        PlaceKind::Dock => "dock",
    }
}

pub fn parse_place(s: &str) -> Option<PlaceKind> {
    match s {
        "notch" => Some(PlaceKind::Notch),
        "topbar" => Some(PlaceKind::TopBar),
        "dock" => Some(PlaceKind::Dock),
        _ => None,
    }
}

pub fn parse_side(s: &str) -> Option<Side> {
    match s {
        "left" => Some(Side::Left),
        "right" => Some(Side::Right),
        _ => None,
    }
}

/// The saved choice; on the first run the default for this Mac (`screens` is read only then),
/// saved.
pub fn load(screens: impl FnOnce() -> Vec<Screen>) -> Choice {
    let place = match get(PLACE).as_deref().and_then(parse_place) {
        Some(p) => p,
        None => {
            let p = placement::default_place(&screens());
            set(PLACE, place_name(p));
            p
        }
    };
    Choice {
        place,
        // the right ear by default (§3); the Dock: right of the icons (below on a side Dock)
        notch_side: get(NOTCH_SIDE)
            .as_deref()
            .and_then(parse_side)
            .unwrap_or(Side::Right),
        dock_side: get(DOCK_SIDE)
            .as_deref()
            .and_then(parse_side)
            .unwrap_or(Side::Right),
    }
}

/// The pet theme setting (PROTOCOL §5.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Auto,
    Default,
    NewYear,
}

pub fn theme() -> Theme {
    match get(THEME).as_deref() {
        Some("default") => Theme::Default,
        Some("newyear") => Theme::NewYear,
        _ => Theme::Auto,
    }
}

pub fn set_theme(t: Theme) {
    set(
        THEME,
        match t {
            Theme::Auto => "auto",
            Theme::Default => "default",
            Theme::NewYear => "newyear",
        },
    );
}

/// The New Year look today: Automatic = from 15 December to 15 January (local date), as on
/// Windows.
pub fn new_year_now() -> bool {
    match theme() {
        Theme::Default => false,
        Theme::NewYear => true,
        Theme::Auto => {
            let now = unsafe { libc::time(std::ptr::null_mut()) };
            let mut tm: libc::tm = unsafe { std::mem::zeroed() };
            unsafe { libc::localtime_r(&now, &mut tm) };
            let (month, day) = (tm.tm_mon + 1, tm.tm_mday);
            (month == 12 && day >= 15) || (month == 1 && day <= 15)
        }
    }
}

pub fn language() -> Language {
    match get(LANGUAGE).as_deref() {
        Some("uk") => Language::Uk,
        Some("en") => Language::En,
        _ => Language::Auto,
    }
}

pub fn set_language(l: Language) {
    set(
        LANGUAGE,
        match l {
            Language::Auto => "auto",
            Language::Uk => "uk",
            Language::En => "en",
        },
    );
}

pub fn set_place(p: PlaceKind) {
    set(PLACE, place_name(p));
}

/// The side for a place (the top bar has none).
pub fn set_side(p: PlaceKind, s: Side) {
    let v = match s {
        Side::Left => "left",
        Side::Right => "right",
    };
    match p {
        PlaceKind::Notch => set(NOTCH_SIDE, v),
        PlaceKind::Dock => set(DOCK_SIDE, v),
        PlaceKind::TopBar => {}
    }
}
