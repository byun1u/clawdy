//! Sprite atlas (`shared/sprites/clawdy.json`) and the clip player that turns the wanted state
//! into clips, with the transitions of docs/PROTOCOL.md §5.6.

use std::collections::{HashMap, VecDeque};

use serde_json::Value;

use crate::behavior::{Base, Phase};

const ATLAS: &str = include_str!("../../../shared/sprites/clawdy.json");
const ATLAS_NEW_YEAR: &str = include_str!("../../../shared/sprites/clawdy-newyear.json");
/// The pet's own frame (wide clips have an `anchor` for where this frame sits inside them).
pub const PET_W: i32 = 52;
pub const PET_H: i32 = 38;
/// Typing frame time factor for 1, 2, 3, 4, 5+ working sessions (PROTOCOL §5.1).
const TYPING_SPEED: [f32; 5] = [1.0, 0.8, 0.65, 0.55, 0.48];
/// Walking moves this many art pixels per walk frame (100 ms).
const WALK_STEP: i32 = 2;

pub struct Clip {
    pub w: usize,
    pub h: usize,
    pub anchor: usize,
    pub frames: Vec<Vec<u8>>,
    pub ms: Vec<u32>,
}

pub struct Atlas {
    clips: HashMap<String, Clip>,
    /// Premultiplied 0xAARRGGBB per cell character (0 = transparent).
    colors: [u32; 128],
}

fn decode(rle: &str, w: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * PET_H as usize);
    for row in rle.split('|') {
        let mut n = 0usize;
        for ch in row.bytes() {
            if ch.is_ascii_digit() {
                n = n * 10 + (ch - b'0') as usize;
            } else {
                for _ in 0..n.max(1) {
                    out.push(ch);
                }
                n = 0;
            }
        }
    }
    out
}

impl Atlas {
    pub fn load(new_year: bool) -> Atlas {
        let v: Value = serde_json::from_str(if new_year { ATLAS_NEW_YEAR } else { ATLAS })
            .expect("sprite atlas is valid JSON");
        let mut colors = [0u32; 128];
        if let Some(p) = v.get("palette").and_then(Value::as_object) {
            for (k, c) in p {
                if let (Some(ch), Some(hex)) = (k.bytes().next(), c.as_str())
                    && let Ok(rgb) = u32::from_str_radix(hex.trim_start_matches('#'), 16)
                {
                    colors[ch as usize & 127] = 0xFF00_0000 | rgb;
                }
            }
        }
        let mut clips = HashMap::new();
        if let Some(c) = v.get("clips").and_then(Value::as_object) {
            for (name, clip) in c {
                let w = clip["w"].as_u64().unwrap_or(52) as usize;
                let h = clip["h"].as_u64().unwrap_or(38) as usize;
                let frames: Vec<Vec<u8>> = clip["frames"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(|f| decode(f, w))
                            .collect()
                    })
                    .unwrap_or_default();
                let ms: Vec<u32> = clip["ms"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_u64)
                            .map(|m| m as u32)
                            .collect()
                    })
                    .unwrap_or_default();
                let anchor = clip.get("anchor").and_then(Value::as_u64).unwrap_or(0) as usize;
                clips.insert(
                    name.clone(),
                    Clip {
                        w,
                        h,
                        anchor,
                        frames,
                        ms,
                    },
                );
            }
        }
        Atlas { clips, colors }
    }

    pub fn clip(&self, name: &str) -> &Clip {
        self.clips
            .get(name)
            .unwrap_or_else(|| panic!("missing clip {name}"))
    }

    /// Draws one frame into a top-down 32-bit buffer; `x` is where the pet's own 52-px frame goes.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        buf: &mut [u32],
        buf_w: usize,
        name: &str,
        frame: usize,
        x: i32,
        y: i32,
        scale: i32,
        mirror: bool,
    ) {
        let clip = self.clip(name);
        let Some(cells) = clip.frames.get(frame) else {
            return;
        };
        let buf_h = buf.len() / buf_w;
        let anchor = if mirror {
            clip.w - PET_W as usize - clip.anchor
        } else {
            clip.anchor
        } as i32;
        let left = x - anchor * scale;
        for cy in 0..clip.h {
            for cx in 0..clip.w {
                let v = cells[cy * clip.w + cx];
                if v == b'.' {
                    continue;
                }
                let color = self.colors[v as usize & 127];
                if color == 0 {
                    continue;
                }
                let col = if mirror { clip.w - 1 - cx } else { cx } as i32;
                for dy in 0..scale {
                    let py = y + cy as i32 * scale + dy;
                    if py < 0 || py as usize >= buf_h {
                        continue;
                    }
                    let row = py as usize * buf_w;
                    for dx in 0..scale {
                        let px = left + col * scale + dx;
                        if px >= 0 && (px as usize) < buf_w {
                            buf[row + px as usize] = color;
                        }
                    }
                }
            }
        }
    }
}

