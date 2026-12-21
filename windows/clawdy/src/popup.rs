//! The list that opens when the pet is clicked: every session waiting for the user and for how
//! long. Clicking a row focuses that session's existing window (see `focus`).

use std::cell::RefCell;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::time::Instant;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DeleteDC,
    DeleteObject, Ellipse, EndPaint, GetStockObject, HFONT, HGDIOBJ, InvalidateRect, NULL_PEN,
    PAINTSTRUCT, SRCCOPY, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::focus::{self, Target};
use crate::gfx::{self, Theme, rgb};
use crate::i18n::I18n;
use crate::taskbar::{Anchor, Edge, wide};

pub const CLASS: &str = "ClawdyPopup";
const TIMER_REFRESH: usize = 1;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_APP_REFOCUS: u32 = WM_APP + 50;
const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWCP_ROUND: u32 = 2;

#[derive(Clone, Debug)]
pub struct Row {
    pub title: String,
    pub subtitle: String,
    pub since: u64,
    pub attention: bool,
    pub error: bool,
    pub target: Target,
}

struct State {
    hwnd: HWND,
    rows: Vec<Row>,
    hover: Option<usize>,
    tracking: bool,
    theme: Theme,
    i18n: Rc<I18n>,
    scale: f32,
    fonts: [HFONT; 3],
    opened_at: Instant,
    /// Where the list hangs from (the pet, and which way is away from the taskbar).
    anchor: Anchor,
}

impl Drop for State {
    fn drop(&mut self) {
        for f in self.fonts {
            unsafe { DeleteObject(f as HGDIOBJ) };
        }
    }
}

thread_local! {
    static POPUP: RefCell<Option<State>> = const { RefCell::new(None) };
    static CLOSED_AT: RefCell<Option<Instant>> = const { RefCell::new(None) };
}

/// Screen size of the main monitor (the pet lives on its taskbar; its corner is 0,0).
pub fn screen_size() -> (i32, i32) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

/// Top-left corner of a `w`×`h` window opened from `anchor`, `gap` away from the taskbar and
/// kept `gap` inside the screen.
pub fn place(
    anchor: Anchor,
    w: i32,
    h: i32,
    gap: i32,
    (screen_w, screen_h): (i32, i32),
) -> (i32, i32) {
    let (x, y) = match anchor.edge {
        // the anchor is already 2 px off the taskbar
        Edge::Bottom => (anchor.x - w / 2, anchor.y - h - gap + 2),
        Edge::Top => (anchor.x - w / 2, anchor.y + gap - 2),
        Edge::Left => (anchor.x + gap, anchor.y - h + gap * 4),
        Edge::Right => (anchor.x - w - gap, anchor.y - h + gap * 4),
    };
    let fit = |v: i32, size: i32, total: i32| v.clamp(gap, (total - size - gap).max(gap));
    (fit(x, w, screen_w), fit(y, h, screen_h))
}

pub fn is_open() -> bool {
    POPUP.with(|p| p.try_borrow().map(|s| s.is_some()).unwrap_or(true))
}

/// True right after the popup closed because the user clicked the pet: that click must not
/// reopen it.
pub fn just_closed() -> bool {
    CLOSED_AT.with(|c| c.borrow().is_some_and(|t| t.elapsed().as_millis() < 400))
}

