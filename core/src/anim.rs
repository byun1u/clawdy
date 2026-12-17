//! Sprite atlases (`shared/sprites/*.json`: default and New Year, full and compact) and the clip
//! player that turns the wanted state into clips, with the transitions of docs/PROTOCOL.md §5.6,
//! the knocked clip and the scripted scenes of a vertical taskbar (`scenes.rs`).

use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use serde_json::Value;

use crate::behavior::{Base, Phase};
use crate::scenes::{self, Beat, Guest};

const ATLAS: &str = include_str!("../../shared/sprites/clawdy.json");
const ATLAS_NEW_YEAR: &str = include_str!("../../shared/sprites/clawdy-newyear.json");
const ATLAS_COMPACT: &str = include_str!("../../shared/sprites/clawdy-compact.json");
const ATLAS_NEW_YEAR_COMPACT: &str =
    include_str!("../../shared/sprites/clawdy-newyear-compact.json");
/// The pet's own frame, full size and compact (wide clips have an `anchor` for where this frame
/// sits inside them).
pub const FULL: (i32, i32) = (52, 38);
pub const COMPACT: (i32, i32) = (39, 28);
/// The widest clip in art cells, full and compact (the attention scene): a place must have at
/// least this much room for every animation (a test checks it against the atlases).
pub const WIDEST: (i32, i32) = (112, 84);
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
    /// Per-frame offset along the taskbar in art pixels (`knocked`), else empty.
    pub dx: Vec<i32>,
}

/// Stand-ins on a light taskbar (PROTOCOL §5.5): the pompom's white turns a pale blue-grey (it
/// still reads as white), the "Zzz" and dust grey, the yellow confetti a darker gold.
const LIGHT_SWAPS: [(u8, u32); 3] = [(b'w', 0xDCE2E8), (b'z', 0x7A7A7A), (b'y', 0xD9A21B)];
/// The outline where the white meets the background on a light taskbar.
const LIGHT_OUTLINE: u32 = 0x9AA3AD;

/// The shade colour of a body, beanie or knit colour (the contact shadow), else None.
pub fn darker(c: u32) -> Option<u32> {
    match c & 0x00FF_FFFF {
        0xD87850 => Some(0xFFB0_6040),
        0xD63B3B => Some(0xFFA8_2A2A),
        0xF2F2F2 => Some(0xFFE6_E6E6),
        0xDCE2E8 => Some(0xFFC4_CCD5), // the pompom's white on a light taskbar
        _ => None,
    }
}

/// The contact shadow on the pet's head under the second pet's feet (vertical scenes, when
/// `Player.shadow`): the top `2 × scale` drawn rows of the columns from one pixel left of the
/// guest's feet to one right, darkened. `x` is where the pet's own frame starts in `buf`.
pub fn contact_shadow(buf: &mut [u32], buf_w: i32, atlas: &Atlas, p: &Player, x: i32, scale: i32) {
    let Some(g) = p.guest else { return };
    if !p.shadow {
        return;
    }
    let buf_h = buf.len() as i32 / buf_w.max(1);
    let (f0, f1) = atlas.feet(g.clip, g.frame);
    let (f0, f1) = if p.mirror_all {
        (f0, f1) // the guest is drawn unmirrored when the pet is mirrored
    } else {
        (atlas.fw - 1 - f1, atlas.fw - 1 - f0)
    };
    for px in (x + (f0 - 1) * scale)..(x + (f1 + 2) * scale) {
        if px < 0 || px >= buf_w {
            continue;
        }
        let Some(top) = (0..buf_h).find(|&py| buf[(py * buf_w + px) as usize] != 0) else {
            continue;
        };
        for py in top..(top + 2 * scale).min(buf_h) {
            let i = (py * buf_w + px) as usize;
            if let Some(d) = darker(buf[i]) {
                buf[i] = d;
            }
        }
    }
}

pub struct Atlas {
    clips: HashMap<String, Clip>,
    /// Premultiplied 0xAARRGGBB per cell character (0 = transparent), as drawn now.
    colors: [u32; 128],
    /// The atlas's own colours (for a dark taskbar).
    base: [u32; 128],
    /// Drawn on a light taskbar: the colours that vanish on it are swapped (PROTOCOL §5.5).
    light: bool,
    /// The pet's frame in art pixels.
    pub fw: i32,
    pub fh: i32,
}

