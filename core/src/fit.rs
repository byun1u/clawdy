//! Fitting the pet to its bar: the pet's size and its top within the bar, and the knock rule
//! (PROTOCOL §5.4). Pure functions in pixels, shared by both apps.

use crate::anim::{COMPACT, FULL, WIDEST};

/// A range along the taskbar in physical screen pixels (x for a horizontal taskbar, y for a
/// vertical one), `left` inclusive, `right` exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub left: i32,
    pub right: i32,
}

impl Span {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }
}

/// The biggest pet that fits a taskbar `thickness` pixels thick: full size or compact, at the
/// largest integer scale up to `ui_scale`. On a horizontal taskbar a few empty rows above the
/// head may be cut; on a vertical one the whole frame fits with 4 px to spare on each side (the
/// laptop and the arms reach the frame's edges).
pub fn pet_size(thickness: i32, horizontal: bool, ui_scale: i32) -> (bool, i32) {
    for s in (1..=ui_scale.max(1)).rev() {
        for (compact, (w, h)) in [(false, FULL), (true, COMPACT)] {
            let need = if horizontal { (h - 3) * s } else { w * s + 8 };
            if need <= thickness {
                return (compact, s);
            }
        }
    }
    (true, 1)
}

/// The room the pet's widest scene takes along the taskbar, in pixels (PROTOCOL §5.4 "Side"):
/// the needs-permission scene on a horizontal taskbar; on a vertical one, where that scene is
/// played over the icons, the pet's own frame.
pub fn widest_scene(compact: bool, scale: i32, horizontal: bool) -> i32 {
    let cells = match (horizontal, compact) {
        (true, false) => WIDEST.0,
        (true, true) => WIDEST.1,
        (false, false) => FULL.1,
        (false, true) => COMPACT.1,
    };
    cells * scale
}

/// Which side of the taskbar's icons the pet takes (PROTOCOL §5.4 "Side"). `chosen` is the zone
/// on the user's side and `other` the one opposite (None: no zone there, or one too small for
/// a pet), `need` the room the widest scene takes, `on_other`: the pet stands on the other side
/// now. Some(true): the other side; None: no room for a pet on either.
pub fn takes_other_side(
    chosen: Option<Span>,
    other: Option<Span>,
    need: i32,
    on_other: bool,
) -> Option<bool> {
    let fits = |zone: Option<Span>| zone.is_some_and(|z| z.width() >= need);
    if fits(chosen) {
        Some(false)
    } else if fits(other) {
        Some(true)
    } else if on_other && other.is_some() {
        // neither holds the widest scene: the pet stays where it is
        Some(true)
    } else if chosen.is_some() {
        Some(false)
    } else {
        other.map(|_| true)
    }
}

/// Top of the pet's frame in a taskbar `bar_h` pixels high: centred, or, on a taskbar lower
/// than the frame (Windows 11 "smaller taskbar buttons"), standing on its bottom edge so the feet
/// stay visible and only the empty sky above the head (confetti, z Z Z) is cut.
pub fn pet_top(bar_h: i32, pet_h: i32) -> i32 {
    if bar_h >= pet_h {
        (bar_h - pet_h) / 2
    } else {
        bar_h - pet_h
    }
}

