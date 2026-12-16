//! The right-click menu, drawn like the waiting list (system light/dark theme, rounded corners)
//! instead of a classic Win32 menu, which ignores dark mode. Settings with several choices open
//! a submenu beside the row on hover; the submenu never takes the focus, so the main menu stays
//! active and closes both when the user clicks elsewhere.

use std::cell::RefCell;
use std::ptr::{null, null_mut};
use std::time::Instant;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DT_LEFT, DT_NOPREFIX, DT_RIGHT,
    DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, EndPaint, HDC, HFONT, HGDIOBJ,
    InvalidateRect, PAINTSTRUCT, SRCCOPY, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::gfx::{self, Theme, rgb};
use crate::taskbar::wide;

pub const CLASS: &str = "ClawdyMenu";
const WM_MOUSELEAVE: u32 = 0x02A3;

#[derive(Clone, Debug)]
pub enum Item {
    /// A command or a choice: `checked` draws a check mark; disabled items are greyed out.
    Choice {
        id: usize,
        text: String,
        checked: bool,
        enabled: bool,
    },
    /// A row that opens a submenu.
    Sub {
        text: String,
        items: Vec<Item>,
    },
    Separator,
}

/// Sizes at 100 % scale.
const PAD: f32 = 4.0; // inner padding of the menu
const ROW: f32 = 28.0;
const SEP: f32 = 9.0;
const INSET: f32 = 30.0; // text start (room for the check mark)
const RIGHT: f32 = 14.0;
const CHEVRON: f32 = 18.0;
const FONT: f32 = 13.0;

struct Level {
    hwnd: HWND,
    items: Vec<Item>,
    tops: Vec<(i32, i32)>,
    hover: Option<usize>,
    tracking: bool,
    /// For the main menu: the row whose submenu is open.
    open_sub: Option<usize>,
}

struct Menu {
    levels: Vec<Level>,
    theme: Theme,
    font: HFONT,
    scale: f32,
    target: HWND,
    msg: u32,
    opened_at: Instant,
}

impl Drop for Menu {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.font as HGDIOBJ) };
    }
}

thread_local! {
    static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
    static CLOSED_AT: RefCell<Option<Instant>> = const { RefCell::new(None) };
}

pub fn is_open() -> bool {
    MENU.with(|m| m.try_borrow().map(|g| g.is_some()).unwrap_or(true))
}

/// True right after the menu closed: the click on the pet that closed it must not reopen it.
pub fn just_closed() -> bool {
    CLOSED_AT.with(|c| c.borrow().is_some_and(|t| t.elapsed().as_millis() < 400))
}

/// Whether `hwnd` is the menu or its submenu.
pub fn contains(hwnd: HWND) -> bool {
    MENU.with(|m| {
        m.try_borrow().ok().is_some_and(|g| {
            g.as_ref()
                .is_some_and(|s| s.levels.iter().any(|l| l.hwnd == hwnd))
        })
    })
}

fn px(scale: f32, v: f32) -> i32 {
    (v * scale).round() as i32
}

/// Row tops and heights, and the menu's size.
fn measure(items: &[Item], font: HFONT, scale: f32) -> (Vec<(i32, i32)>, i32, i32) {
    let mut tops = Vec::new();
    let mut h = px(scale, PAD);
    let mut text_w = 0;
    let mut has_sub = false;
    for it in items {
        let ih = match it {
            Item::Separator => px(scale, SEP),
            Item::Choice { text, .. } => {
                text_w = text_w.max(gfx::text_width(font, text));
                px(scale, ROW)
            }
            Item::Sub { text, .. } => {
                has_sub = true;
                text_w = text_w.max(gfx::text_width(font, text));
                px(scale, ROW)
            }
        };
        tops.push((h, ih));
        h += ih;
    }
    h += px(scale, PAD);
    let chevron = if has_sub { px(scale, CHEVRON) } else { 0 };
    let w = (px(scale, INSET) + text_w + chevron + px(scale, RIGHT)).max(px(scale, 150.0));
    (tops, w, h)
}