fn decode(rle: &str, w: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * FULL.1 as usize);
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
    /// The default or New Year atlas, full size or compact (small and side taskbars), for a dark
    /// taskbar.
    #[cfg(test)]
    pub fn load(new_year: bool, compact: bool) -> Atlas {
        Self::load_for(new_year, compact, false)
    }

    /// Like `load`, for a light (`true`) or dark taskbar.
    pub fn load_for(new_year: bool, compact: bool, light: bool) -> Atlas {
        let src = match (new_year, compact) {
            (false, false) => ATLAS,
            (true, false) => ATLAS_NEW_YEAR,
            (false, true) => ATLAS_COMPACT,
            (true, true) => ATLAS_NEW_YEAR_COMPACT,
        };
        let v: Value = serde_json::from_str(src).expect("sprite atlas is valid JSON");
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
                let dx: Vec<i32> = clip
                    .get("dx")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_i64)
                            .map(|d| d as i32)
                            .collect()
                    })
                    .unwrap_or_default();
                clips.insert(
                    name.clone(),
                    Clip {
                        w,
                        h,
                        anchor,
                        frames,
                        ms,
                        dx,
                    },
                );
            }
        }
        let idle = clips.get("idle").expect("atlas has an idle clip");
        let (fw, fh) = (idle.w as i32, idle.h as i32);
        let mut atlas = Atlas {
            clips,
            colors,
            base: colors,
            light: false,
            fw,
            fh,
        };
        atlas.set_light(light);
        atlas
    }

    /// First and last non-empty row of a frame (art pixels).
    pub fn extent(&self, name: &str, frame: usize) -> (i32, i32) {
        let clip = self.clip(name);
        let cells = &clip.frames[frame.min(clip.frames.len() - 1)];
        let filled = |y: &usize| {
            cells[y * clip.w..(y + 1) * clip.w]
                .iter()
                .any(|&c| c != b'.')
        };
        let first = (0..clip.h).find(filled).unwrap_or(0);
        let last = (0..clip.h).rev().find(filled).unwrap_or(clip.h - 1);
        (first as i32, last as i32)
    }

    /// Columns of the bottom row of a frame (the feet), art pixels, unmirrored.
    pub fn feet(&self, name: &str, frame: usize) -> (i32, i32) {
        let clip = self.clip(name);
        let cells = &clip.frames[frame.min(clip.frames.len() - 1)];
        let y = self.extent(name, frame).1 as usize;
        let row = &cells[y * clip.w..(y + 1) * clip.w];
        let first = row.iter().position(|&c| c != b'.').unwrap_or(0);
        let last = row.iter().rposition(|&c| c != b'.').unwrap_or(clip.w - 1);
        (first as i32, last as i32)
    }

    /// A clip by name; a name this atlas does not have (`hat_fall` after switching to the
    /// default theme) gives `idle` rather than stopping the app.
    pub fn clip(&self, name: &str) -> &Clip {
        self.clips
            .get(name)
            .or_else(|| self.clips.get("idle"))
            .expect("atlas has an idle clip")
    }

    pub fn has(&self, name: &str) -> bool {
        self.clips.contains_key(name)
    }

    /// Draws on a light (`true`) or a dark taskbar. On a light one the white, the pale grey and
    /// the yellow would vanish: they get darker stand-ins, and the white (the beanie's pompom
    /// and cuff) a thin outline where it meets the background.
    pub fn set_light(&mut self, light: bool) {
        self.light = light;
        self.colors = self.base;
        if light {
            for (ch, rgb) in LIGHT_SWAPS {
                if self.base[ch as usize] != 0 {
                    self.colors[ch as usize] = 0xFF00_0000 | rgb;
                }
            }
        }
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
            clip.w - self.fw as usize - clip.anchor
        } else {
            clip.anchor
        } as i32;
        let left = x - anchor * scale;
        for cy in 0..clip.h {
            for cx in 0..clip.w {
                let v = cells[cy * clip.w + cx];
                let color = if v == b'.' {
                    // the outline around white on a light taskbar
                    let white = |x: usize, y: usize| cells[y * clip.w + x] == b'w';
                    let touches = self.light
                        && ((cx > 0 && white(cx - 1, cy))
                            || (cx + 1 < clip.w && white(cx + 1, cy))
                            || (cy > 0 && white(cx, cy - 1))
                            || (cy + 1 < clip.h && white(cx, cy + 1)));
                    if !touches {
                        continue;
                    }
                    0xFF00_0000 | LIGHT_OUTLINE
                } else {
                    self.colors[v as usize & 127]
                };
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

/// Plays clips; all positions are in screen pixels inside the pet's zone, along the taskbar.
/// The most a tick may catch up on missed frames. Anything older is skipped, so one tick stays
/// a few steps however late it is (the UI thread must never stall inside Explorer's taskbar).
const MAX_CATCH_UP_MS: u64 = 2_000;

pub struct Player {
    pub clip: &'static str,
    pub frame: usize,
    frame_start: u64,
    looping: bool,
    speed: f32,
    walk: Option<Walk>,
    laptop: bool,
    asleep: bool,
    /// Position along the taskbar: x on a horizontal one, the frame's top on a vertical one.
    pub x: i32,
    dir: i32,
    queue: VecDeque<Shot>,
    /// The pet lives on the left: laptop clips and the scene are mirrored as a whole.
    pub mirror_all: bool,
    /// A scripted scene (vertical taskbar), played beat by beat; empty otherwise.
    script: VecDeque<Beat>,
    /// Where the pet ends up when the script is over.
    script_end: i32,
    /// The second pet of the scene and the shadow it casts on the pet's head.
    pub guest: Option<Guest>,
    pub shadow: bool,
    /// Knocked away by a taskbar icon: +1 towards the end of the taskbar, -1 towards its start.
    knock_dir: i32,
    scale: i32,
    vertical: bool,
    /// Time of the previous tick: a long gap means the app was paused (screen locked).
    last_tick: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Bounds {
    pub min_x: i32,
    pub max_x: i32,
    pub home: i32,
    pub scale: i32,
    /// The taskbar is vertical: positions are along y; hops instead of walking.
    pub vertical: bool,
    /// Centres of the taskbar icons along the taskbar, in the same coordinates as positions
    /// (shared: the bounds are rebuilt every tick).
    pub icons: Rc<[i32]>,
    /// Half the size of a taskbar icon's picture.
    pub glyph: i32,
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
            script: VecDeque::new(),
            script_end: 0,
            guest: None,
            shadow: false,
            knock_dir: 1,
            scale: 1,
            vertical: false,
            last_tick: 0,
        }
    }

    pub fn request(&mut self, shot: Shot) {
        if !self.queue.contains(&shot) && self.queue.len() < 3 {
            self.queue.push_back(shot);
        }
    }

    /// Mirrored drawing for the current frame.
    pub fn mirrored(&self) -> bool {
        if self.vertical || !self.script.is_empty() {
            return self.mirror_all; // facing the desktop
        }
        match self.clip {
            "walk" => self.dir > 0,
            "turn_left_to_right" | "turn_right_to_left" => false,
            // the art is pushed towards +x; mirrored when pushed the other way
            "knocked" => self.knock_dir < 0,
            _ => self.mirror_all,
        }
    }

    /// Where the frame is drawn along the taskbar (scripted beats and the knocked flight move it).
    pub fn draw_pos(&self, atlas: &Atlas) -> i32 {
        if let Some(beat) = self.script.front() {
            return beat.pos;
        }
        if self.clip == "knocked" && !self.vertical {
            // on a vertical taskbar it tumbles in place
            let dx = atlas
                .clip("knocked")
                .dx
                .get(self.frame)
                .copied()
                .unwrap_or(0);
            return self.x + dx * self.scale * self.knock_dir;
        }
        self.x
    }

    /// A new taskbar icon took the pet's place: it is knocked away (`dir` along the taskbar) at
    /// once, whatever it was doing, and carries on afterwards.
    pub fn knock(&mut self, dir: i32, now: u64) {
        self.script.clear();
        self.guest = None;
        self.shadow = false;
        self.knock_dir = if dir < 0 { -1 } else { 1 };
        self.laptop = false;
        self.asleep = false;
        self.clip = "knocked";
        self.frame = 0;
        self.frame_start = now;
        self.looping = false;
        self.speed = 1.0;
        self.walk = None;
    }

    fn start(&mut self, step: Step, now: u64, atlas: &Atlas, b: &Bounds) {
        if step.shot {
            self.queue.pop_front();
        }
        if b.vertical {
            let beats = match (step.clip, step.walk) {
                ("attention_scene", _) => {
                    let beats = scenes::visit(atlas, b, self.x, self.laptop);
                    self.laptop = false; // dropped at the impact
                    Some((beats, self.x))
                }
                ("done", _) => Some((scenes::done(atlas, b, self.x), self.x)),
                ("walk", Some(walk)) => {
                    let len = scenes::hop_len(atlas, b);
                    let to = match walk {
                        Walk::Home => self.x + (b.home - self.x).clamp(-len, len),
                        Walk::Roam => {
                            if (self.dir < 0 && self.x - len < b.min_x)
                                || (self.dir > 0 && self.x + len > b.max_x)
                            {
                                self.dir = -self.dir;
                            }
                            (self.x + self.dir * len).clamp(b.min_x, b.max_x)
                        }
                    };
                    Some((scenes::hop(atlas, b, self.x, to), to))
                }
                _ => None,
            };
            if let Some((beats, end)) = beats
                && !beats.is_empty()
            {
                self.script = beats.into();
                self.script_end = end;
                self.frame_start = now;
                self.looping = false;
                self.walk = None;
                self.speed = 1.0;
                self.show_beat();
                return;
            }
        }
        self.clip = step.clip;
        self.frame = 0;
        self.frame_start = now;
        self.looping = step.looping;
        self.speed = step.speed;
        self.walk = step.walk;
    }

    /// Stops a scripted scene at once (the second pet is gone); the next tick plans afresh.
    pub fn cancel_script(&mut self, now: u64, b: &Bounds) {
        if self.script.is_empty() {
            return;
        }
        self.script.clear();
        self.guest = None;
        self.shadow = false;
        self.x = self.script_end.clamp(b.min_x, b.max_x);
        self.frame_start = now;
        self.clip = "idle";
        self.frame = 0;
        self.looping = true;
        self.walk = None;
    }

    /// The pet moved to another place (macOS: another bar, Dock or display; the place restarts):
    /// it goes on with what it was doing (awake or asleep, the laptop, queued one-shots), only
    /// what belongs to the old place ends (a scene, a walk, a knocked flight). Facing follows the
    /// new place; the caller then sets `x` (home) and calls `atlas_changed` for the new atlas.
    pub fn moved(&mut self, mirror_all: bool, now: u64) {
        self.mirror_all = mirror_all;
        let tied = !self.script.is_empty()
            || self.walk.is_some()
            || matches!(
                self.clip,
                "walk" | "knocked" | "turn_left_to_right" | "turn_right_to_left"
            );
        self.script.clear();
        self.guest = None;
        self.shadow = false;
        self.walk = None;
        if tied {
            self.clip = "idle";
            self.frame = 0;
            self.frame_start = now;
            self.looping = true;
        }
    }

    /// After the atlas changed (theme, size): drop what it cannot play and start afresh.
    pub fn atlas_changed(&mut self, atlas: &Atlas, now: u64) {
        self.queue.retain(|s| atlas.has(s.clip()));
        if !atlas.has(self.clip) {
            self.script.clear();
            self.guest = None;
            self.shadow = false;
            self.clip = "idle";
            self.frame = 0;
            self.frame_start = now;
            self.looping = true;
            self.walk = None;
        }
    }

    fn show_beat(&mut self) {
        if let Some(beat) = self.script.front() {
            self.clip = beat.clip;
            self.frame = beat.frame;
            self.guest = beat.guest;
            self.shadow = beat.shadow;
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
        let before = (
            self.clip,
            self.frame,
            self.draw_pos(atlas),
            self.mirrored(),
            self.guest,
            self.shadow,
        );
        if !self.script.is_empty() && (!b.vertical || b.scale != self.scale) {
            // the taskbar turned horizontal or the pet's size changed mid-scene: drop it
            self.cancel_script(now, b);
        }
        self.scale = b.scale;
        self.vertical = b.vertical;
        // The first tick, or resumed after a pause (the frame is over 2 s overdue): start counting
        // from now. Never fast-forward through missed frames: this runs on the UI thread of a
        // window inside Explorer's taskbar, and a long catch-up loop freezes the taskbar with it.
        // (also when the clock went back: an NTP fix or a manual change would freeze the frames)
        // A long gap alone is no pause: an app may sleep until `next_due`.
        if self.last_tick == 0 || now < self.last_tick || now > self.next_due(atlas) + 2_000 {
            self.frame_start = now;
        }
        self.last_tick = now;
        let mut finished = false;
        if !self.script.is_empty() {
            while let Some(beat) = self.script.front() {
                if now < self.frame_start + beat.ms as u64 {
                    break;
                }
                if now - self.frame_start > MAX_CATCH_UP_MS {
                    self.frame_start = now - beat.ms as u64; // too far behind: skip, do not replay
                }
                self.frame_start += beat.ms as u64;
                self.script.pop_front();
            }
            if self.script.is_empty() {
                self.x = self.script_end.clamp(b.min_x, b.max_x);
                self.guest = None;
                self.shadow = false;
                finished = true;
            } else {
                self.show_beat();
            }
        } else {
            loop {
                let clip = atlas.clip(self.clip);
                let ms = self.frame_ms(atlas);
                if now < self.frame_start + ms {
                    break;
                }
                if now - self.frame_start > MAX_CATCH_UP_MS {
                    self.frame_start = now - ms; // too far behind: skip, do not replay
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
                if self.clip == "knocked" && !self.vertical {
                    // it stays where it landed
                    let dx = atlas.clip("knocked").dx.last().copied().unwrap_or(0);
                    self.x = (self.x + dx * b.scale * self.knock_dir).clamp(b.min_x, b.max_x);
                }
                self.finish();
            }
        }
        // Transition clips and one-shots play to the end; loops may change at any time.
        if finished || (self.looping && self.script.is_empty()) {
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
                    atlas,
                    b,
                );
            } else {
                let next = self.plan(base, b);
                let same =
                    next.clip == self.clip && next.walk == self.walk && next.looping && !next.shot;
                if !same || finished {
                    self.start(next, now, atlas, b);
                } else {
                    self.speed = next.speed;
                }
            }
        }
        before
            != (
                self.clip,
                self.frame,
                self.draw_pos(atlas),
                self.mirrored(),
                self.guest,
                self.shadow,
            )
    }

    /// How long the current frame of a clip shows, in ms.
    fn frame_ms(&self, atlas: &Atlas) -> u64 {
        let clip = atlas.clip(self.clip);
        ((clip.ms[self.frame.min(clip.ms.len() - 1)] as f32 * self.speed) as u64).max(16)
    }

    /// When the drawn frame changes next on its own, on the clock `tick` gets: an app can sleep
    /// until then instead of ticking on a fixed timer. Anything else that changes the frame comes
    /// from the app (a new base state, a one-shot, new bounds), which ticks right away.
    pub fn next_due(&self, atlas: &Atlas) -> u64 {
        match self.script.front() {
            Some(beat) => self.frame_start + beat.ms as u64,
            None => self.frame_start + self.frame_ms(atlas),
        }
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
            ..Bounds::default()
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

    /// Sleeping until `next_due` shows exactly what ticking every millisecond shows.
    #[test]
    fn next_due_is_when_the_frame_changes() {
        let a = Atlas::load(false, false);
        let key = |p: &Player| (p.clip, p.frame, p.draw_pos(&a), p.mirrored());
        let bases = [
            Base::Sleep,
            Base::Idle,
            Base::Working { sessions: 2 },
            Base::Waiting(Phase::Walk),
            Base::Attention(Phase::Guard),
            Base::Compacting,
        ];
        for base in bases {
            let (mut fine, mut lazy) = (Player::new(false), Player::new(false));
            fine.x = 300;
            lazy.x = 300;
            fine.request(Shot::Wave);
            lazy.request(Shot::Wave);
            lazy.tick(1, base, &a, &bounds());
            let mut due = lazy.next_due(&a);
            for t in 1..20_000 {
                fine.tick(t, base, &a, &bounds());
                if t == due {
                    lazy.tick(t, base, &a, &bounds());
                    due = lazy.next_due(&a);
                    assert!(due > t, "{base:?}: next_due must be in the future");
                }
                assert_eq!(key(&fine), key(&lazy), "{base:?} at {t} ms");
            }
        }
    }

    #[test]
    fn widest_matches_the_atlases() {
        for (new_year, compact) in [(false, false), (false, true), (true, false), (true, true)] {
            let a = Atlas::load(new_year, compact);
            let widest = a.clips.values().map(|c| c.w as i32).max().unwrap();
            assert_eq!(widest, if compact { WIDEST.1 } else { WIDEST.0 });
        }
    }

    #[test]
    fn every_atlas_has_every_clip_with_matching_sizes() {
        for compact in [false, true] {
            let a = Atlas::load(false, compact);
            let ny = Atlas::load(true, compact);
            let frame = if compact { COMPACT } else { FULL };
            for (atlas, extra) in [(&a, &[][..]), (&ny, &["hat_fall"][..])] {
                assert_eq!((atlas.fw, atlas.fh), frame);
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
                    "knocked",
                ];
                for name in names.iter().chain(extra) {
                    let c = atlas.clip(name);
                    assert!(!c.frames.is_empty(), "{name}");
                    assert_eq!(c.frames.len(), c.ms.len(), "{name}");
                    for f in &c.frames {
                        assert_eq!(f.len(), c.w * c.h, "{name}");
                    }
                    // the New Year clips match the default ones frame for frame (the New Year
                    // knocked has extra frames: it puts the beanie back on)
                    if std::ptr::eq(atlas, &ny) && !matches!(*name, "hat_fall" | "knocked") {
                        assert_eq!(c.frames.len(), a.clip(name).frames.len(), "{name}");
                        assert_eq!(
                            (c.w, c.h, c.anchor),
                            (a.clip(name).w, a.clip(name).h, a.clip(name).anchor),
                            "{name}"
                        );
                    }
                }
                let k = atlas.clip("knocked");
                assert_eq!(k.dx.len(), k.frames.len());
                assert_eq!(
                    atlas.clip("attention_scene").anchor,
                    if compact { 45 } else { 60 }
                );
            }
        }
    }

    #[test]
    fn wakes_up_then_pulls_the_laptop_out_to_type() {
        let a = Atlas::load(false, false);
        let mut p = Player::new(false);
        p.x = 300;
        let seen = run(&mut p, &a, Base::Working { sessions: 1 }, 0, 3_000);
        assert_eq!(seen, vec!["wake_up", "working_intro", "typing"]);
    }

    #[test]
    fn a_pet_that_moves_goes_on_typing_and_does_not_wake_up_again() {
        let a = Atlas::load(false, false);
        let mut p = Player::new(false);
        p.x = 300;
        run(&mut p, &a, Base::Working { sessions: 1 }, 0, 3_000);
        p.request(Shot::Done);
        p.moved(true, 3_000);
        p.x = 100;
        assert!(p.mirror_all);
        // still typing, the one-shot still queued: no wake_up, no working_intro
        let seen = run(&mut p, &a, Base::Working { sessions: 1 }, 3_000, 6_000);
        assert_eq!(seen.first(), Some(&"working_outro"));
        assert!(!seen.contains(&"wake_up") && seen.contains(&"done"));
    }

    #[test]
    fn done_puts_the_laptop_away_first_and_sleep_lies_down() {
        let a = Atlas::load(false, false);
        let mut p = Player::new(false);
        p.x = 300;
        run(&mut p, &a, Base::Working { sessions: 1 }, 0, 3_000);
        p.request(Shot::Done);
        let seen = run(&mut p, &a, Base::Sleep, 3_000, 6_000);
        assert_eq!(seen, vec!["working_outro", "done", "lie_down", "sleep"]);
    }

    #[test]
    fn permission_from_typing_goes_straight_to_the_scene_and_back_to_typing() {
        let a = Atlas::load(false, false);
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
        let a = Atlas::load(false, false);
        let mut p = Player::new(false);
        p.x = 300;
        run(&mut p, &a, Base::Idle, 0, 1_000);
        let seen = run(&mut p, &a, Base::Waiting(Phase::Walk), 1_000, 20_000);
        assert!(seen.contains(&"turn_left_to_right"), "{seen:?}");
        let seen = run(&mut p, &a, Base::Idle, 21_000, 20_000);
        assert_eq!(seen.last(), Some(&"idle"));
        assert_eq!(p.x, 300);
    }

    #[test]
    fn knocked_flies_away_from_the_icon_then_goes_back_to_work() {
        let a = Atlas::load(false, false);
        let mut p = Player::new(false);
        p.x = 0;
        run(&mut p, &a, Base::Working { sessions: 1 }, 0, 3_000);
        p.knock(1, 3_000);
        let seen = run(&mut p, &a, Base::Working { sessions: 1 }, 3_000, 4_000);
        assert_eq!(seen, vec!["knocked", "working_intro", "typing"]);
        assert_eq!(p.x, 20); // dx of the last frame, at 100 %
    }

    #[test]
    fn on_a_vertical_taskbar_it_hops_instead_of_walking() {
        let a = Atlas::load(false, true);
        let b = Bounds {
            min_x: 0,
            max_x: 300,
            home: 300,
            scale: 1,
            vertical: true,
            ..Bounds::default()
        };
        let mut p = Player::new(true);
        p.x = 300;
        let mut t = 0;
        let mut positions = vec![];
        while t < 20_000 {
            p.tick(t, Base::Waiting(Phase::Walk), &a, &b);
            assert_ne!(p.clip, "walk");
            positions.push(p.draw_pos(&a));
            t += 10;
        }
        assert!(positions.iter().any(|&y| y < 200), "it hops up the taskbar");
        assert!(positions.iter().all(|&y| (0..=300).contains(&y)));
    }

    #[test]
    fn the_scene_on_a_vertical_taskbar_brings_a_guest() {
        let a = Atlas::load(true, true);
        let b = Bounds {
            min_x: 0,
            max_x: 300,
            home: 300,
            scale: 1,
            vertical: true,
            icons: vec![40, 84, 128].into(),
            glyph: 12,
        };
        let mut p = Player::new(true);
        p.x = 300;
        let mut t = 0;
        while t < 3_000 {
            p.tick(t, Base::Working { sessions: 1 }, &a, &b);
            t += 10;
        }
        p.request(Shot::Scene);
        let mut guest = false;
        let mut shadow = false;
        while t < 15_000 {
            p.tick(t, Base::Attention(Phase::Guard), &a, &b);
            guest |= p.guest.is_some();
            shadow |= p.shadow;
            t += 10;
        }
        assert!(guest && shadow);
        assert_eq!(p.guest, None);
        assert_eq!(p.clip, "attention_guard");
    }

    #[test]
    fn a_scene_stops_when_the_taskbar_turns_horizontal() {
        let a = Atlas::load(false, true);
        let mut b = Bounds {
            min_x: 0,
            max_x: 300,
            home: 300,
            scale: 1,
            vertical: true,
            icons: vec![40, 84, 128].into(),
            glyph: 12,
        };
        let mut p = Player::new(true);
        p.x = 300;
        let mut t = 0;
        while t < 3_000 {
            p.tick(t, Base::Working { sessions: 1 }, &a, &b);
            t += 10;
        }
        p.request(Shot::Scene);
        while p.guest.is_none() && t < 8_000 {
            p.tick(t, Base::Attention(Phase::Guard), &a, &b);
            t += 10;
        }
        assert!(p.guest.is_some());
        b.vertical = false;
        b.icons = Rc::from([]);
        p.tick(t, Base::Attention(Phase::Guard), &a, &b);
        assert_eq!(p.guest, None);
        assert!((0..=300).contains(&p.draw_pos(&a)));
    }

    #[test]
    fn idle_plays_all_its_frames_including_after_the_long_first_one() {
        // the first idle frame lasts 2.5 s: longer than the pause guard
        let a = Atlas::load(false, false);
        let mut p = Player::new(false);
        p.x = 300;
        let mut seen = std::collections::BTreeSet::new();
        let mut t = 0;
        while t < 20_000 {
            p.tick(t, Base::Idle, &a, &bounds());
            if p.clip == "idle" {
                seen.insert(p.frame);
            }
            t += 25;
        }
        assert!(seen.len() > 3, "idle frames seen: {seen:?}");
    }

    #[test]
    fn on_a_light_taskbar_the_white_is_swapped_and_outlined() {
        let draw = |light: bool| {
            let a = Atlas::load_for(true, false, light);
            let mut buf = vec![0u32; 52 * 38];
            a.draw(&mut buf, 52, "idle", 0, 0, 0, 1, false);
            buf
        };
        let dark = draw(false);
        let light = draw(true);
        let has = |b: &[u32], rgb: u32| b.contains(&(0xFF00_0000 | rgb));
        assert!(
            has(&dark, 0xF2F2F2),
            "the pompom is white on a dark taskbar"
        );
        assert!(!has(&dark, LIGHT_OUTLINE));
        assert!(!has(&light, 0xF2F2F2), "no white left on a light taskbar");
        assert!(has(&light, 0xDCE2E8));
        assert!(has(&light, LIGHT_OUTLINE));
        // the rest of the pet is the same
        let orange = 0xFF00_0000 | 0xD87850;
        assert_eq!(
            dark.iter().filter(|&&c| c == orange).count(),
            light.iter().filter(|&&c| c == orange).count()
        );
    }

    #[test]
    fn the_first_tick_at_real_clock_time_does_not_replay_the_past() {
        // Regression: the first tick used to fast-forward from 0 to the wall clock (decades of
        // frames), freezing the UI thread, and with it Explorer's taskbar, for tens of seconds.
        let a = Atlas::load(false, false);
        let now = 1_797_000_000_000; // mid-December 2026, in ms
        for base in [Base::Idle, Base::Working { sessions: 1 }] {
            let mut p = Player::new(false);
            p.x = 300;
            let started = std::time::Instant::now();
            p.tick(now, base, &a, &bounds());
            p.tick(now + 25, base, &a, &bounds());
            assert!(started.elapsed() < std::time::Duration::from_millis(50));
            assert!(p.frame_start >= now, "frame_start {} < now", p.frame_start);
        }
    }

    #[test]
    fn a_clock_that_goes_back_does_not_freeze_the_frames() {
        let a = Atlas::load(false, false);
        let mut p = Player::new(false);
        p.x = 300;
        let t = 1_797_000_000_000;
        run(&mut p, &a, Base::Working { sessions: 1 }, t, 2_000);
        let back = t - 10 * 60_000; // the clock jumped 10 min back
        let mut frames = std::collections::BTreeSet::new();
        for step in 0..100 {
            p.tick(
                back + step * 10,
                Base::Working { sessions: 1 },
                &a,
                &bounds(),
            );
            frames.insert(p.frame);
        }
        assert!(
            frames.len() > 1,
            "frames still move after the clock went back: {frames:?}"
        );
    }

    #[test]
    fn a_late_tick_skips_missed_frames_in_a_few_steps() {
        let a = Atlas::load(false, false);
        let mut p = Player::new(false);
        p.x = 300;
        p.tick(1_000, Base::Working { sessions: 1 }, &a, &bounds());
        p.last_tick = 999_999_999_000; // the pause guard sees no gap...
        p.frame_start = 1_000; // ...but the frames are far behind
        let started = std::time::Instant::now();
        p.tick(
            1_000_000_000_000,
            Base::Working { sessions: 1 },
            &a,
            &bounds(),
        );
        assert!(started.elapsed() < std::time::Duration::from_millis(50));
    }

    #[test]
    fn switching_to_the_default_theme_during_hat_fall_goes_on_with_idle() {
        let ny = Atlas::load(true, false);
        let a = Atlas::load(false, false);
        let mut p = Player::new(false);
        p.x = 300;
        run(&mut p, &ny, Base::Idle, 0, 3_000);
        p.request(Shot::HatFall);
        p.request(Shot::HatFall);
        run(&mut p, &ny, Base::Idle, 3_000, 500);
        assert_eq!(p.clip, "hat_fall");
        p.atlas_changed(&a, 3_500);
        assert_eq!(p.clip, "idle");
        let seen = run(&mut p, &a, Base::Idle, 3_500, 5_000);
        assert!(!seen.contains(&"hat_fall"), "{seen:?}");
    }
}