/// Replaces the rows of the open list (sessions changed while it is open), growing or shrinking
/// it away from the taskbar and keeping it on the screen, like when it opened.
pub fn set_rows(rows: Vec<Row>) {
    let resize = POPUP.with(|p| {
        let mut g = p.try_borrow_mut().ok()?;
        let s = g.as_mut()?;
        let grew = rows.len().max(1) != s.rows.len().max(1);
        s.rows = rows;
        if s.hover.is_some_and(|i| i >= s.rows.len()) {
            s.hover = None;
        }
        let (header, row_h, _) = layout(s.scale);
        let pad = (6.0 * s.scale).round() as i32;
        let gap = (8.0 * s.scale).round() as i32;
        Some((
            s.hwnd,
            s.anchor,
            gap,
            grew.then_some(header + row_h * (s.rows.len().max(1) as i32) + pad),
        ))
    });
    let Some((hwnd, anchor, gap, new_h)) = resize else {
        return;
    };
    unsafe {
        if let Some(h) = new_h {
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(hwnd, &mut r);
            let w = r.right - r.left;
            let (x, y) = place(anchor, w, h, gap, screen_size());
            SetWindowPos(hwnd, null_mut(), x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        InvalidateRect(hwnd, null(), 0);
    }
}

/// Whether `hwnd` is the list window.
pub fn contains(hwnd: HWND) -> bool {
    POPUP.with(|p| {
        p.try_borrow()
            .ok()
            .is_some_and(|g| g.as_ref().is_some_and(|s| s.hwnd == hwnd))
    })
}

pub fn close() {
    let hwnd = POPUP.with(|p| p.borrow().as_ref().map(|s| s.hwnd));
    if let Some(h) = hwnd {
        unsafe { DestroyWindow(h) };
    }
}

/// Opens the list next to the pet, away from the taskbar (above a bottom taskbar, below a top
/// one, beside a vertical one), kept on the screen.
pub fn open(rows: Vec<Row>, anchor: Anchor, scale: f32, i18n: Rc<I18n>) {
    close();
    let px = |v: f32| (v * scale).round() as i32;
    let (w, header, row_h, pad) = (px(300.0), px(34.0), px(42.0), px(6.0));
    let h = header + row_h * (rows.len().max(1) as i32) + pad;
    let (x, y) = place(anchor, w, h, px(8.0), screen_size());

    let class = wide(CLASS);
    let title = wide("Clawdy");
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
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
    if hwnd.is_null() {
        eprintln!(
            "popup: CreateWindowEx failed: {}",
            std::io::Error::last_os_error()
        );
        return;
    }
    eprintln!("popup: opened at {x},{y} {w}x{h}");
    let theme = gfx::theme();
    let dark: u32 = (theme.bg < 0x808080) as u32;
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as _,
            (&dark as *const u32).cast(),
            4,
        );
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as _,
            (&DWMWCP_ROUND as *const u32).cast(),
            4,
        );
    }
    let fonts = [
        gfx::font(px(12.0), 600),
        gfx::font(px(13.0), 600),
        gfx::font(px(12.0), 400),
    ];
    POPUP.with(|p| {
        *p.borrow_mut() = Some(State {
            hwnd,
            rows,
            hover: None,
            tracking: false,
            theme,
            i18n,
            scale,
            fonts,
            opened_at: Instant::now(),
            anchor,
        })
    });
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        let fg = SetForegroundWindow(hwnd);
        eprintln!("popup: SetForegroundWindow -> {fg}");
        SetTimer(hwnd, TIMER_REFRESH, 30_000, None);
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn layout(scale: f32) -> (i32, i32, i32) {
    let px = |v: f32| (v * scale).round() as i32;
    (px(34.0), px(42.0), px(12.0))
}

fn row_at(state: &State, y: i32) -> Option<usize> {
    let (header, row_h, _) = layout(state.scale);
    if y < header {
        return None;
    }
    let i = ((y - header) / row_h) as usize;
    (i < state.rows.len()).then_some(i)
}

