//! Scripted scenes on a vertical taskbar (docs/PROTOCOL.md §5.4): the pet hops instead of walking,
//! jumps higher when a task is done, and the second pet of the needs-permission scene comes out of
//! the taskbar icons nearest to the pet, hops down (or up) them and lands on the pet's head.
//!
//! Positions are along the taskbar (y on a vertical one), in screen pixels from the start of the
//! pet's window; a position is the top of the pet's frame.

use crate::anim::{Atlas, Bounds};

/// The second pet: drawn in its own window over the taskbar icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Guest {
    pub clip: &'static str,
    pub frame: usize,
    pub pos: i32,
    /// Rows at or past this position are hidden (it is coming out from behind an icon).
    pub cut: Option<i32>,
}

/// One step of a scene: the pet's pose, the guest's, for how long.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Beat {
    pub clip: &'static str,
    pub frame: usize,
    pub pos: i32,
    pub guest: Option<Guest>,
    /// A contact shadow on the pet's head under the guest's feet.
    pub shadow: bool,
    pub ms: u32,
}

type Pose = (&'static str, usize);

const IDLE: Pose = ("idle", 0);
const CROUCH: Pose = ("compacting", 1);
const SQUASH: Pose = ("compacting", 3);
/// How long the pet types before the second pet shows up.
const LEAD_BEATS: usize = 6;
/// At most this many icons on the way to the pet.
const PATH_ICONS: usize = 3;

/// One hop from `from` to `to`: crouch, an arc through the air, crouch on landing, stand.
fn hop_path(from: i32, to: i32, arc: i32) -> Vec<(Pose, i32, u32)> {
    let mut v = vec![(CROUCH, from, 90)];
    for i in 1..=6 {
        let t = i as f32 / 6.0;
        let y = from as f32 + (to - from) as f32 * t - arc as f32 * t * (1.0 - t);
        v.push((IDLE, y.round() as i32, 45));
    }
    v.push((CROUCH, to, 90));
    v.push((IDLE, to, 60));
    v
}

fn arc(atlas: &Atlas, b: &Bounds) -> i32 {
    atlas.fh * b.scale / 2
}

/// Hop length when roaming up and down a vertical taskbar.
pub fn hop_len(atlas: &Atlas, b: &Bounds) -> i32 {
    atlas.fh * b.scale * 4 / 5
}

/// The pet hops from `from` to `to` (roaming, or going home).
pub fn hop(atlas: &Atlas, b: &Bounds, from: i32, to: i32) -> Vec<Beat> {
    hop_path(from, to, arc(atlas, b))
        .into_iter()
        .map(|(pose, pos, ms)| Beat {
            clip: pose.0,
            frame: pose.1,
            // the arc never takes the head out of the zone at its top
            pos: pos.max(b.min_x),
            guest: None,
            shadow: false,
            ms,
        })
        .collect()
}

/// `done` with a higher jump: there is room above the pet on a vertical taskbar.
pub fn done(atlas: &Atlas, b: &Bounds, at: i32) -> Vec<Beat> {
    let clip = atlas.clip("done");
    let height = (atlas.fh * 13 / 14 * b.scale) as f32;
    (0..clip.frames.len())
        .map(|i| {
            let lift = if (2..=9).contains(&i) {
                let t = (i - 2) as f32 / 7.0;
                (height * 4.0 * t * (1.0 - t)).round() as i32
            } else {
                0
            };
            Beat {
                clip: "done",
                frame: i,
                pos: (at - lift).max(0),
                guest: None,
                shadow: false,
                ms: clip.ms[i],
            }
        })
        .collect()
}

/// The needs-permission scene on a vertical taskbar, with the pet standing at `at`. The icons
/// are `b.icons` (centres), `b.glyph` half an icon; `typing` = the pet has its laptop out.
pub fn visit(atlas: &Atlas, b: &Bounds, at: i32, typing: bool) -> Vec<Beat> {
    let s = b.scale;
    let fh = atlas.fh * s;
    let top = |p: Pose| atlas.extent(p.0, p.1).0 * s;
    let bottom = |p: Pose| (atlas.extent(p.0, p.1).1 + 1) * s;
    let on_head = |lower: Pose, upper: Pose| at + top(lower) - bottom(upper);
    let on_icon = |c: i32| c - b.glyph - bottom(IDLE);
    let lower = |i: usize| if typing { ("typing", i % 3) } else { IDLE };
    let guest = |p: Pose, pos: i32, cut: Option<i32>| {
        Some(Guest {
            clip: p.0,
            frame: p.1,
            pos,
            cut,
        })
    };

    // the icons on the side of the nearest one, nearest first, at most three
    let centre = at + fh / 2;
    let side = b
        .icons
        .iter()
        .min_by_key(|c| (**c - centre).abs())
        .map(|c| (*c - centre).signum());
    let mut path: Vec<i32> = b
        .icons
        .iter()
        .copied()
        .filter(|c| Some((c - centre).signum()) == side)
        .collect();
    path.sort_by_key(|c| (c - centre).abs());
    path.truncate(PATH_ICONS);
    path.reverse(); // farthest first

    let mut beats: Vec<Beat> = Vec::new();
    let mut add = |pet: Pose, guest: Option<Guest>, shadow: bool, ms: u32| {
        beats.push(Beat {
            clip: pet.0,
            frame: pet.1,
            pos: at,
            guest,
            shadow,
            ms,
        })
    };
    let mut n = 0usize;
    for _ in 0..LEAD_BEATS {
        add(lower(n), None, false, 83);
        n += 1;
    }
    // it comes out from behind the farthest icon (or drops in from the end of the taskbar)
    let a = arc(atlas, b);
    let mut y = match path.first() {
        Some(&c) => {
            for k in 1..=5 {
                add(lower(n), guest(IDLE, c - fh * k / 5, Some(c)), false, 70);
                n += 1;
            }
            add(lower(n), guest(IDLE, on_icon(c), None), false, 120);
            n += 1;
            on_icon(c)
        }
        None => -fh,
    };
    for &c in path.iter().skip(1) {
        for (p, pos, ms) in hop_path(y, on_icon(c), a) {
            add(lower(n), guest(p, pos, None), false, ms);
            n += 1;
        }
        y = on_icon(c);
    }
    // the last hop, from the icon onto the pet's head
    let mut last = hop_path(y, on_head(lower(0), IDLE), a);
    last.truncate(last.len() - 2);
    for (p, pos, ms) in last {
        add(lower(n), guest(p, pos, None), false, ms);
        n += 1;
    }
    // the impact: both squash and the laptop is gone; the pet looks around, the guest on its head
    add(
        SQUASH,
        guest(CROUCH, on_head(SQUASH, CROUCH), None),
        true,
        160,
    );
    add(CROUCH, guest(IDLE, on_head(CROUCH, IDLE), None), true, 90);
    for (i, &ms) in atlas.clip("error").ms.iter().enumerate() {
        let pet = ("error", i);
        add(pet, guest(IDLE, on_head(pet, IDLE), None), true, ms);
    }
    let mut y = on_head(IDLE, IDLE);
    add(IDLE, guest(IDLE, y, None), true, 700);
    // back the same way and into the icon it came from
    for &c in path.iter().rev() {
        for (p, pos, ms) in hop_path(y, on_icon(c), a) {
            add(IDLE, guest(p, pos, None), false, ms);
        }
        y = on_icon(c);
    }
    match path.first() {
        Some(&c) => {
            for k in (0..5).rev() {
                add(IDLE, guest(IDLE, c - fh * k / 5, Some(c)), false, 70);
            }
        }
        None => {
            for (p, pos, ms) in hop_path(y, -fh * 2, a) {
                add(IDLE, guest(p, pos, None), false, ms);
            }
        }
    }
    add(IDLE, None, false, 300);
    beats
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(icons: Vec<i32>) -> Bounds {
        Bounds {
            min_x: 0,
            max_x: 400,
            home: 400,
            scale: 1,
            vertical: true,
            icons: icons.into(),
            glyph: 12,
        }
    }

    fn feet(a: &Atlas, g: Guest) -> i32 {
        g.pos + a.extent(g.clip, g.frame).1 + 1
    }

    #[test]
    fn the_guest_comes_down_the_three_nearest_icons_and_lands_on_the_head() {
        let a = Atlas::load(false, true);
        let b = bounds(vec![20, 64, 108, 152, 196, 240]);
        let beats = visit(&a, &b, 400, true);
        // out from behind the third-nearest icon, hidden below its centre
        let first = beats.iter().find_map(|b| b.guest).unwrap();
        assert_eq!(first.cut, Some(152));
        // stands on the two nearer icons on the way down (feet on the icon's top)
        for c in [196, 240] {
            assert!(
                beats
                    .iter()
                    .filter_map(|b| b.guest)
                    .any(|g| g.clip == "idle" && feet(&a, g) == c - 12),
                "{c}"
            );
        }
        // stands on the pet's head with a shadow, and is gone at the end
        let shadowed: Vec<&Beat> = beats.iter().filter(|b| b.shadow).collect();
        assert!(shadowed.len() >= 8);
        for b in shadowed {
            let g = b.guest.unwrap();
            assert_eq!(feet(&a, g), 400 + a.extent(b.clip, b.frame).0);
        }
        assert_eq!(beats.last().unwrap().guest, None);
    }

    #[test]
    fn with_the_icons_below_the_guest_comes_up_them() {
        let a = Atlas::load(false, true);
        let b = bounds(vec![150, 194]);
        let beats = visit(&a, &b, 0, false);
        assert_eq!(beats.iter().find_map(|b| b.guest).unwrap().cut, Some(194));
    }

    #[test]
    fn without_icons_it_drops_in_from_the_end() {
        let a = Atlas::load(true, true);
        let beats = visit(&a, &bounds(vec![]), 400, true);
        assert!(
            beats
                .iter()
                .filter_map(|b| b.guest)
                .all(|g| g.cut.is_none())
        );
        assert!(beats.iter().any(|b| b.shadow));
    }

    #[test]
    fn done_jumps_higher_but_stays_in_the_window() {
        let a = Atlas::load(false, true);
        let beats = done(&a, &bounds(vec![]), 10);
        assert_eq!(beats.len(), a.clip("done").frames.len());
        assert!(beats.iter().all(|b| b.pos >= 0));
        assert!(beats.iter().any(|b| b.pos == 0));
    }
}
