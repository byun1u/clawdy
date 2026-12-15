//! Placeholder pixel frames for the PoC. Final art will come from `shared/sprites/`.

pub const W: usize = 18;
pub const H: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame {
    Stand,
    Blink,
    WalkA,
    WalkB,
    Wave,
    TypeA,
    TypeB,
    SleepA,
    SleepB,
}

// '.' transparent, 'o' body, 'k' eye, 'g' laptop, 'z' sleep letters.
const STAND: [&str; H] = [
    "..................",
    "..................",
    "....oooooooooo....",
    "....oooooooooo....",
    "..ooookooookoooo..",
    "....oooooooooo....",
    "....oooooooooo....",
    "....oooooooooo....",
    ".....o.o..o.o.....",
    ".....o.o..o.o.....",
];
const BLINK: [&str; H] = [
    "..................",
    "..................",
    "....oooooooooo....",
    "....oooooooooo....",
    "..oooooooooooooo..",
    "....oooooooooo....",
    "....oooooooooo....",
    "....oooooooooo....",
    ".....o.o..o.o.....",
    ".....o.o..o.o.....",
];
const WALK_A: [&str; H] = [
    "..................",
    "..................",
    "....oooooooooo....",
    "....oooooooooo....",
    "..ooookooookoooo..",
    "....oooooooooo....",
    "....oooooooooo....",
    "....oooooooooo....",
    ".....o.o..o.o.....",
    "....o...o..o.o....",
];
const WALK_B: [&str; H] = [
    "..................",
    "..................",
    "....oooooooooo....",
    "....oooooooooo....",
    "..ooookooookoooo..",
    "....oooooooooo....",
    "....oooooooooo....",
    "....oooooooooo....",
    ".....o.o..o.o.....",
    ".....o.o.o...o....",
];
const WAVE: [&str; H] = [
    "..................",
    "..................",
    "....oooooooooo.oo.",
    "....oooooooooo.oo.",
    "..ooookooookoo....",
    "....oooooooooo....",
    "....oooooooooo....",
    "....oooooooooo....",
    ".....o.o..o.o.....",
    ".....o.o..o.o.....",
];
const TYPE_A: [&str; H] = [
    "..................",
    "..................",
    "....oooooooooo....",
    "....oooooooooo....",
    "..ookoooookooooo..",
    "ggg.oooooooooo....",
    "ggg.oooooooooo....",
    "ggg.oooooooooo....",
    "ggg.oo.o..o.o.....",
    "ggggggg..o.o......",
];
const TYPE_B: [&str; H] = [
    "..................",
    "..................",
    "....oooooooooo....",
    "....oooooooooo....",
    "..ookoooookooooo..",
    "ggg.oooooooooo....",
    "ggg.oooooooooo....",
    "ggg.oooooooooo....",
    "ggg.o..o..o.o.....",
    "gggggggo.o.o......",
];
const SLEEP_A: [&str; H] = [
    "..................",
    "...........z......",
    "..................",
    "..................",
    "..................",
    "..................",
    "....oooooooooo....",
    "..ookkooookkoooo..",
    "....oooooooooo....",
    "...oooooooooooo...",
];
const SLEEP_B: [&str; H] = [
    ".............z....",
    "..................",
    "..........z.......",
    "..................",
    "..................",
    "..................",
    "....oooooooooo....",
    "..ookkooookkoooo..",
    "....oooooooooo....",
    "...oooooooooooo...",
];

/// Premultiplied BGRA as stored in a 32-bit DIB: 0xAARRGGBB.
fn color(c: u8) -> u32 {
    match c {
        b'o' => 0xFF_D9_77_57,
        b'k' => 0xFF_1A_1A_1A,
        b'g' => 0xFF_8A_8A_8A,
        b'z' => 0xFF_E6_E6_E6,
        _ => 0,
    }
}

pub fn rows(frame: Frame) -> &'static [&'static str; H] {
    match frame {
        Frame::Stand => &STAND,
        Frame::Blink => &BLINK,
        Frame::WalkA => &WALK_A,
        Frame::WalkB => &WALK_B,
        Frame::Wave => &WAVE,
        Frame::TypeA => &TYPE_A,
        Frame::TypeB => &TYPE_B,
        Frame::SleepA => &SLEEP_A,
        Frame::SleepB => &SLEEP_B,
    }
}

/// Draws `frame` into a top-down 32-bit pixel buffer of `buf_w` pixels per row,
/// at (`x`, `y`), each sprite pixel becoming a `scale`×`scale` block.
pub fn draw(buf: &mut [u32], buf_w: usize, frame: Frame, x: i32, y: i32, scale: i32, flip: bool) {
    let buf_h = buf.len() / buf_w;
    for (sy, row) in rows(frame).iter().enumerate() {
        for (sx, &c) in row.as_bytes().iter().enumerate() {
            let px = color(c);
            if px == 0 {
                continue;
            }
            let col = if flip { W - 1 - sx } else { sx } as i32;
            for dy in 0..scale {
                let py = y + sy as i32 * scale + dy;
                if py < 0 || py as usize >= buf_h {
                    continue;
                }
                for dx in 0..scale {
                    let pxx = x + col * scale + dx;
                    if pxx < 0 || pxx as usize >= buf_w {
                        continue;
                    }
                    buf[py as usize * buf_w + pxx as usize] = px;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_frame_is_w_by_h() {
        use Frame::*;
        for f in [Stand, Blink, WalkA, WalkB, Wave, TypeA, TypeB, SleepA, SleepB] {
            for row in rows(f) {
                assert_eq!(row.len(), W, "{f:?}: {row}");
            }
        }
    }
}