/// A new taskbar icon knocks the pet away: the zone shrank from one end only, by about an icon or
/// a few (not a whole re-layout, as while the taskbar moves), past a quarter of the pet's frame
/// (`start`, `len` along the taskbar). +1 = pushed towards the end, -1 towards the start, 0 = not
/// hit.
pub fn knock_dir(old: Span, new: Span, start: i32, len: i32) -> i32 {
    let reach = len / 4;
    let steady = |a: i32, b: i32| (a - b).abs() <= 2;
    let small = |d: i32| d > 0 && d <= len * 4;
    if small(new.left - old.left) && steady(new.right, old.right) && new.left > start + reach {
        1
    } else if small(old.right - new.right)
        && steady(new.left, old.left)
        && new.right < start + len - reach
    {
        -1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pet_is_centred_or_stands_on_a_low_taskbar() {
        assert_eq!(pet_top(48, 38), 5); // default taskbar, 100 %
        assert_eq!(pet_top(96, 76), 10); // 200 %
        assert_eq!(pet_top(32, 38), -6); // small taskbar: feet on the bottom edge
    }

    #[test]
    fn the_biggest_pet_that_fits_the_taskbar() {
        // measured taskbars (docs/windows.md): 48 px default, 32 px small, 48 px wide side bars
        assert_eq!(pet_size(48, true, 1), (false, 1));
        assert_eq!(pet_size(32, true, 1), (true, 1));
        assert_eq!(pet_size(48, false, 1), (true, 1));
        // 150 %: 72 px default, 48 px small, 72 px wide side bars
        assert_eq!(pet_size(72, true, 2), (false, 2));
        assert_eq!(pet_size(48, true, 2), (false, 1));
        assert_eq!(pet_size(72, false, 2), (false, 1));
        // never nothing
        assert_eq!(pet_size(10, true, 1), (true, 1));
    }

    #[test]
    fn a_new_icon_over_the_pet_knocks_it_away_from_the_icons() {
        let zone = |l, r| Span { left: l, right: r };
        // right of the icons, standing at their edge: the zone loses 40 px on the left
        assert_eq!(knock_dir(zone(500, 900), zone(540, 900), 500, 52), 1);
        // the same with the pet far away from the icons: nothing happens
        assert_eq!(knock_dir(zone(500, 900), zone(540, 900), 800, 52), 0);
        // a sliver of the frame (the laptop's edge) does not count
        assert_eq!(knock_dir(zone(500, 900), zone(508, 900), 500, 52), 0);
        // left of the centred icons: the zone loses its right end
        assert_eq!(knock_dir(zone(0, 400), zone(0, 360), 348, 52), -1);
        // a wider zone never knocks
        assert_eq!(knock_dir(zone(500, 900), zone(460, 900), 500, 52), 0);
        // nor a whole re-layout (the taskbar moved: Explorer first reports one big zone)
        assert_eq!(knock_dir(zone(6, 2554), zone(1859, 2296), 2502, 52), 0);
    }

    #[test]
    fn the_side_with_room_for_the_widest_scene() {
        let zone = |w: i32| Some(Span { left: 0, right: w });
        // the scene's width: the full pet at 100 % and 200 %, the compact one, a side taskbar
        assert_eq!(widest_scene(false, 1, true), 112);
        assert_eq!(widest_scene(false, 2, true), 224);
        assert_eq!(widest_scene(true, 1, true), 84);
        assert_eq!(widest_scene(true, 1, false), 28);
        // the chosen side has room: there, wherever the pet is now
        assert_eq!(
            takes_other_side(zone(500), zone(600), 224, false),
            Some(false)
        );
        assert_eq!(
            takes_other_side(zone(224), zone(600), 224, true),
            Some(false)
        );
        // measured on the PC at 200 %: 104 px on the chosen side, 505 on the other
        assert_eq!(
            takes_other_side(zone(104), zone(505), 224, false),
            Some(true)
        );
        // neither has room for the scene: the pet stays where it is
        assert_eq!(
            takes_other_side(zone(104), zone(150), 224, false),
            Some(false)
        );
        assert_eq!(
            takes_other_side(zone(104), zone(150), 224, true),
            Some(true)
        );
        // the side it is on has no room for a pet any more: the one that has
        assert_eq!(takes_other_side(zone(104), None, 224, true), Some(false));
        assert_eq!(takes_other_side(None, zone(104), 224, false), Some(true));
        // "left" with left-aligned icons: no such zone
        assert_eq!(takes_other_side(None, zone(600), 224, false), Some(true));
        // no room at all: no pet
        assert_eq!(takes_other_side(None, None, 224, false), None);
    }
}
