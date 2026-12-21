//! The small "SMS" bubble next to the pet (above a bottom taskbar, below a top one, beside a side
//! one): a top-most layered window with per-pixel alpha.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HWND, POINT, RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, DT_CALCRECT, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE,
    DT_VCENTER, DeleteObject, GdiFlush, HFONT, HGDIOBJ, SelectObject, SetBkMode, SetTextColor,
    TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HWND_TOPMOST, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, ShowWindow, ULW_ALPHA, UpdateLayeredWindow,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::gfx::{self, Dib, rgb};
use crate::taskbar::{Anchor, Edge, wide};

pub const CLASS: &str = "ClawdyBubble";
/// Sizes at 100 % scale: the tail's length, the body's corner radius, and the room kept between
/// the bubble and the screen's edge.
const TAIL: f32 = 6.0;
const RADIUS: f32 = 7.0;
const MARGIN: f32 = 4.0;

pub struct Bubble {
    hwnd: HWND,
    /// Text, tail tip and size of the bubble on screen.
    shown: Option<Shown>,
}

struct Shown {
    text: String,
    anchor: Anchor,
    scale: f32,
    size: (i32, i32),
    /// The text's own size, measured once: drawn again for a moved tail, it is not measured again.
    text_size: (i32, i32),
    /// Where the tail is along the body's side (see `origin`).
    tail_at: i32,
}

/// What `render` drew: the bubble's size, where its tail is (see `origin`) and the text's size.
#[derive(Default)]
struct Drawn {
    size: (i32, i32),
    tail_at: i32,
    text_size: (i32, i32),
}

impl Drop for Bubble {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.hwnd) };
    }
}