pub unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            POPUP.with(|p| {
                if let Ok(guard) = p.try_borrow()
                    && let Some(state) = guard.as_ref()
                {
                    paint(hwnd, state);
                    return;
                }
                let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
                unsafe {
                    BeginPaint(hwnd, &mut ps);
                    EndPaint(hwnd, &ps);
                }
            });
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEMOVE => {
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            POPUP.with(|p| {
                if let Ok(mut guard) = p.try_borrow_mut()
                    && let Some(state) = guard.as_mut()
                {
                    let hover = row_at(state, y);
                    if hover != state.hover {
                        state.hover = hover;
                        unsafe { InvalidateRect(hwnd, null(), 0) };
                    }
                    if !state.tracking {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        unsafe { TrackMouseEvent(&mut tme) };
                        state.tracking = true;
                    }
                }
            });
            0
        }
        WM_MOUSELEAVE => {
            POPUP.with(|p| {
                if let Ok(mut guard) = p.try_borrow_mut()
                    && let Some(state) = guard.as_mut()
                {
                    state.tracking = false;
                    state.hover = None;
                    unsafe { InvalidateRect(hwnd, null(), 0) };
                }
            });
            0
        }
        WM_LBUTTONUP => {
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            let target = POPUP.with(|p| {
                p.try_borrow().ok().and_then(|g| {
                    g.as_ref()
                        .and_then(|s| row_at(s, y).map(|i| s.rows[i].target.clone()))
                })
            });
            if let Some(target) = target {
                unsafe { DestroyWindow(hwnd) };
                focus::focus(target);
            }
            0
        }
        WM_KEYDOWN if wp == 0x1B => {
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_ACTIVATE if (wp & 0xFFFF) as u32 == WA_INACTIVE => {
            // The click that opened us landed on the taskbar (our pet is its child window), and
            // Explorer may take the foreground back a moment later: keep focus during that time.
            let fresh = POPUP.with(|p| {
                p.try_borrow().ok().is_some_and(|g| {
                    g.as_ref()
                        .is_some_and(|s| s.opened_at.elapsed().as_millis() < 400)
                })
            });
            eprintln!("popup: deactivated (fresh={fresh})");
            if fresh {
                unsafe { PostMessageW(hwnd, WM_APP_REFOCUS, 0, 0) };
            } else {
                unsafe { DestroyWindow(hwnd) };
            }
            0
        }
        WM_APP_REFOCUS => {
            let ok = unsafe { SetForegroundWindow(hwnd) };
            eprintln!("popup: refocus -> {ok}");
            0
        }
        WM_TIMER if wp == TIMER_REFRESH => {
            unsafe { InvalidateRect(hwnd, null(), 0) };
            0
        }
        WM_DESTROY => {
            eprintln!("popup: closed");
            POPUP.with(|p| {
                if let Ok(mut guard) = p.try_borrow_mut() {
                    *guard = None;
                }
            });
            CLOSED_AT.with(|c| *c.borrow_mut() = Some(Instant::now()));
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn paint(hwnd: HWND, s: &State) {
    let (header, row_h, margin) = layout(s.scale);
    let px = |v: f32| (v * s.scale).round() as i32;
    let t = &s.theme;
    let i18n = &s.i18n;
    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut client: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut client);
        let (w, h) = (client.right, client.bottom);
        let dc = CreateCompatibleDC(hdc);
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        let old_bmp = SelectObject(dc, bmp as HGDIOBJ);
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

        // Header
        SelectObject(dc, s.fonts[0] as HGDIOBJ);
        SetTextColor(dc, rgb(t.muted));
        let mut r = RECT {
            left: margin,
            top: 0,
            right: w - margin,
            bottom: header,
        };
        gfx::text(
            dc,
            &i18n.t("list.title"),
            &mut r,
            DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );

        if s.rows.is_empty() {
            SelectObject(dc, s.fonts[2] as HGDIOBJ);
            SetTextColor(dc, rgb(t.muted));
            let mut r = RECT {
                left: margin,
                top: header,
                right: w - margin,
                bottom: header + row_h,
            };
            gfx::text(
                dc,
                &i18n.t("list.empty"),
                &mut r,
                DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
            );
        }

        let now = now_ms();
        let null_pen = GetStockObject(NULL_PEN);
        for (i, row) in s.rows.iter().enumerate() {
            let top = header + i as i32 * row_h;
            if s.hover == Some(i) {
                gfx::round_fill(
                    dc,
                    RECT {
                        left: px(4.0),
                        top,
                        right: w - px(4.0),
                        bottom: top + row_h,
                    },
                    px(4.0),
                    t.hover,
                );
            }
            // Status dot
            let dot = CreateSolidBrush(rgb(if row.attention { t.attention } else { t.accent }));
            let old_brush = SelectObject(dc, dot as HGDIOBJ);
            let old_pen = SelectObject(dc, null_pen);
            let cy = top + row_h / 2;
            Ellipse(dc, margin, cy - px(3.0), margin + px(7.0), cy + px(4.0));
            SelectObject(dc, old_pen);
            SelectObject(dc, old_brush);
            DeleteObject(dot as HGDIOBJ);

            let text_left = margin + px(16.0);
            // Duration on the right
            SelectObject(dc, s.fonts[2] as HGDIOBJ);
            SetTextColor(dc, rgb(t.muted));
            let elapsed = now.saturating_sub(row.since);
            let waited = if row.error {
                i18n.t("list.error")
            } else if elapsed < 60_000 {
                i18n.t("duration.just_now")
            } else if row.attention {
                i18n.f(
                    "list.attention_for",
                    &[("duration", i18n.duration(elapsed))],
                )
            } else {
                i18n.f("list.waiting_for", &[("duration", i18n.duration(elapsed))])
            };
            // as wide as the text (the title gets the rest, never less than half the row)
            let right_w = gfx::text_width(s.fonts[2], &waited).min((w - text_left - margin) / 2);
            let mut r = RECT {
                left: w - margin - right_w,
                top,
                right: w - margin,
                bottom: top + row_h,
            };
            gfx::text(
                dc,
                &waited,
                &mut r,
                DT_RIGHT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            // Title and subtitle
            SelectObject(dc, s.fonts[1] as HGDIOBJ);
            SetTextColor(dc, rgb(t.fg));
            let mut r = RECT {
                left: text_left,
                top: top + px(5.0),
                right: w - margin - right_w - px(8.0),
                bottom: top + px(23.0),
            };
            gfx::text(
                dc,
                &row.title,
                &mut r,
                DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            SelectObject(dc, s.fonts[2] as HGDIOBJ);
            SetTextColor(dc, rgb(t.muted));
            let mut r = RECT {
                left: text_left,
                top: top + px(22.0),
                right: w - margin - right_w - px(8.0),
                bottom: top + px(38.0),
            };
            gfx::text(
                dc,
                &row.subtitle,
                &mut r,
                DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }

        BitBlt(hdc, 0, 0, w, h, dc, 0, 0, SRCCOPY);
        SelectObject(dc, old_bmp);
        DeleteObject(bmp as HGDIOBJ);
        DeleteDC(dc);
        EndPaint(hwnd, &ps);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: (i32, i32) = (2560, 1440);

    #[test]
    fn list_opens_away_from_the_taskbar_and_stays_on_screen() {
        let at = |x, y, edge| Anchor { x, y, edge };
        assert_eq!(
            place(at(2000, 1390, Edge::Bottom), 300, 200, 8, SCREEN),
            (1850, 1184)
        );
        assert_eq!(
            place(at(2000, 50, Edge::Top), 300, 200, 8, SCREEN),
            (1850, 56)
        );
        assert_eq!(
            place(at(50, 1200, Edge::Left), 300, 200, 8, SCREEN),
            (58, 1032)
        );
        assert_eq!(
            place(at(2510, 1200, Edge::Right), 300, 200, 8, SCREEN),
            (2202, 1032)
        );
        // near a corner: pushed back inside
        assert_eq!(
            place(at(2550, 1390, Edge::Bottom), 300, 200, 8, SCREEN),
            (2252, 1184)
        );
        assert_eq!(place(at(50, 100, Edge::Left), 300, 200, 8, SCREEN), (58, 8));
    }
}
