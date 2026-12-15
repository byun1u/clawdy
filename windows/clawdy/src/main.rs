//! Clawdy for Windows, PoC 1: the pet lives inside the taskbar's free zone.
//!
//! Run: `cargo run -p clawdy -- --side right` (or `left`).
//! Left click: start/stop walking. Right click: quit.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod sprite;
mod taskbar;

use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use sprite::Frame;
use taskbar::{Layout, Rect, Span, wide};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP,
    HDC, HGDIOBJ, ReleaseDC, SelectObject,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_APP_LAYOUT: u32 = WM_APP + 1;
const WM_APP_CLICK: u32 = WM_APP + 2;
const WM_APP_PET_GONE: u32 = WM_APP + 3;
const TIMER_ANIM: usize = 1;
const ANIM_MS: u32 = 100;
const LAYOUT_POLL: Duration = Duration::from_millis(1500);
/// Pet height as a share of the taskbar height.
const PET_HEIGHT_SHARE: f32 = 0.55;

static CONTROLLER: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Side {
    Left,
    Right,
}

/// The visible pet window plus its drawing surface.
struct Pet {
    hwnd: HWND,
    tray: usize,
    embedded: bool,
    zone: Span,
    taskbar: Rect,
    scale: i32,
    surface: Option<Surface>,
    x: i32,
    dir: i32,
    last: Option<(Frame, i32)>,
}

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    w: i32,
    h: i32,
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap as HGDIOBJ);
            DeleteDC(self.dc);
        }
    }
}

struct App {
    side: Side,
    walking: bool,
    tick: u32,
    pet: Option<Pet>,
    layout: Option<Layout>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn main() {
    let side = parse_side();
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let hinstance = unsafe { GetModuleHandleW(null()) };
    let controller_class = wide("ClawdyController");
    let pet_class = wide("ClawdyPet");
    unsafe {
        let mut wc: WNDCLASSEXW = std::mem::zeroed();
        wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        wc.lpfnWndProc = Some(controller_proc);
        wc.hInstance = hinstance;
        wc.lpszClassName = controller_class.as_ptr();
        RegisterClassExW(&wc);

        wc.lpfnWndProc = Some(pet_proc);
        wc.lpszClassName = pet_class.as_ptr();
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        RegisterClassExW(&wc);
    }

    // A hidden top-level window: owns the timers and receives broadcasts such as
    // "TaskbarCreated" (Explorer restart), which child windows never get.
    let title = wide("Clawdy");
    let controller = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            controller_class.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinstance,
            null(),
        )
    };
    assert!(!controller.is_null(), "cannot create the controller window");
    CONTROLLER.store(controller as usize, Ordering::SeqCst);

    APP.with(|app| {
        *app.borrow_mut() = Some(App { side, walking: false, tick: 0, pet: None, layout: None })
    });

    unsafe { SetTimer(controller, TIMER_ANIM, ANIM_MS, None) };
    let controller_addr = controller as usize;
    std::thread::spawn(move || layout_worker(controller_addr));

    let mut msg: MSG = unsafe { std::mem::zeroed() };
    while unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn parse_side() -> Side {
    let args: Vec<String> = std::env::args().collect();
    match args.iter().position(|a| a == "--side").and_then(|i| args.get(i + 1)) {
        Some(s) if s.eq_ignore_ascii_case("left") => Side::Left,
        _ => Side::Right,
    }
}

/// Polls the taskbar layout on a COM (MTA) worker thread and posts it to the controller.
fn layout_worker(controller: usize) {
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
        eprintln!("COM init failed");
        return;
    }
    let probe = match taskbar::Probe::new() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("UI Automation unavailable: {e}");
            return;
        }
    };
    let class = wide("Shell_TrayWnd");
    loop {
        let tray = unsafe { FindWindowW(class.as_ptr(), null()) };
        if !tray.is_null() {
            let mut r: RECT = unsafe { std::mem::zeroed() };
            unsafe { GetWindowRect(tray, &mut r) };
            let rect = Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
            match probe.layout(tray as usize, rect) {
                Ok(layout) => {
                    let boxed = Box::into_raw(Box::new(layout));
                    let ok = unsafe {
                        PostMessageW(controller as HWND, WM_APP_LAYOUT, 0, boxed as LPARAM)
                    };
                    if ok == 0 {
                        drop(unsafe { Box::from_raw(boxed) });
                        return; // controller is gone
                    }
                }
                Err(e) => eprintln!("taskbar read failed: {e}"),
            }
        }
        std::thread::sleep(LAYOUT_POLL);
    }
}

