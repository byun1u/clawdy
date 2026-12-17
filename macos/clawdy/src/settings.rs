//! The user's settings in `UserDefaults` (domain `io.github.byun1u.clawdy`): where Clawdy lives
//! and the side for each place (docs/macos.md §1). The first run stores the default for this
//! Mac (`placement::default_place`: the notch on a Mac with one, else the top bar); after that
//! the user's choice is kept. Values are plain strings, so they can be set from a terminal:
//! `defaults write io.github.byun1u.clawdy place dock` (the app picks it up within 5 s).

use objc2_foundation::{NSString, NSUserDefaults};

use crate::placement::{self, Choice, PlaceKind, Screen, Side};

const PLACE: &str = "place";
const NOTCH_SIDE: &str = "notchSide";
const DOCK_SIDE: &str = "dockSide";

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
