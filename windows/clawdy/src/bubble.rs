//! The small "SMS" bubble above the pet: a top-most layered window with per-pixel alpha.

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
use crate::taskbar::wide;

pub const CLASS: &str = "ClawdyBubble";

pub struct Bubble {
    hwnd: HWND,
    /// Text, tail tip and size of the bubble on screen.
    shown: Option<Shown>,
}

struct Shown {
    text: String,
    tip: (i32, i32),
    size: (i32, i32),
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

    /// Shows `text` with the tail's tip at (`tip_x`, `tip_y`) in screen pixels.
    pub fn show(&mut self, text: &str, tip_x: i32, tip_y: i32, scale: f32) {
        if let Some(s) = self.shown.as_mut().filter(|s| s.text == text) {
            if s.tip != (tip_x, tip_y) {
                // same bubble, the pet moved: just move the window
                let (w, h) = s.size;
                unsafe {
                    SetWindowPos(
                        self.hwnd,
                        HWND_TOPMOST,
                        tip_x - w / 2,
                        tip_y - h,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
                s.tip = (tip_x, tip_y);
            }
            return;
        }
        let font = gfx::font((13.0 * scale).round() as i32, 600);
        let size = self.render(text, tip_x, tip_y, scale, font);
        unsafe { DeleteObject(font as HGDIOBJ) };
        if let Some(size) = size {
            self.shown = Some(Shown {
                text: text.to_owned(),
                tip: (tip_x, tip_y),
                size,
            });
        }
    }

    /// Draws the bubble and shows it; returns its size.
    fn render(
        &self,
        text: &str,
        tip_x: i32,
        tip_y: i32,
        scale: f32,
        font: HFONT,
    ) -> Option<(i32, i32)> {
        let px = |v: f32| (v * scale).round() as i32;
        let (pad_x, pad_y, tail, radius) = (px(12.0), px(7.0), px(6.0), px(7.0));
        let theme = gfx::theme();

        // Measure the text.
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
        drop(probe);
        let (tw, th) = (r.right - r.left, r.bottom - r.top);
        let (w, body_h) = (tw + 2 * pad_x, th + 2 * pad_y);
        let h = body_h + tail;

        let dib = Dib::new(w, h)?;
        let mask = shape(w, body_h, tail, radius);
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
            left: 0,
            top: 0,
            right: w,
            bottom: body_h,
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

        let dst = POINT {
            x: tip_x - w / 2,
            y: tip_y - h,
        };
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
        Some((w, h))
    }

    pub fn hide(&mut self) {
        if self.shown.take().is_some() {
            unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        }
    }
}

/// Rounded rectangle `w`×`body_h` with a downward tail of height `tail` in the middle.
fn shape(w: i32, body_h: i32, tail: i32, r: i32) -> Vec<bool> {
    let h = body_h + tail;
    let mut mask = vec![false; (w * h) as usize];
    let rf = r as f32;
    for y in 0..h {
        for x in 0..w {
            let inside = if y < body_h {
                let cx = if x < r {
                    r
                } else if x >= w - r {
                    w - r - 1
                } else {
                    x
                };
                let cy = if y < r {
                    r
                } else if y >= body_h - r {
                    body_h - r - 1
                } else {
                    y
                };
                let (dx, dy) = ((x - cx) as f32, (y - cy) as f32);
                dx * dx + dy * dy <= rf * rf
            } else {
                let half = tail - (y - body_h);
                (x - w / 2).abs() < half
            };
            mask[(y * w + x) as usize] = inside;
        }
    }
    mask
}
