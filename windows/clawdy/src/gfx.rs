//! Small GDI helpers shared by the bubble and the popup.

use std::ptr::null_mut;

use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, CreateFontW,
    CreateSolidBrush, DIB_RGB_COLORS, DeleteDC, DeleteObject, DrawTextW, FillRect, GetDC, HBITMAP,
    HDC, HFONT, HGDIOBJ, ReleaseDC, SelectObject,
};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};

use crate::taskbar::wide;

/// Windows COLORREF from 0xRRGGBB.
pub const fn rgb(c: u32) -> u32 {
    ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF)
}

pub struct Theme {
    pub bg: u32,
    pub fg: u32,
    pub muted: u32,
    pub hover: u32,
    pub accent: u32,
    pub attention: u32,
}

/// Follows the Windows "default Windows mode" (the taskbar's light/dark setting).
pub fn theme() -> Theme {
    let light = read_dword(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
        "SystemUsesLightTheme",
    )
    .unwrap_or(0)
        != 0;
    if light {
        Theme { bg: 0xF9F9F9, fg: 0x1A1A1A, muted: 0x5F5F5F, hover: 0xEAEAEA, accent: 0x2F7FD1, attention: 0xD97757 }
    } else {
        Theme { bg: 0x2B2B2B, fg: 0xF2F2F2, muted: 0xA8A8A8, hover: 0x3A3A3A, accent: 0x6CB4FF, attention: 0xE8896B }
    }
}

pub fn read_dword(key: &str, name: &str) -> Option<u32> {
    let key = wide(key);
    let name = wide(name);
    let mut value: u32 = 0;
    let mut size = 4u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        )
    };
    (rc == 0).then_some(value)
}

/// "Segoe UI Variable Text" (Windows 11) with "Segoe UI" fallback, `px` pixels tall.
pub fn font(px: i32, weight: i32) -> HFONT {
    let face = wide("Segoe UI Variable Text");
    unsafe { CreateFontW(-px, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr()) }
}

pub fn fill(dc: HDC, r: RECT, color: u32) {
    unsafe {
        let brush = CreateSolidBrush(rgb(color));
        FillRect(dc, &r, brush);
        DeleteObject(brush as HGDIOBJ);
    }
}

pub fn text(dc: HDC, s: &str, r: &mut RECT, flags: u32) -> i32 {
    let mut w: Vec<u16> = s.encode_utf16().collect();
    unsafe { DrawTextW(dc, w.as_mut_ptr(), w.len() as i32, r, flags) }
}

/// A top-down 32-bit premultiplied-BGRA bitmap selected into its own memory DC.
pub struct Dib {
    pub dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    pub w: i32,
    pub h: i32,
}

impl Dib {
    pub fn new(w: i32, h: i32) -> Option<Dib> {
        if w <= 0 || h <= 0 {
            return None;
        }
        unsafe {
            let screen = GetDC(null_mut());
            let dc = CreateCompatibleDC(screen);
            ReleaseDC(null_mut(), screen);

            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = w;
            bmi.bmiHeader.biHeight = -h; // top-down
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB as _;

            let mut bits: *mut std::ffi::c_void = null_mut();
            let bitmap = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bitmap as HGDIOBJ);
            Some(Dib { dc, bitmap, old, bits: bits.cast(), w, h })
        }
    }

    /// The pixels, row by row. GDI must not draw into the DC while this slice is in use.
    #[allow(clippy::mut_from_ref)]
    pub fn pixels(&self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize) }
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap as HGDIOBJ);
            DeleteDC(self.dc);
        }
    }
}
