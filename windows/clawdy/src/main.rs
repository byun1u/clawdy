//! Clawdy for Windows: a pixel pet in the taskbar's free zone that shows Claude's state.
//!
//! Run:  `clawdy.exe [--side left|right] [--fast-reminders]`
//! Hooks: `clawdy.exe --install-hooks [--settings <path>]`, `clawdy.exe --uninstall-hooks [...]`
//! PoC input: left click prints the waiting list (popup comes next), right click quits.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod hooks_install;
mod ipc;
mod procs;
mod sessions;
mod sprite;
mod taskbar;

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sessions::{Event, Mascot, Store};
use sprite::Frame;
use taskbar::{Layout, Rect, Span, wide};
use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP,
    HDC, HGDIOBJ, ReleaseDC, SelectObject,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_APP_LAYOUT: u32 = WM_APP + 1;
const WM_APP_CLICK: u32 = WM_APP + 2;
const WM_APP_PET_GONE: u32 = WM_APP + 3;
const WM_APP_EVENT: u32 = WM_APP + 4;
const WM_APP_PROCS: u32 = WM_APP + 5;
const TIMER_ANIM: usize = 1;
const ANIM_MS: u32 = 100;
const LAYOUT_POLL: Duration = Duration::from_millis(1500);
const PROCS_POLL: Duration = Duration::from_secs(3);
const FAST_REMIND_MS: u64 = 20_000;
/// Pet height as a share of the taskbar height.
const PET_HEIGHT_SHARE: f32 = 0.6;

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
    scale: i32,
    surface: Option<Surface>,
    home: i32,
    x: i32,
    dir: i32,
    last: Option<(Frame, i32, bool)>,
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
    tick: u32,
    pet: Option<Pet>,
    layout: Option<Layout>,
    store: Store,
    claude_running: bool,
    remind_ms: u64,
    last_mascot: Option<Mascot>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--install-hooks" || a == "--uninstall-hooks") {
        std::process::exit(run_hooks_command(&args));
    }

    // One pet per user session.
    let mutex_name = wide("Local\\ClawdyPet");
    unsafe {
        CreateMutexW(null(), 1, mutex_name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            eprintln!("Clawdy is already running");
            return;
        }
    }

    let side = match arg_value(&args, "--side") {
        Some(s) if s.eq_ignore_ascii_case("left") => Side::Left,
        _ => Side::Right,
    };
    let remind_ms = if args.iter().any(|a| a == "--fast-reminders") {
        FAST_REMIND_MS
    } else {
        sessions::REMIND_INTERVAL_MS
    };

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
        wc.hCursor = LoadCursorW(null_mut(), IDC_HAND);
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
        *app.borrow_mut() = Some(App {
            side,
            tick: 0,
            pet: None,
            layout: None,
            store: Store::default(),
            claude_running: procs::snapshot().claude_running,
            remind_ms,
            last_mascot: None,
        })
    });

    unsafe { SetTimer(controller, TIMER_ANIM, ANIM_MS, None) };
    let target = controller as usize;
    std::thread::spawn(move || layout_worker(target));
    std::thread::spawn(move || ipc::serve(target, WM_APP_EVENT));
    eprintln!("listening on {}", ipc::pipe_name());

    let mut msg: MSG = unsafe { std::mem::zeroed() };
    while unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn arg_value<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

/// `--install-hooks` / `--uninstall-hooks`: used by the installer and for development.
fn run_hooks_command(args: &[String]) -> i32 {
    let settings = arg_value(args, "--settings")
        .map(PathBuf::from)
        .or_else(hooks_install::default_settings_path);
    let Some(settings) = settings else {
        eprintln!("cannot find the user profile");
        return 2;
    };
    let command = if args.iter().any(|a| a == "--install-hooks") {
        let helper = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|d| d.join("clawdy-hook.exe")));
        let Some(helper) = helper.filter(|h| h.is_file()) else {
            eprintln!("clawdy-hook.exe not found next to clawdy.exe");
            return 2;
        };
        Some(hooks_install::hook_command(&helper))
    } else {
        None
    };
    match hooks_install::apply_to_file(&settings, command.as_deref()) {
        Ok(changed) => {
            eprintln!("{}: {}", settings.display(), if changed { "updated" } else { "no change" });
            0
        }
        Err(e) => {
            eprintln!("{}: {e}", settings.display());
            1
        }
    }
}

/// Polls the taskbar layout and the process list on a COM (MTA) worker thread.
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
    let mut last_procs = Instant::now() - PROCS_POLL;
    loop {
        let tray = unsafe { FindWindowW(class.as_ptr(), null()) };
        if !tray.is_null() {
            let mut r: RECT = unsafe { std::mem::zeroed() };
            unsafe { GetWindowRect(tray, &mut r) };
            let rect = Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
            match probe.layout(tray as usize, rect) {
                Ok(layout) => {
                    if !post_boxed(controller, WM_APP_LAYOUT, layout) {
                        return; // controller is gone
                    }
                }
                Err(e) => eprintln!("taskbar read failed: {e}"),
            }
        }
        if last_procs.elapsed() >= PROCS_POLL {
            last_procs = Instant::now();
            if !post_boxed(controller, WM_APP_PROCS, procs::snapshot()) {
                return;
            }
        }
        std::thread::sleep(LAYOUT_POLL);
    }
}