impl Bubble {
    pub fn new() -> Option<Bubble> {
        let class = wide(CLASS);
        let title = wide("Clawdy bubble");
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            )
        };
        (!hwnd.is_null()).then_some(Bubble { hwnd, shown: None })
    }

    /// Shows `text` with the tail's tip at `anchor` (next to the pet, outside the taskbar),
    /// the bubble on the side away from the taskbar.
    pub fn show(&mut self, text: &str, anchor: Anchor, scale: f32) {
        let mut measured = None;
        if let Some(s) = self
            .shown
            .as_mut()
            .filter(|s| s.text == text && s.anchor.edge == anchor.edge && s.scale == scale)
        {
            if s.anchor == anchor {
                return;
            }
            measured = Some(s.text_size).filter(|size| *size != (0, 0));
            let (x, y, tail_at) = origin(anchor, s.size, scale, gfx::screen_size());
            if tail_at == s.tail_at {
                // same bubble, the pet moved: just move the window
                unsafe {
                    SetWindowPos(
                        self.hwnd,
                        HWND_TOPMOST,
                        x,
                        y,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
                s.anchor = anchor;
                return;
            }
            // held at the screen's edge, the tail moves along the body: draw it again (on every
            // step of a pet walking there, so with the text's size as it was measured)
        }
        let font = gfx::font((13.0 * scale).round() as i32, 600);
        let drawn = self.render(text, anchor, scale, font, measured);
        unsafe { DeleteObject(font as HGDIOBJ) };
        // remembered even when drawing failed, so it is not retried every tick
        let drawn = drawn.unwrap_or_default();
        self.shown = Some(Shown {
            text: text.to_owned(),
            anchor,
            scale,
            size: drawn.size,
            text_size: drawn.text_size,
            tail_at: drawn.tail_at,
        });
    }

    /// Draws the bubble and shows it. `measured`: the text's size, when the same text was drawn
    /// before at this scale.
    fn render(
        &self,
        text: &str,
        anchor: Anchor,
        scale: f32,
        font: HFONT,
        measured: Option<(i32, i32)>,
    ) -> Option<Drawn> {
        let px = |v: f32| (v * scale).round() as i32;
        let (pad_x, pad_y, tail, radius) = (px(12.0), px(7.0), px(TAIL), px(RADIUS));
        let theme = gfx::theme();

        let (tw, th) = match measured {
            Some(size) => size,
            None => {
                let probe = Dib::new(1, 1)?;
                let mut r = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                unsafe { SelectObject(probe.dc, font as HGDIOBJ) };
                gfx::text(
                    probe.dc,
                    text,
                    &mut r,
                    DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
                );
                (r.right - r.left, r.bottom - r.top)
            }
        };
        let body = (tw + 2 * pad_x, th + 2 * pad_y);
        let (w, h, body_x, body_y) = match anchor.edge {
            Edge::Bottom => (body.0, body.1 + tail, 0, 0),
            Edge::Top => (body.0, body.1 + tail, 0, tail),
            Edge::Left => (body.0 + tail, body.1, tail, 0),
            Edge::Right => (body.0 + tail, body.1, 0, 0),
        };

        let (x, y, tail_at) = origin(anchor, (w, h), scale, gfx::screen_size());

        let mut dib = Dib::new(w, h)?;
        let mask = shape(
            (w, h),
            (body_x, body_y),
            body,
            tail,
            tail_at,
            radius,
            anchor.edge,
        );
        let (bg, border) = (0xFF00_0000 | theme.bg, 0xFF00_0000 | theme.muted);
        {
            let buf = dib.pixels();
            for (i, inside) in mask.iter().enumerate() {
                if !inside {
                    continue;
                }
                let (x, y) = ((i as i32) % w, (i as i32) / w);
                let edge = [(-1, 0), (1, 0), (0, -1), (0, 1)].iter().any(|(dx, dy)| {
                    let (nx, ny) = (x + dx, y + dy);
                    nx < 0 || ny < 0 || nx >= w || ny >= h || !mask[(ny * w + nx) as usize]
                });
                buf[i] = if edge { border } else { bg };
            }
        }

        unsafe {
            SelectObject(dib.dc, font as HGDIOBJ);
            SetBkMode(dib.dc, TRANSPARENT as _);
            SetTextColor(dib.dc, rgb(theme.fg));
        }
        let mut tr = RECT {
            left: body_x,
            top: body_y,
            right: body_x + body.0,
            bottom: body_y + body.1,
        };
        gfx::text(
            dib.dc,
            text,
            &mut tr,
            DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOPREFIX,
        );
        unsafe { GdiFlush() };
        // GDI text clears alpha; the bubble is opaque, so restore alpha inside the shape.
        for (pixel, inside) in dib.pixels().iter_mut().zip(&mask) {
            if *inside {
                *pixel |= 0xFF00_0000;
            }
        }

        let dst = POINT { x, y };
        let size = SIZE { cx: w, cy: h };
        let src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            UpdateLayeredWindow(
                self.hwnd,
                null_mut(),
                &dst,
                &size,
                dib.dc,
                &src,
                0,
                &blend,
                ULW_ALPHA,
            );
            ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        Some(Drawn {
            size: (w, h),
            tail_at,
            text_size: (tw, th),
        })
    }

    pub fn hide(&mut self) {
        if self.shown.take().is_some() {
            unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        }
    }
}

/// Top-left corner of a `w`×`h` bubble whose tail points at `anchor`, and where the tail is
/// along the body's side (from the bubble's left or top edge). The bubble is centred on the
/// anchor and kept on the screen (PROTOCOL §5.4): near the screen's edge only the body shifts,
/// and the tail stays at the pet as far as the straight part of the body's side goes.
fn origin(
    anchor: Anchor,
    (w, h): (i32, i32),
    scale: f32,
    (screen_w, screen_h): (i32, i32),
) -> (i32, i32, i32) {
    let px = |v: f32| (v * scale).round() as i32;
    let (margin, inset) = (px(MARGIN), px(RADIUS) + px(TAIL));
    let fit = |at: i32, size: i32, total: i32| {
        (at - size / 2).clamp(margin, (total - size - margin).max(margin))
    };
    // a side too short for a straight part keeps the tail in its middle
    let tail_at = |at: i32, size: i32| {
        if size < 2 * inset {
            size / 2
        } else {
            at.clamp(inset, size - inset)
        }
    };
    match anchor.edge {
        Edge::Bottom | Edge::Top => {
            let x = fit(anchor.x, w, screen_w);
            let y = if anchor.edge == Edge::Bottom {
                anchor.y - h
            } else {
                anchor.y
            };
            (x, y, tail_at(anchor.x - x, w))
        }
        Edge::Left | Edge::Right => {
            let x = if anchor.edge == Edge::Left {
                anchor.x
            } else {
                anchor.x - w
            };
            let y = fit(anchor.y, h, screen_h);
            (x, y, tail_at(anchor.y - y, h))
        }
    }
}

/// A rounded body (`body` size at `body_at`) inside a `w`×`h` canvas, with a tail of length
/// `tail` pointing at the taskbar's `edge` from `tail_at` along the body's side.
fn shape(
    (w, h): (i32, i32),
    (bx, by): (i32, i32),
    (bw, bh): (i32, i32),
    tail: i32,
    tail_at: i32,
    r: i32,
    edge: Edge,
) -> Vec<bool> {
    let mut mask = vec![false; (w * h) as usize];
    let rf = r as f32;
    for y in 0..h {
        for x in 0..w {
            let (ix, iy) = (x - bx, y - by);
            let in_body = ix >= 0 && iy >= 0 && ix < bw && iy < bh && {
                let cx = ix.clamp(r, bw - r - 1);
                let cy = iy.clamp(r, bh - r - 1);
                let (dx, dy) = ((ix - cx) as f32, (iy - cy) as f32);
                dx * dx + dy * dy <= rf * rf
            };
            // distance into the tail from its base, and offset from the tail's centre line
            let (depth, off) = match edge {
                Edge::Bottom => (y - bh, x - tail_at),
                Edge::Top => (tail - 1 - y, x - tail_at),
                Edge::Left => (tail - 1 - x, y - tail_at),
                Edge::Right => (x - bw, y - tail_at),
            };
            let in_tail = (0..tail).contains(&depth) && off.abs() < tail - depth;
            mask[(y * w + x) as usize] = in_body || in_tail;
        }
    }
    mask
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: (i32, i32) = (2560, 1440);

    #[test]
    fn bubble_stays_on_screen_and_its_tail_at_the_pet() {
        let at = |x, y, edge| Anchor { x, y, edge };
        let size = (200, 40);
        // room on both sides: centred on the anchor, the tail in the middle of the side
        assert_eq!(
            origin(at(2000, 1390, Edge::Bottom), size, 1.0, SCREEN),
            (1900, 1350, 100)
        );
        assert_eq!(
            origin(at(2510, 700, Edge::Right), size, 1.0, SCREEN),
            (2310, 680, 20)
        );
        // the pet at the left end of the taskbar: the body moves in, the tail stays at the pet
        assert_eq!(
            origin(at(26, 1390, Edge::Bottom), size, 1.0, SCREEN),
            (4, 1350, 22)
        );
        // nearer the corner than the body's round corner: the tail stops at the straight part
        assert_eq!(
            origin(at(10, 1390, Edge::Bottom), size, 1.0, SCREEN),
            (4, 1350, 13)
        );
        assert_eq!(
            origin(at(2550, 50, Edge::Top), size, 1.0, SCREEN),
            (2356, 50, 187)
        );
        assert_eq!(
            origin(at(50, 10, Edge::Left), size, 1.0, SCREEN),
            (50, 4, 13)
        );
        // a bubble that was not drawn (no size) never asks for a redraw
        assert_eq!(
            origin(at(26, 1390, Edge::Bottom), (0, 0), 1.0, SCREEN),
            (26, 1390, 0)
        );
    }
}