fn create(x: i32, y: i32, w: i32, h: i32, dark: bool, sub: bool) -> HWND {
    let class = wide(CLASS);
    let title = wide("Clawdy menu");
    let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | if sub { WS_EX_NOACTIVATE } else { 0 };
    let hwnd = unsafe {
        CreateWindowExW(
            ex,
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            x,
            y,
            w,
            h,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        )
    };
    if !hwnd.is_null() {
        let dark = dark as u32;
        let round: u32 = 2; // DWMWCP_ROUND
        unsafe {
            DwmSetWindowAttribute(hwnd, 20, (&dark as *const u32).cast(), 4);
            DwmSetWindowAttribute(hwnd, 33, (&round as *const u32).cast(), 4);
        }
    }
    hwnd
}

/// Opens the menu at the cursor (`x`, `y`): above and to the left of it when there is room
/// (a bottom taskbar), else below or to the right (a top or left taskbar). A click posts `msg`
/// with the item id in WPARAM to `target`.
pub fn open(items: Vec<Item>, x: i32, y: i32, scale: f32, target: HWND, msg: u32) {
    close();
    let theme = gfx::theme();
    let font = gfx::font(px(scale, FONT), 400);
    let (tops, w, h) = measure(&items, font, scale);
    let (screen_w, screen_h) =
        unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let left = if x - w >= 0 { x - w } else { x }.clamp(0, (screen_w - w).max(0));
    let top = if y - h >= 0 { y - h } else { y }.clamp(0, (screen_h - h).max(0));
    let dark = theme.bg < 0x808080;
    MENU.with(|m| {
        *m.borrow_mut() = Some(Menu {
            levels: Vec::new(),
            theme,
            font,
            scale,
            target,
            msg,
            opened_at: Instant::now(),
        })
    });
    let hwnd = create(left, top, w, h, dark, false);
    if hwnd.is_null() {
        MENU.with(|m| *m.borrow_mut() = None);
        return;
    }
    MENU.with(|m| {
        if let Some(menu) = m.borrow_mut().as_mut() {
            menu.levels.push(Level {
                hwnd,
                items,
                tops,
                hover: None,
                tracking: false,
                open_sub: None,
            });
        }
    });
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }
}

pub fn close() {
    let root = MENU.with(|m| {
        m.try_borrow()
            .ok()
            .and_then(|g| g.as_ref().and_then(|s| s.levels.first().map(|l| l.hwnd)))
    });
    if let Some(h) = root {
        unsafe { DestroyWindow(h) };
    }
}

/// Opens the submenu of row `index` of the main menu beside that row.
fn open_sub(index: usize) {
    let plan = MENU.with(|m| {
        let g = m.try_borrow().ok()?;
        let s = g.as_ref()?;
        let root = s.levels.first()?;
        let Item::Sub { items, .. } = &root.items[index] else {
            return None;
        };
        let (tops, w, h) = measure(items, s.font, s.scale);
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        unsafe { GetWindowRect(root.hwnd, &mut rc) };
        let gap = px(s.scale, 2.0);
        let x = if rc.left - w - gap >= 0 {
            rc.left - w - gap
        } else {
            rc.right + gap
        };
        let row_top = rc.top + root.tops[index].0 - px(s.scale, PAD);
        let screen_h = unsafe { GetSystemMetrics(SM_CYSCREEN) };
        let y = row_top.min(screen_h - h).max(0);
        Some((items.clone(), tops, x, y, w, h, s.theme.bg < 0x808080))
    });
    close_sub();
    let Some((items, tops, x, y, w, h, dark)) = plan else {
        return;
    };
    let hwnd = create(x, y, w, h, dark, true);
    if hwnd.is_null() {
        return;
    }
    MENU.with(|m| {
        if let Some(menu) = m.borrow_mut().as_mut() {
            menu.levels.truncate(1);
            menu.levels.push(Level {
                hwnd,
                items,
                tops,
                hover: None,
                tracking: false,
                open_sub: None,
            });
            if let Some(root) = menu.levels.first_mut() {
                root.open_sub = Some(index);
            }
        }
    });
    unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
}

fn close_sub() {
    let sub = MENU.with(|m| {
        let mut g = m.try_borrow_mut().ok()?;
        let s = g.as_mut()?;
        if let Some(root) = s.levels.first_mut() {
            root.open_sub = None;
        }
        if s.levels.len() > 1 {
            s.levels.pop().map(|l| l.hwnd)
        } else {
            None
        }
    });
    if let Some(h) = sub {
        unsafe { DestroyWindow(h) };
    }
}