/// One-shot clips requested by events and reminders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shot {
    Done,
    Error,
    Wave,
    Scene,
    /// New Year theme: the beanie falls off and is put back on (idle only).
    HatFall,
}

impl Shot {
    fn clip(self) -> &'static str {
        match self {
            Shot::Done => "done",
            Shot::Error => "error",
            Shot::Wave => "wave",
            Shot::Scene => "attention_scene",
            Shot::HatFall => "hat_fall",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Walk {
    Roam,
    Home,
}

/// What to play next.
#[derive(Clone, Debug, PartialEq)]
struct Step {
    clip: &'static str,
    looping: bool,
    speed: f32,
    walk: Option<Walk>,
    shot: bool,
}

/// Plays clips; all positions are in screen pixels inside the pet's zone.
pub struct Player {
    pub clip: &'static str,
    pub frame: usize,
    frame_start: u64,
    looping: bool,
    speed: f32,
    walk: Option<Walk>,
    laptop: bool,
    asleep: bool,
    pub x: i32,
    dir: i32,
    queue: VecDeque<Shot>,
    /// The pet lives on the left: laptop clips and the scene are mirrored as a whole.
    pub mirror_all: bool,
}

pub struct Bounds {
    pub min_x: i32,
    pub max_x: i32,
    pub home: i32,
    pub scale: i32,
}

impl Player {
    pub fn new(mirror_all: bool) -> Player {
        Player {
            clip: "sleep",
            frame: 0,
            frame_start: 0,
            looping: true,
            speed: 1.0,
            walk: None,
            laptop: false,
            asleep: true,
            x: 0,
            dir: -1,
            queue: VecDeque::new(),
            mirror_all,
        }
    }

    pub fn request(&mut self, shot: Shot) {
        if !self.queue.contains(&shot) && self.queue.len() < 3 {
            self.queue.push_back(shot);
        }
    }

    /// Mirrored drawing for the current frame.
    pub fn mirrored(&self) -> bool {
        match self.clip {
            "walk" => self.dir > 0,
            "turn_left_to_right" | "turn_right_to_left" => false,
            _ => self.mirror_all,
        }
    }

    fn start(&mut self, step: Step, now: u64) {
        self.clip = step.clip;
        self.frame = 0;
        self.frame_start = now;
        self.looping = step.looping;
        self.speed = step.speed;
        self.walk = step.walk;
        if step.shot {
            self.queue.pop_front();
        }
    }

    /// Effects of a transition clip once it has played to the end.
    fn finish(&mut self) {
        match self.clip {
            "working_intro" => self.laptop = true,
            "working_outro" => self.laptop = false,
            "lie_down" => self.asleep = true,
            "wake_up" => self.asleep = false,
            "turn_left_to_right" => self.dir = 1,
            "turn_right_to_left" => self.dir = -1,
            _ => {}
        }
    }

    fn plan(&self, base: Base, b: &Bounds) -> Step {
        #[allow(clippy::too_many_arguments)]
        fn step(
            clip: &'static str,
            looping: bool,
            laptop: bool,
            home: bool,
            sleep: bool,
            speed: f32,
            walk: Option<Walk>,
            shot: bool,
        ) -> (Step, bool, bool, bool) {
            (
                Step {
                    clip,
                    looping,
                    speed,
                    walk,
                    shot,
                },
                laptop,
                home,
                sleep,
            )
        }
        let (target, needs_laptop, needs_home, sleep) = if let Some(shot) = self.queue.front() {
            let laptop = *shot == Shot::Scene;
            step(shot.clip(), false, laptop, false, false, 1.0, None, true)
        } else {
            match base {
                Base::Working { sessions } => {
                    let speed = TYPING_SPEED[sessions.clamp(1, 5) - 1];
                    step("typing", true, true, false, false, speed, None, false)
                }
                Base::Compacting => step("compacting", true, false, false, false, 1.0, None, false),
                // no room to roam (a vertical taskbar): stand instead
                Base::Waiting(Phase::Walk) if b.max_x > b.min_x => step(
                    "walk",
                    true,
                    false,
                    false,
                    false,
                    1.0,
                    Some(Walk::Roam),
                    false,
                ),
                Base::Attention(Phase::Guard) | Base::Attention(Phase::Stand) => step(
                    "attention_guard",
                    true,
                    true,
                    false,
                    false,
                    1.0,
                    None,
                    false,
                ),
                Base::Sleep | Base::Waiting(Phase::Sleep) | Base::Attention(Phase::Sleep) => {
                    step("sleep", true, false, true, true, 1.0, None, false)
                }
                _ => step("idle", true, false, true, false, 1.0, None, false),
            }
        };
        let plain = |clip| Step {
            clip,
            looping: false,
            speed: 1.0,
            walk: None,
            shot: false,
        };
        if self.asleep && !sleep {
            return plain("wake_up");
        }
        if self.laptop && !needs_laptop {
            return plain("working_outro");
        }
        if needs_home && self.x != b.home {
            return Step {
                clip: "walk",
                looping: true,
                speed: 1.0,
                walk: Some(Walk::Home),
                shot: false,
            };
        }
        if needs_laptop && !self.laptop {
            return plain("working_intro");
        }
        if sleep && !self.asleep {
            return plain("lie_down");
        }
        target
    }

    /// Advances the animation; returns true when the drawn frame (or position) changed.
    pub fn tick(&mut self, now: u64, base: Base, atlas: &Atlas, b: &Bounds) -> bool {
        let before = (self.clip, self.frame, self.x, self.mirrored());
        if now.saturating_sub(self.frame_start) > 2_000 {
            self.frame_start = now; // resumed after a pause: do not fast-forward
        }
        let mut finished = false;
        loop {
            let clip = atlas.clip(self.clip);
            let ms =
                ((clip.ms[self.frame.min(clip.ms.len() - 1)] as f32 * self.speed) as u64).max(16);
            if now < self.frame_start + ms {
                break;
            }
            self.frame_start += ms;
            if self.walk.is_some() {
                self.step_walk(b);
            }
            if self.frame + 1 < clip.frames.len() {
                self.frame += 1;
            } else if self.looping {
                self.frame = 0;
            } else {
                finished = true;
                break;
            }
        }
        if finished {
            self.finish();
        }
        // Transition clips and one-shots play to the end; loops may change at any time.
        if finished || self.looping {
            if let Some(turn) = self.bounce(b) {
                self.start(
                    Step {
                        clip: turn,
                        looping: false,
                        speed: 1.0,
                        walk: None,
                        shot: false,
                    },
                    now,
                );
            } else {
                let next = self.plan(base, b);
                let same =
                    next.clip == self.clip && next.walk == self.walk && next.looping && !next.shot;
                if !same || finished {
                    self.start(next, now);
                } else {
                    self.speed = next.speed;
                }
            }
        }
        before != (self.clip, self.frame, self.x, self.mirrored())
    }

    fn step_walk(&mut self, b: &Bounds) {
        let step = WALK_STEP * b.scale;
        match self.walk {
            Some(Walk::Home) => {
                let d = b.home - self.x;
                if d.abs() <= step {
                    self.x = b.home;
                } else {
                    self.dir = d.signum();
                    self.x += self.dir * step;
                }
            }
            Some(Walk::Roam) => self.x = (self.x + self.dir * step).clamp(b.min_x, b.max_x),
            None => {}
        }
    }

    /// Roaming reached an edge: turn around (2–3 frames) before walking back.
    fn bounce(&self, b: &Bounds) -> Option<&'static str> {
        if self.walk != Some(Walk::Roam) || self.clip != "walk" {
            return None;
        }
        if self.dir < 0 && self.x <= b.min_x {
            Some("turn_left_to_right")
        } else if self.dir > 0 && self.x >= b.max_x {
            Some("turn_right_to_left")
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds() -> Bounds {
        Bounds {
            min_x: 0,
            max_x: 300,
            home: 300,
            scale: 1,
        }
    }

    fn run(p: &mut Player, atlas: &Atlas, base: Base, from: u64, ms: u64) -> Vec<&'static str> {
        let mut seen = vec![];
        let mut t = from;
        while t < from + ms {
            p.tick(t, base, atlas, &bounds());
            if seen.last() != Some(&p.clip) {
                seen.push(p.clip);
            }
            t += 10;
        }
        seen
    }

    #[test]
    fn both_atlases_have_every_clip_with_matching_sizes() {
        let a = Atlas::load(false);
        let ny = Atlas::load(true);
        for (atlas, extra) in [(&a, &[][..]), (&ny, &["hat_fall"][..])] {
            let names = [
                "idle",
                "walk",
                "turn_left_to_right",
                "turn_right_to_left",
                "wave",
                "lie_down",
                "sleep",
                "wake_up",
                "done",
                "error",
                "compacting",
                "typing",
                "working_intro",
                "working_outro",
                "attention_scene",
                "attention_guard",
            ];
            for name in names.iter().chain(extra) {
                let c = atlas.clip(name);
                assert!(!c.frames.is_empty(), "{name}");
                assert_eq!(c.frames.len(), c.ms.len(), "{name}");
                for f in &c.frames {
                    assert_eq!(f.len(), c.w * c.h, "{name}");
                }
                // the New Year clips match the default ones frame for frame
                if std::ptr::eq(atlas, &ny) && *name != "hat_fall" {
                    assert_eq!(c.frames.len(), a.clip(name).frames.len(), "{name}");
                    assert_eq!(
                        (c.w, c.h, c.anchor),
                        (a.clip(name).w, a.clip(name).h, a.clip(name).anchor),
                        "{name}"
                    );
                }
            }
            assert_eq!(atlas.clip("attention_scene").anchor, 60);
        }
    }

    #[test]
    fn wakes_up_then_pulls_the_laptop_out_to_type() {
        let a = Atlas::load(false);
        let mut p = Player::new(false);
        p.x = 300;
        let seen = run(&mut p, &a, Base::Working { sessions: 1 }, 0, 3_000);
        assert_eq!(seen, vec!["wake_up", "working_intro", "typing"]);
    }

    #[test]
    fn done_puts_the_laptop_away_first_and_sleep_lies_down() {
        let a = Atlas::load(false);
        let mut p = Player::new(false);
        p.x = 300;
        run(&mut p, &a, Base::Working { sessions: 1 }, 0, 3_000);
        p.request(Shot::Done);
        let seen = run(&mut p, &a, Base::Sleep, 3_000, 6_000);
        assert_eq!(seen, vec!["working_outro", "done", "lie_down", "sleep"]);
    }

    #[test]
    fn permission_from_typing_goes_straight_to_the_scene_and_back_to_typing() {
        let a = Atlas::load(false);
        let mut p = Player::new(false);
        p.x = 300;
        run(&mut p, &a, Base::Working { sessions: 1 }, 0, 3_000);
        p.request(Shot::Scene);
        let seen = run(&mut p, &a, Base::Attention(Phase::Guard), 3_000, 7_000);
        assert_eq!(seen, vec!["attention_scene", "attention_guard"]);
        let seen = run(&mut p, &a, Base::Working { sessions: 2 }, 10_000, 500);
        assert_eq!(seen, vec!["typing"]);
    }

    #[test]
    fn roams_turns_at_the_edge_and_walks_home() {
        let a = Atlas::load(false);
        let mut p = Player::new(false);
        p.x = 300;
        run(&mut p, &a, Base::Idle, 0, 1_000);
        let seen = run(&mut p, &a, Base::Waiting(Phase::Walk), 1_000, 20_000);
        assert!(seen.contains(&"turn_left_to_right"), "{seen:?}");
        let seen = run(&mut p, &a, Base::Idle, 21_000, 20_000);
        assert_eq!(seen.last(), Some(&"idle"));
        assert_eq!(p.x, 300);
    }
}