fn post_boxed<T>(target: usize, msg: u32, value: T) -> bool {
    let boxed = Box::into_raw(Box::new(value));
    if unsafe { PostMessageW(target as HWND, msg, 0, boxed as LPARAM) } == 0 {
        drop(unsafe { Box::from_raw(boxed) });
        return false;
    }
    true
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

unsafe extern "system" fn controller_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_APP_LAYOUT => {
            let layout = *unsafe { Box::from_raw(lp as *mut Layout) };
            with_app(|app| app.apply_layout(layout));
            0
        }
        WM_APP_EVENT => {
            let event = *unsafe { Box::from_raw(lp as *mut Event) };
            with_app(|app| {
                eprintln!("event {} from {} ({})", event.event, event.host, event.session_id);
                app.store.apply(&event);
            });
            0
        }
        WM_APP_PROCS => {
            let snap = *unsafe { Box::from_raw(lp as *mut procs::Snapshot) };
            with_app(|app| {
                app.claude_running = snap.claude_running;
                app.store.retain_alive(|pid| snap.pids.contains(&pid));
            });
            0
        }
        WM_TIMER if wp == TIMER_ANIM => {
            with_app(|app| app.tick());
            0
        }
        WM_APP_CLICK => {
            with_app(|app| app.print_waiting());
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
        let tick = self.tick;
        let mascot = self.store.mascot(self.claude_running);
        if self.last_mascot != Some(mascot) {
            eprintln!("mascot: {mascot:?}");
            self.last_mascot = Some(mascot);
        }
        let Some(pet) = self.pet.as_mut() else { return };

        let standing = if tick % 40 < 2 { Frame::Blink } else { Frame::Stand };
        let frame = match mascot {
            Mascot::Sleeping => {
                pet.go_home();
                if (tick / 10) % 2 == 0 { Frame::SleepA } else { Frame::SleepB }
            }
            Mascot::Idle => {
                pet.go_home();
                standing
            }
            Mascot::Working => {
                pet.go_home();
                if (tick / 2) % 2 == 0 { Frame::TypeA } else { Frame::TypeB }
            }
            Mascot::Waiting { since } | Mascot::Attention { since } => {
                let attention = matches!(mascot, Mascot::Attention { .. });
                let r = sessions::reminder_every(now_ms(), since, attention, self.remind_ms);
                if r.bubble {
                    // TODO(next): show the speech bubble window above the pet.
                    if (tick / 4) % 2 == 0 { Frame::Wave } else { Frame::Stand }
                } else if r.walking {
                    pet.walk_step();
                    if (tick / 2) % 2 == 0 { Frame::WalkA } else { Frame::WalkB }
                } else {
                    standing
                }
            }
        };
        pet.render(frame);
    }

    fn print_waiting(&self) {
        let now = now_ms();
        let waiting = self.store.waiting();
        if waiting.is_empty() {
            eprintln!("click: nothing is waiting");
        }
        for s in waiting {
            eprintln!(
                "click: {} [{}] waiting {} min ({:?})",
                s.title(),
                s.host,
                now.saturating_sub(s.since) / 60_000,
                s.state
            );
        }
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

        Some(Pet { hwnd, tray, embedded, scale: 1, surface: None, home: 0, x: 0, dir: -1, last: None })
    }

    fn place(&mut self, zone: Span, taskbar: Rect, side: Side) {
        let h = taskbar.height();
        let w = zone.width();
        let scale = ((h as f32 * PET_HEIGHT_SHARE) / sprite::H as f32).floor().max(1.0) as i32;
        let pet_w = sprite::W as i32 * scale;
        let resized = self.surface.as_ref().is_none_or(|s| s.w != w || s.h != h);

        self.scale = scale;
        // Home: next to the tray on the right side, at the far edge on the left side.
        self.home = match side {
            Side::Right => (w - pet_w).max(0),
            Side::Left => 0,
        };
        if resized {
            self.surface = Surface::new(w, h);
            self.x = self.home;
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

    fn max_x(&self) -> i32 {
        (self.surface.as_ref().map_or(0, |s| s.w) - sprite::W as i32 * self.scale).max(0)
    }

    fn walk_step(&mut self) {
        self.x += self.dir * self.scale;
        if self.x <= 0 {
            self.x = 0;
            self.dir = 1;
        } else if self.x >= self.max_x() {
            self.x = self.max_x();
            self.dir = -1;
        }
    }

    /// Walks back home at walking speed instead of jumping.
    fn go_home(&mut self) {
        let step = self.scale.max(1) * 2;
        if (self.x - self.home).abs() <= step {
            self.x = self.home;
        } else {
            self.dir = (self.home - self.x).signum();
            self.x += self.dir * step;
        }
    }

    fn render(&mut self, frame: Frame) {
        let flip = self.dir > 0;
        if self.last == Some((frame, self.x, flip)) {
            return; // nothing changed: no redraw
        }
        let Some(s) = self.surface.as_ref() else { return };
        let buf = unsafe { std::slice::from_raw_parts_mut(s.bits, (s.w * s.h) as usize) };
        buf.fill(0);
        let pet_h = sprite::H as i32 * self.scale;
        let y = (s.h - pet_h) / 2;
        sprite::draw(buf, s.w as usize, frame, self.x, y, self.scale, flip);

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
        self.last = Some((frame, self.x, flip));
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
