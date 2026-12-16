//! The right-click menu, drawn like the waiting list (theme, fonts, rounded corners) instead of
//! a classic Win32 menu, which ignores dark mode. Sections replace submenus.

use std::cell::RefCell;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DT_LEFT, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, EndPaint, HDC, HFONT, HGDIOBJ,
    InvalidateRect, PAINTSTRUCT, SRCCOPY, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::gfx::{self, Theme, rgb};
use crate::taskbar::wide;

pub const CLASS: &str = "ClawdyMenu";

#[derive(Clone, Debug)]
pub enum Item {
    Header(String),
    /// A choice: `checked` draws a check mark; disabled items are greyed and not clickable.
    Choice { id: usize, text: String, checked: bool, enabled: bool },
    Separator,
}

struct State {
    items: Vec<Item>,
    tops: Vec<(i32, i32)>,
    hover: Option<usize>,
    theme: Theme,
    fonts: [HFONT; 2],
    scale: f32,
    target: HWND,
    msg: u32,
    opened_at: std::time::Instant,
}

impl Drop for State {
    fn drop(&mut self) {
        for f in self.fonts {
            unsafe { DeleteObject(f as HGDIOBJ) };
        }
    }
}

thread_local! {
    static MENU: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Opens the menu with its bottom-right corner at (`x`, `y`); a click posts `msg` with the item
/// id in WPARAM to `target`.
pub fn open(items: Vec<Item>, x: i32, y: i32, scale: f32, target: HWND, msg: u32) {
    let px = |v: f32| (v * scale).round() as i32;
    let mut tops = Vec::new();
    let mut h = px(6.0);
    for it in &items {
        let ih = match it {
            Item::Header(_) => px(26.0),
            Item::Choice { .. } => px(30.0),
            Item::Separator => px(9.0),
        };
        tops.push((h, ih));
        h += ih;
    }
    h += px(6.0);
    let w = px(250.0);
    let class = wide(CLASS);
    let title = wide("Clawdy menu");
    let theme = gfx::theme();
    let fonts = [gfx::font(px(14.0), 400), gfx::font(px(12.0), 600)];
    MENU.with(|m| {
        *m.borrow_mut() = Some(State {
            items,
            tops,
            hover: None,
            theme,
            fonts,
            scale,
            target,
            msg,
            opened_at: std::time::Instant::now(),
        })
    });
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            (x - w).max(0),
            (y - h).max(0),
            w,
            h,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        )
    };
    if hwnd.is_null() {
        MENU.with(|m| *m.borrow_mut() = None);
        return;
    }
    let dark: u32 = MENU.with(|m| m.borrow().as_ref().map_or(1, |s| (s.theme.bg < 0x808080) as u32));
    let round: u32 = 2;
    unsafe {
        DwmSetWindowAttribute(hwnd, 20, (&dark as *const u32).cast(), 4);
        DwmSetWindowAttribute(hwnd, 33, (&round as *const u32).cast(), 4);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }
}

fn item_at(s: &State, y: i32) -> Option<usize> {
    s.tops
        .iter()
        .position(|(t, h)| y >= *t && y < t + h)
        .filter(|&i| matches!(s.items[i], Item::Choice { enabled: true, .. }))
}

pub unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            MENU.with(|m| {
                if let Ok(g) = m.try_borrow() {
                    if let Some(s) = g.as_ref() {
                        paint(hwnd, hdc, s);
                    }
                }
            });
            unsafe { EndPaint(hwnd, &ps) };
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEMOVE => {
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            MENU.with(|m| {
                if let Ok(mut g) = m.try_borrow_mut() {
                    if let Some(s) = g.as_mut() {
                        let h = item_at(s, y);
                        if h != s.hover {
                            s.hover = h;
                            unsafe { InvalidateRect(hwnd, null(), 0) };
                        }
                    }
                }
            });
            0
        }
        WM_LBUTTONUP => {
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            let hit = MENU.with(|m| {
                m.try_borrow().ok().and_then(|g| {
                    g.as_ref().and_then(|s| {
                        item_at(s, y).and_then(|i| match s.items[i] {
                            Item::Choice { id, .. } => Some((id, s.target, s.msg)),
                            _ => None,
                        })
                    })
                })
            });
            if let Some((id, target, m)) = hit {
                unsafe {
                    DestroyWindow(hwnd);
                    PostMessageW(target, m, id, 0);
                }
            }
            0
        }
        WM_KEYDOWN if wp == 0x1B => {
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_ACTIVATE if (wp & 0xFFFF) as u32 == WA_INACTIVE => {
            // The click that opened us went to the taskbar; Explorer may take focus right after.
            let fresh = MENU.with(|m| {
                m.try_borrow()
                    .ok()
                    .is_some_and(|g| g.as_ref().is_some_and(|s| s.opened_at.elapsed().as_millis() < 400))
            });
            unsafe {
                if fresh {
                    SetForegroundWindow(hwnd);
                } else {
                    DestroyWindow(hwnd);
                }
            }
            0
        }
        WM_DESTROY => {
            MENU.with(|m| {
                if let Ok(mut g) = m.try_borrow_mut() {
                    *g = None;
                }
            });
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn paint(hwnd: HWND, hdc: HDC, s: &State) {
    let t = &s.theme;
    let px = |v: f32| (v * s.scale).round() as i32;
    unsafe {
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        let (w, h) = (rc.right, rc.bottom);
        let dc = CreateCompatibleDC(hdc);
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        let old = SelectObject(dc, bmp as HGDIOBJ);
        SetBkMode(dc, TRANSPARENT as _);
        gfx::fill(dc, RECT { left: 0, top: 0, right: w, bottom: h }, t.bg);
        for (i, it) in s.items.iter().enumerate() {
            let (top, ih) = s.tops[i];
            match it {
                Item::Header(text) => {
                    SelectObject(dc, s.fonts[1] as HGDIOBJ);
                    SetTextColor(dc, rgb(t.muted));
                    let mut r = RECT { left: px(14.0), top, right: w - px(10.0), bottom: top + ih };
                    gfx::text(dc, text, &mut r, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
                }
                Item::Separator => {
                    let y = top + ih / 2;
                    gfx::fill(dc, RECT { left: px(10.0), top: y, right: w - px(10.0), bottom: y + 1 }, t.hover);
                }
                Item::Choice { text, checked, enabled, .. } => {
                    if s.hover == Some(i) {
                        gfx::fill(dc, RECT { left: px(5.0), top, right: w - px(5.0), bottom: top + ih }, t.hover);
                    }
                    SelectObject(dc, s.fonts[0] as HGDIOBJ);
                    SetTextColor(dc, rgb(if *enabled { t.fg } else { t.muted }));
                    if *checked {
                        let mut r = RECT { left: px(12.0), top, right: px(32.0), bottom: top + ih };
                        gfx::text(dc, "✓", &mut r, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
                    }
                    let mut r = RECT { left: px(34.0), top, right: w - px(10.0), bottom: top + ih };
                    gfx::text(dc, text, &mut r, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
                }
            }
        }
        BitBlt(hdc, 0, 0, w, h, dc, 0, 0, SRCCOPY);
        SelectObject(dc, old);
        DeleteObject(bmp as HGDIOBJ);
        DeleteDC(dc);
    }
}