fn row_at(level: &Level, y: i32) -> Option<usize> {
    level
        .tops
        .iter()
        .position(|(t, h)| y >= *t && y < t + h)
        .filter(|&i| match &level.items[i] {
            Item::Choice { enabled, .. } => *enabled,
            Item::Sub { .. } => true,
            Item::Separator => false,
        })
}

/// Index of the level that owns `hwnd`.
fn level_of(s: &Menu, hwnd: HWND) -> Option<usize> {
    s.levels.iter().position(|l| l.hwnd == hwnd)
}

enum Hover {
    None,
    OpenSub(usize),
    CloseSub,
}

enum Click {
    Command(usize, HWND, u32),
    Sub(usize),
}

pub unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            MENU.with(|m| {
                if let Ok(g) = m.try_borrow()
                    && let Some(s) = g.as_ref()
                    && let Some(i) = level_of(s, hwnd)
                {
                    paint(hwnd, hdc, s, &s.levels[i]);
                }
            });
            unsafe { EndPaint(hwnd, &ps) };
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEACTIVATE => {
            // the submenu must not take the focus from the main menu
            let is_sub = MENU.with(|m| {
                m.try_borrow().ok().is_some_and(|g| {
                    g.as_ref()
                        .is_some_and(|s| level_of(s, hwnd).is_some_and(|i| i > 0))
                })
            });
            if is_sub {
                MA_NOACTIVATE as LRESULT
            } else {
                MA_ACTIVATE as LRESULT
            }
        }
        WM_MOUSEMOVE => {
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            let action = MENU.with(|m| {
                let Ok(mut g) = m.try_borrow_mut() else {
                    return Hover::None;
                };
                let Some(s) = g.as_mut() else {
                    return Hover::None;
                };
                let Some(li) = level_of(s, hwnd) else {
                    return Hover::None;
                };
                let level = &mut s.levels[li];
                let hover = row_at(level, y);
                if hover != level.hover {
                    level.hover = hover;
                    unsafe { InvalidateRect(hwnd, null(), 0) };
                }
                if !level.tracking {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe { TrackMouseEvent(&mut tme) };
                    level.tracking = true;
                }
                if li != 0 {
                    return Hover::None;
                }
                match hover {
                    Some(i) if matches!(level.items[i], Item::Sub { .. }) => {
                        if level.open_sub == Some(i) {
                            Hover::None
                        } else {
                            Hover::OpenSub(i)
                        }
                    }
                    Some(_) if level.open_sub.is_some() => Hover::CloseSub,
                    _ => Hover::None,
                }
            });
            match action {
                Hover::OpenSub(i) => open_sub(i),
                Hover::CloseSub => {
                    close_sub();
                    unsafe { InvalidateRect(hwnd, null(), 0) };
                }
                Hover::None => {}
            }
            0
        }
        WM_MOUSELEAVE => {
            MENU.with(|m| {
                if let Ok(mut g) = m.try_borrow_mut()
                    && let Some(s) = g.as_mut()
                    && let Some(li) = level_of(s, hwnd)
                {
                    let level = &mut s.levels[li];
                    level.tracking = false;
                    // the row of an open submenu stays highlighted
                    let keep = level.open_sub.is_some() && level.hover == level.open_sub;
                    if !keep && level.hover.is_some() {
                        level.hover = None;
                        unsafe { InvalidateRect(hwnd, null(), 0) };
                    }
                }
            });
            0
        }
        WM_LBUTTONUP => {
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            let hit = MENU.with(|m| {
                let g = m.try_borrow().ok()?;
                let s = g.as_ref()?;
                let li = level_of(s, hwnd)?;
                let level = &s.levels[li];
                let i = row_at(level, y)?;
                match &level.items[i] {
                    Item::Choice { id, .. } => Some(Click::Command(*id, s.target, s.msg)),
                    Item::Sub { .. } if level.open_sub != Some(i) => Some(Click::Sub(i)),
                    _ => None,
                }
            });
            match hit {
                Some(Click::Command(id, target, m)) => {
                    close();
                    unsafe { PostMessageW(target, m, id, 0) };
                }
                Some(Click::Sub(i)) => open_sub(i),
                None => {}
            }
            0
        }
        WM_KEYDOWN if wp == 0x1B => {
            close();
            0
        }
        WM_ACTIVATE if (wp & 0xFFFF) as u32 == WA_INACTIVE => {
            // The click that opened us went to the taskbar; Explorer may take focus right after.
            let fresh = MENU.with(|m| {
                m.try_borrow().ok().is_some_and(|g| {
                    g.as_ref()
                        .is_some_and(|s| s.opened_at.elapsed().as_millis() < 400)
                })
            });
            if fresh {
                unsafe { SetForegroundWindow(hwnd) };
            } else {
                close();
            }
            0
        }
        WM_DESTROY => {
            // Closing the main menu closes its submenu and forgets the menu.
            let sub = MENU.with(|m| {
                let mut g = m.try_borrow_mut().ok()?;
                let is_root = g.as_ref()?.levels.first().is_some_and(|l| l.hwnd == hwnd);
                if !is_root {
                    return None;
                }
                let menu = g.take()?;
                CLOSED_AT.with(|c| *c.borrow_mut() = Some(Instant::now()));
                menu.levels.get(1).map(|l| l.hwnd)
            });
            if let Some(h) = sub {
                unsafe { DestroyWindow(h) };
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn paint(hwnd: HWND, hdc: HDC, s: &Menu, level: &Level) {
    let t = &s.theme;
    let p = |v: f32| px(s.scale, v);
    let flags = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX;
    unsafe {
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        let (w, h) = (rc.right, rc.bottom);
        let dc = CreateCompatibleDC(hdc);
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        let old = SelectObject(dc, bmp as HGDIOBJ);
        let old_font = SelectObject(dc, s.font as HGDIOBJ);
        SetBkMode(dc, TRANSPARENT as _);
        gfx::fill(
            dc,
            RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            },
            t.bg,
        );
        for (i, it) in level.items.iter().enumerate() {
            let (top, ih) = level.tops[i];
            match it {
                Item::Separator => {
                    let y = top + ih / 2;
                    gfx::fill(
                        dc,
                        RECT {
                            left: p(PAD + 8.0),
                            top: y,
                            right: w - p(PAD + 8.0),
                            bottom: y + 1,
                        },
                        t.hover,
                    );
                }
                Item::Choice {
                    text,
                    checked,
                    enabled,
                    ..
                } => {
                    if level.hover == Some(i) {
                        gfx::round_fill(
                            dc,
                            RECT {
                                left: p(PAD),
                                top,
                                right: w - p(PAD),
                                bottom: top + ih,
                            },
                            p(4.0),
                            t.hover,
                        );
                    }
                    SetTextColor(dc, rgb(if *enabled { t.fg } else { t.muted }));
                    if *checked {
                        let mut r = RECT {
                            left: p(PAD + 8.0),
                            top,
                            right: p(INSET),
                            bottom: top + ih,
                        };
                        gfx::text(dc, "✓", &mut r, DT_LEFT | flags);
                    }
                    let mut r = RECT {
                        left: p(INSET),
                        top,
                        right: w - p(RIGHT),
                        bottom: top + ih,
                    };
                    gfx::text(dc, text, &mut r, DT_LEFT | flags);
                }
                Item::Sub { text, .. } => {
                    if level.hover == Some(i) || level.open_sub == Some(i) {
                        gfx::round_fill(
                            dc,
                            RECT {
                                left: p(PAD),
                                top,
                                right: w - p(PAD),
                                bottom: top + ih,
                            },
                            p(4.0),
                            t.hover,
                        );
                    }
                    SetTextColor(dc, rgb(t.fg));
                    let mut r = RECT {
                        left: p(INSET),
                        top,
                        right: w - p(RIGHT),
                        bottom: top + ih,
                    };
                    gfx::text(dc, text, &mut r, DT_LEFT | flags);
                    SetTextColor(dc, rgb(t.muted));
                    let mut r = RECT {
                        left: w - p(RIGHT + CHEVRON),
                        top,
                        right: w - p(RIGHT - 2.0),
                        bottom: top + ih,
                    };
                    gfx::text(dc, "›", &mut r, DT_RIGHT | flags);
                }
            }
        }
        BitBlt(hdc, 0, 0, w, h, dc, 0, 0, SRCCOPY);
        SelectObject(dc, old_font);
        SelectObject(dc, old);
        DeleteObject(bmp as HGDIOBJ);
        DeleteDC(dc);
    }
}