unsafe extern "system" fn controller_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_APP_LAYOUT => {
            let layout = *unsafe { Box::from_raw(lp as *mut Layout) };
            with_app(|app| app.apply_layout(layout));
            0
        }
        WM_TIMER if wp == TIMER_ANIM => {
            with_app(|app| app.tick());
            0
        }
        WM_APP_CLICK => {
            with_app(|app| app.walking = !app.walking);
            0
        }
        WM_APP_PET_GONE => {
            // Explorer restarted (our child window died with the old taskbar) or a re-embed.
            with_app(|app| {
                if app.pet.as_ref().is_some_and(|p| p.hwnd as usize == wp) {
                    app.pet = None;
                    app.layout = None;
                }
            });
            0
        }
        WM_CLOSE => {
            with_app(|app| {
                if let Some(pet) = app.pet.take() {
                    unsafe { DestroyWindow(pet.hwnd) };
                }
            });
            unsafe { DestroyWindow(hwnd) };
            0
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// The pet window procedure never touches `APP`: Win32 calls it re-entrantly while the
/// controller is busy (SetParent, SetWindowPos), so it only forwards input as posted messages.
unsafe extern "system" fn pet_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let controller = CONTROLLER.load(Ordering::SeqCst) as HWND;
    match msg {
        WM_LBUTTONUP => {
            unsafe { PostMessageW(controller, WM_APP_CLICK, 0, 0) };
            0
        }
        WM_RBUTTONUP => {
            unsafe { PostMessageW(controller, WM_CLOSE, 0, 0) };
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_DESTROY => {
            unsafe { PostMessageW(controller, WM_APP_PET_GONE, hwnd as WPARAM, 0) };
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn with_app(f: impl FnOnce(&mut App)) {
    APP.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut() {
            if let Some(app) = guard.as_mut() {
                f(app);
            }
        }
    });
}

impl App {
    fn apply_layout(&mut self, layout: Layout) {
        if self.layout == Some(layout) && self.pet.is_some() {
            return;
        }
        self.layout = Some(layout);

        // "Left" exists only with centered icons; otherwise fall back to the right zone.
        let zone = match self.side {
            Side::Left => layout.left_zone.or(layout.right_zone),
            Side::Right => layout.right_zone,
        };
        eprintln!(
            "layout: centered={} left={:?} right={:?} -> zone={:?}",
            layout.centered, layout.left_zone, layout.right_zone, zone
        );
        let Some(zone) = zone else {
            if let Some(pet) = self.pet.take() {
                unsafe { DestroyWindow(pet.hwnd) };
            }
            return;
        };

        let same_tray = self.pet.as_ref().is_some_and(|p| p.tray == layout.tray);
        if !same_tray {
            if let Some(old) = self.pet.take() {
                unsafe { DestroyWindow(old.hwnd) };
            }
            self.pet = Pet::create(layout.tray);
        }
        if let Some(pet) = self.pet.as_mut() {
            pet.place(zone, layout.taskbar, self.side);
        }
    }

    fn tick(&mut self) {
        self.tick = self.tick.wrapping_add(1);
        let walking = self.walking;
        let tick = self.tick;
        let Some(pet) = self.pet.as_mut() else { return };

        let frame = if walking {
            let max_x = pet.surface.as_ref().map_or(0, |s| s.w) - sprite::W as i32 * pet.scale;
            pet.x += pet.dir * pet.scale;
            if pet.x <= 0 {
                pet.x = 0;
                pet.dir = 1;
            } else if pet.x >= max_x {
                pet.x = max_x.max(0);
                pet.dir = -1;
            }
            if (tick / 2) % 2 == 0 { Frame::WalkA } else { Frame::WalkB }
        } else if tick % 40 < 2 {
            Frame::Blink
        } else {
            Frame::Stand
        };
        pet.render(frame);
    }
}

impl Pet {
    fn create(tray: usize) -> Option<Pet> {
        let class = wide("ClawdyPet");
        let title = wide("Clawdy pet");
        let hinstance = unsafe { GetModuleHandleW(null()) };
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                hinstance,
                null(),
            )
        };
        if hwnd.is_null() {
            eprintln!("cannot create the pet window");
            return None;
        }

        // Try to become a child of the taskbar (hides with it, right z-order); else stay top-most.
        let embedded = unsafe {
            SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_CHILD | WS_CLIPSIBLINGS) as isize);
            SetParent(hwnd, tray as HWND);
            if GetParent(hwnd) as usize == tray {
                true
            } else {
                SetWindowLongPtrW(hwnd, GWL_STYLE, WS_POPUP as isize);
                SetParent(hwnd, null_mut());
                false
            }
        };
        eprintln!("pet window created, embedded in taskbar: {embedded}");

        Some(Pet {
            hwnd,
            tray,
            embedded,
            zone: Span { left: 0, right: 0 },
            taskbar: Rect { left: 0, top: 0, right: 0, bottom: 0 },
            scale: 1,
            surface: None,
            x: 0,
            dir: 1,
            last: None,
        })
    }

    fn place(&mut self, zone: Span, taskbar: Rect, side: Side) {
        let h = taskbar.height();
        let w = zone.width();
        let scale = ((h as f32 * PET_HEIGHT_SHARE) / sprite::H as f32).floor().max(1.0) as i32;
        let pet_w = sprite::W as i32 * scale;
        let resized = self.surface.as_ref().is_none_or(|s| s.w != w || s.h != h);

        self.zone = zone;
        self.taskbar = taskbar;
        self.scale = scale;
        if resized {
            self.surface = Surface::new(w, h);
            // Home position: next to the tray on the right, at the far edge on the left.
            self.x = match side {
                Side::Right => (w - pet_w).max(0),
                Side::Left => 0,
            };
        }
        self.x = self.x.clamp(0, (w - pet_w).max(0));
        self.last = None;

        unsafe {
            if self.embedded {
                // Child coordinates are relative to the taskbar window.
                SetWindowPos(
                    self.hwnd,
                    HWND_TOP,
                    zone.left - taskbar.left,
                    0,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            } else {
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    zone.left,
                    taskbar.top,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
    }

    fn render(&mut self, frame: Frame) {
        if self.last == Some((frame, self.x)) {
            return; // nothing changed: no redraw, no GPU/CPU work
        }
        let Some(s) = self.surface.as_ref() else { return };
        let buf = unsafe { std::slice::from_raw_parts_mut(s.bits, (s.w * s.h) as usize) };
        buf.fill(0);
        let pet_h = sprite::H as i32 * self.scale;
        let y = (s.h - pet_h) / 2;
        sprite::draw(buf, s.w as usize, frame, self.x, y, self.scale, self.dir < 0);

        let size = SIZE { cx: s.w, cy: s.h };
        let src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let ok = unsafe {
            UpdateLayeredWindow(self.hwnd, null_mut(), null(), &size, s.dc, &src, 0, &blend, ULW_ALPHA)
        };
        if ok == 0 {
            eprintln!("UpdateLayeredWindow failed: {}", std::io::Error::last_os_error());
        }
        self.last = Some((frame, self.x));
    }
}

impl Surface {
    fn new(w: i32, h: i32) -> Option<Surface> {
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

            let mut bits: *mut c_void = null_mut();
            let bitmap = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bitmap as HGDIOBJ);
            Some(Surface { dc, bitmap, old, bits: bits.cast(), w, h })
        }
    }
}
