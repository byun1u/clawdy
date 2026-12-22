//! The user's settings in `UserDefaults` (domain `io.github.byun1u.clawdy`): where Clawdy lives,
//! the Dock's side (docs/macos.md §1), the pet theme and the language. The first run stores the default
//! (`placement::DEFAULT_PLACE`: next to the Dock); after that the user's choice is kept. A `notch`
//! saved by an earlier build is read as no choice: the default again. Values are plain
//! strings, so they can be set from a terminal:
//! `defaults write io.github.byun1u.clawdy place dock` (the app picks it up within 5 s).

use objc2_foundation::{NSString, NSUserDefaults};

use clawdy_core::i18n::Language;

use crate::placement::{self, Choice, PlaceKind, Side};

const PLACE: &str = "place";
const DOCK_SIDE: &str = "dockSide";
const THEME: &str = "theme";
const LANGUAGE: &str = "language";
const LOGIN_ASKED: &str = "loginItemSet";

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
        PlaceKind::TopBar => "topbar",
        PlaceKind::Dock => "dock",
    }
}

pub fn parse_place(s: &str) -> Option<PlaceKind> {
    match s {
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

/// The saved choice; on the first run the default, saved.
pub fn load() -> Choice {
    let place = match get(PLACE).as_deref().and_then(parse_place) {
        Some(p) => p,
        None => {
            let p = placement::DEFAULT_PLACE;
            set(PLACE, place_name(p));
            p
        }
    };
    Choice {
        place,
        // right of the Dock's icons (below on a side Dock)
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

/// Start at login was switched on once (`app::start_at_login_once`): from then on it is the
/// user's, whatever it is set to.
pub fn login_item_set() -> bool {
    get(LOGIN_ASKED).is_some()
}

pub fn mark_login_item_set() {
    set(LOGIN_ASKED, "yes");
}

pub fn set_place(p: PlaceKind) {
    set(PLACE, place_name(p));
}

/// The Dock's side (the top bar has none: the pet is always next to the status icons).
pub fn set_dock_side(s: Side) {
    set(
        DOCK_SIDE,
        match s {
            Side::Left => "left",
            Side::Right => "right",
        },
    );
}
