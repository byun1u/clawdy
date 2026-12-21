//! Clawdy for Windows: a pixel pet in the taskbar's free zone that shows Claude's state.
//!
//! Run:  `clawdy.exe [--side left|right]`
//! Hooks: `clawdy.exe --install-hooks [--settings <path>]`, `clawdy.exe --uninstall-hooks [...]`
//! Input: left click opens the waiting list, right click opens the menu (position, pet theme,
//! language, autostart, check for updates, quit). `--log <file>` writes diagnostics to a file
//! (release builds have no console).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// Platform-free logic shared with the macOS app (../core).
use clawdy_core::fit::{knock_dir, pet_size, pet_top, takes_other_side, widest_scene};
use clawdy_core::{anim, behavior, hooks_install, i18n, scenes, sessions};

mod bubble;
mod desktop_toasts;
mod focus;
mod gfx;
mod ipc;
mod menu;
mod popup;
mod procs;
mod settings;
mod taskbar;
mod update;

use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anim::{Atlas, Bounds, Player, Shot};
use behavior::{Base, Brain, Reminder, World};
use bubble::Bubble;
use gfx::Dib;
use i18n::I18n;
use sessions::{Event, InterruptWatch, OneShot, SessionState, Store};
use settings::{Language, PetTheme, Settings, Side};
use taskbar::{Anchor, Edge, Layout, Rect, Span, wide};
use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, SetLastError,
    WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_APP_LAYOUT: u32 = WM_APP + 1;
const WM_APP_CLICK: u32 = WM_APP + 2;
const WM_APP_PET_GONE: u32 = WM_APP + 3;
const WM_APP_EVENT: u32 = WM_APP + 4;
const WM_APP_PROCS: u32 = WM_APP + 5;
const WM_APP_MENU: u32 = WM_APP + 6;
const WM_APP_DESKTOP_SEEN: u32 = WM_APP + 7;
const WM_APP_MENU_CMD: u32 = WM_APP + 8;
const WM_APP_UPDATE: u32 = WM_APP + 9;
const WM_APP_THEME: u32 = WM_APP + 10;
const WM_APP_FOREGROUND: u32 = WM_APP + 11;
const ID_UPDATE: usize = 104;
/// Update checks: right after the start, then every 24 h (PROTOCOL §7); after a failed
/// automatic check (no network yet at logon), again in 15 min.
const UPDATE_EVERY_MS: u64 = 24 * 60 * 60 * 1000;
const UPDATE_RETRY_MS: u64 = 15 * 60 * 1000;
/// An update worker could not report back: the check or download is no longer running.
static UPDATE_LOST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const ID_THEME_DEFAULT: usize = 120;
const ID_THEME_NEWYEAR: usize = 121;
const ID_THEME_AUTO: usize = 122;
const ID_SIDE_LEFT: usize = 101;
const ID_SIDE_RIGHT: usize = 102;
const ID_AUTOSTART: usize = 103;
const ID_LANG_AUTO: usize = 110;
const ID_LANG_UK: usize = 111;
const ID_LANG_EN: usize = 112;
const ID_QUIT: usize = 199;
const TIMER_ANIM: usize = 1;
const ANIM_MS: u32 = 25;
const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
const WTS_SESSION_LOCK: usize = 7;
const WTS_SESSION_UNLOCK: usize = 8;
const LAYOUT_POLL: Duration = Duration::from_millis(1500);
/// How long one answer of `notification_state` is used: a tick comes every 25 ms.
const NOTIFY_STATE_MS: u64 = 1_000;
const PROCS_POLL: Duration = Duration::from_secs(3);
/// The hooks are made sure of this often (PROTOCOL §1), and transcripts looked at this often.
const HOOKS_EVERY_MS: u64 = 10 * 60 * 1000;
const INTERRUPTS_EVERY_MS: u64 = 2_000;

static CONTROLLER: AtomicUsize = AtomicUsize::new(0);

/// The visible pet window plus its drawing surface.
struct Pet {
    hwnd: HWND,
    tray: usize,
    embedded: bool,
    scale: i32,
    surface: Option<Dib>,
    /// Where the pet window sits: its zone along the taskbar, the taskbar and its screen edge.
    zone: Span,
    taskbar: Rect,
    edge: Edge,
    last: Option<(&'static str, usize, i32, bool, bool)>,
    /// Where the window goes (in its parent's coordinates when embedded). The move, the new
    /// size and the new picture reach Windows in one `UpdateLayeredWindow`, so the pet and the
    /// snow never show for a frame at the new place with the old picture.
    dst: POINT,
    shown: bool,
    /// Not embedded: when to ask the taskbar again (Unix ms), and how long to wait after that.
    embed_at: u64,
    embed_wait: u64,
    /// Not embedded: when to look next whether the taskbar is among the ordinary windows, and
    /// what the last look said.
    look_at: u64,
    tray_ordinary: bool,
}

/// A window the taskbar did not take asks again after 1 s, then 2, 4... up to a minute.
const EMBED_WAIT_MS: u64 = 1_000;
const EMBED_WAIT_MAX_MS: u64 = 60_000;

/// The second pet of the needs-permission scene on a vertical taskbar: its own click-through
/// window, moved over the taskbar icons.
struct GuestWin {
    hwnd: HWND,
    embedded: bool,
    surface: Option<Dib>,
    last: Option<(scenes::Guest, i32)>,
}

struct App {
    settings: Settings,
    side: Side,
    /// The side the pet is actually on: "left" falls back to the right zone when the icons are
    /// not centered.
    placed_side: Side,
    pet: Option<Pet>,
    layout: Option<Layout>,
    store: Store,
    /// Notices a turn the user interrupted (no hook runs then, PROTOCOL §1).
    interrupts: InterruptWatch,
    /// When to make sure of the hooks again (Unix ms; 0: at the first process snapshot).
    hooks_at: u64,
    interrupts_at: u64,
    claude_running: bool,
    i18n: Rc<I18n>,
    bubble: Option<Bubble>,
    atlas: Atlas,
    player: Player,
    brain: Brain,
    last_base: Option<Base>,
    /// Last "activity" besides hook events: Claude being started.
    last_activity: u64,
    snooze_until: u64,
    bubble_text: Option<String>,
    bubble_until: u64,
    /// What Windows last said about notifications (`notification_state`), and when (Unix ms).
    notify: Option<i32>,
    notify_at: u64,
    /// A full-screen app covers the taskbar the pet lives on (PROTOCOL §5.3 "not seen"), as of
    /// `notify_at`; false when Windows cannot tell.
    covered: bool,
    /// The screen is locked: everything pauses.
    paused: bool,
    /// Put the pet at its home position at the next tick (start, side change).
    relocate: bool,
    /// The New Year look is in effect (beanie, scarf, snow, the hat falling off).
    new_year: bool,
    /// The compact pet (small and side taskbars), see `pet_size`.
    compact: bool,
    guest: Option<GuestWin>,
    /// Centres of the taskbar icons along the taskbar, relative to the pet's window (see
    /// `Bounds::icons`); updated with the layout.
    icons: Rc<[i32]>,
    update: Updates,
    next_hat_fall: u64,
    /// Snowflakes: x, y (pixels in the pet window), fall speed (px/s).
    snow: Vec<(f32, f32, f32)>,
    snow_at: u64,
    /// Windows light mode: a light taskbar, where white snow would not show.
    light_bar: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(path) = arg_value(&args, "--log") {
        redirect_stderr(path);
    }
    if let Some(pid) = arg_value(&args, "--console-of").and_then(|p| p.parse().ok()) {
        std::process::exit(focus::print_console_of(pid));
    }
    // Diagnostics: `--focus-test <host> <pid>` runs the same focusing a list click does.
    if let Some(i) = args.iter().position(|a| a == "--focus-test") {
        let host = args.get(i + 1).cloned().unwrap_or_else(|| "cli".into());
        let claude_pid = args.get(i + 2).and_then(|p| p.parse().ok());
        let ok = focus::focus_now(&focus::Target {
            host,
            claude_pid,
            cwd: None,
        });
        eprintln!(
            "focus-test: {}",
            if ok { "window found" } else { "no window" }
        );
        std::process::exit(if ok { 0 } else { 1 });
    }
    if args
        .iter()
        .any(|a| a == "--install-hooks" || a == "--uninstall-hooks")
    {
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

    let settings = Settings::load();
    // `--side` overrides the saved setting for this run (development).
    let side = match arg_value(&args, "--side") {
        Some(s) if s.eq_ignore_ascii_case("left") => Side::Left,
        Some(_) => Side::Right,
        None => settings.side,
    };

    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let hinstance = unsafe { GetModuleHandleW(null()) };
    let classes: [(&str, WNDPROC, *const u16); 5] = [
        ("ClawdyController", Some(controller_proc), null()),
        ("ClawdyPet", Some(pet_proc), IDC_HAND),
        (bubble::CLASS, Some(bubble_proc), IDC_HAND),
        (popup::CLASS, Some(popup::proc), IDC_HAND),
        (menu::CLASS, Some(menu::proc), IDC_HAND),
    ];
    let names: Vec<Vec<u16>> = classes.iter().map(|(n, _, _)| wide(n)).collect();
    for ((_, proc, cursor), name) in classes.iter().zip(&names) {
        unsafe {
            let mut wc: WNDCLASSEXW = std::mem::zeroed();
            wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
            wc.lpfnWndProc = *proc;
            wc.hInstance = hinstance;
            wc.lpszClassName = name.as_ptr();
            wc.hCursor = LoadCursorW(
                null_mut(),
                if cursor.is_null() { IDC_ARROW } else { *cursor },
            );
            RegisterClassExW(&wc);
        }
    }

    // A hidden top-level window: owns the timer and receives what the workers post and what
    // Windows broadcasts (a theme switch, lock and unlock). The pet window cannot do that: it is
    // a child of Explorer's taskbar and dies with it.
    let title = wide("Clawdy");
    let controller = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            names[0].as_ptr(),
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
            settings,
            side,
            placed_side: side,
            pet: None,
            layout: None,
            store: Store::default(),
            interrupts: InterruptWatch::default(),
            hooks_at: 0,
            interrupts_at: 0,
            claude_running: procs::snapshot().claude_running,
            i18n: Rc::new(I18n::load(settings.language, system_is_ukrainian)),
            bubble: Bubble::new(),
            atlas: Atlas::load_for(settings.theme.is_new_year(), false, gfx::light_mode()),
            player: Player::new(side == Side::Left),
            brain: Brain::default(),
            last_base: None,
            last_activity: now_ms(),
            snooze_until: 0,
            bubble_text: None,
            bubble_until: 0,
            notify: None,
            notify_at: 0,
            covered: false,
            paused: false,
            relocate: true,
            new_year: settings.theme.is_new_year(),
            compact: false,
            guest: None,
            icons: Rc::from([]),
            update: Updates {
                next_check: now_ms(),
                ..Updates::default()
            },
            next_hat_fall: now_ms() + 180_000,
            snow: Vec::new(),
            snow_at: 0,
            light_bar: gfx::light_mode(),
        })
    });

    unsafe {
        SetTimer(controller, TIMER_ANIM, ANIM_MS, None);
        // Lock / unlock notifications (the pet pauses while the screen is locked).
        if windows_sys::Win32::System::RemoteDesktop::WTSRegisterSessionNotification(controller, 0)
            == 0
        {
            eprintln!("no lock notifications: the pet will not pause on a locked screen");
        }
    }
    let target = controller as usize;
    std::thread::spawn(move || layout_worker(target));
    // installers of earlier updates: gone once the update that ran them is done
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(60));
        update::remove_old_downloads();
    });
    std::thread::spawn(move || ipc::serve(target, WM_APP_EVENT));
    std::thread::spawn(move || desktop_toasts::watch(target, WM_APP_EVENT));
    // Claude Desktop chats count as seen once its window comes to the foreground.
    unsafe {
        windows_sys::Win32::UI::Accessibility::SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            null_mut(),
            Some(on_foreground),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
    }
    eprintln!("listening on {}", ipc::pipe_name());

    let mut msg: MSG = unsafe { std::mem::zeroed() };
    while unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Sends stderr (all `eprintln!` diagnostics) to a file.
fn redirect_stderr(path: &str) {
    use std::os::windows::io::IntoRawHandle;
    use windows_sys::Win32::System::Console::{STD_ERROR_HANDLE, SetStdHandle};
    if let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        unsafe { SetStdHandle(STD_ERROR_HANDLE, file.into_raw_handle() as _) };
    }
}

fn arg_value<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

/// The installed app, not a development build (no hooks, no updates).
fn installed_copy() -> bool {
    std::env::current_exe().is_ok_and(|exe| !dev_build(&exe))
}

/// `exe` was built here and never installed: it lies under the `target` folder of a Cargo
/// workspace. A folder that is only named `target` (a user called so) is not one.
fn dev_build(exe: &std::path::Path) -> bool {
    exe.ancestors().skip(1).any(|dir| {
        dir.file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("target"))
            && dir
                .parent()
                .is_some_and(|workspace| workspace.join("Cargo.toml").is_file())
    })
}

/// Update state (PROTOCOL §7).
#[derive(Default)]
struct Updates {
    /// A check or a download is running.
    busy: bool,
    /// A newer release found by the last check.
    available: Option<update::Release>,
    next_check: u64,
}

/// What an update worker thread reports.
enum UpdateNews {
    Checked {
        manual: bool,
        result: Result<Option<update::Release>, String>,
    },
    /// The installer was downloaded, checked and started (or not).
    Downloaded {
        manual: bool,
        result: Result<PathBuf, String>,
    },
}

/// Keeps our hooks in every Claude settings file (PROTOCOL §1): `~/.claude\settings.json` and a
/// moved Claude folder (`CLAUDE_CONFIG_DIR`); adds them when Claude Code was installed after
/// Clawdy, points them here when Clawdy was moved. At the start, when Claude starts and every
/// 10 min. Only for an installed copy, never a dev build.
fn ensure_hooks() {
    // one pass at a time: the 10 min one and Claude's start can fall together, and two passes
    // would read and write the same file side by side
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    /// Free again when the pass ends, however it ends.
    struct Pass;
    impl Drop for Pass {
        fn drop(&mut self) {
            BUSY.store(false, Ordering::SeqCst);
        }
    }
    if !installed_copy() || BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    let _pass = Pass;
    ensure_hooks_now();
}

fn ensure_hooks_now() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(helper) = exe
        .parent()
        .map(|d| d.join("clawdy-hook.exe"))
        .filter(|h| h.is_file())
    else {
        return;
    };
    let config = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    for settings in hooks_install::settings_paths(config.as_deref()) {
        if settings.parent().is_some_and(|d| d.is_dir()) {
            let result = hooks_install::ensure_file(&settings, &helper);
            eprintln!("hooks: {} -> {result:?}", settings.display());
        }
    }
}

/// `--install-hooks` / `--uninstall-hooks`: used by the installer and for development.
fn run_hooks_command(args: &[String]) -> i32 {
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
    // one file when it is named; else every file the app keeps hooks in (a moved Claude folder
    // too: the uninstaller must not leave hooks there that point at a deleted helper)
    let results = match arg_value(args, "--settings") {
        Some(path) => {
            let path = PathBuf::from(path);
            let result = hooks_install::apply_to_file(&path, command.as_deref());
            vec![(path, result)]
        }
        None => {
            let config = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
            hooks_install::apply_everywhere(config.as_deref(), command.as_deref())
        }
    };
    if results.is_empty() {
        eprintln!("cannot find the user profile");
        return 2;
    }
    for (settings, result) in &results {
        match result {
            Ok(true) => eprintln!("{}: updated", settings.display()),
            Ok(false) => eprintln!("{}: no change", settings.display()),
            Err(e) => eprintln!("{}: {e}", settings.display()),
        }
    }
    hooks_install::exit_code(&results)
}

/// Set by the UI thread when it needs the taskbar layout again (after a position change or a
/// lost pet window); the worker then sends it even if nothing changed.
static LAYOUT_WANTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// Until then (Unix ms) the taskbar is read whole at every look: a window came to the front.
static LAYOUT_FAST_UNTIL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
const LAYOUT_FAST_MS: u64 = 3_000;
const LAYOUT_SLOW_MS: u64 = 10_000;

/// A whole read of the taskbar (every button, through UI Automation) costs about 8 ms of CPU:
/// made every 1.5 s it was three quarters of all the app used (measured 2026-12-21: 0.54 % of
/// a core out of 0.70 %). So it is made only when something says the taskbar may have changed:
/// the app asks (`LAYOUT_WANTED`); the taskbar moved, was resized or rescaled, or its icons
/// were aligned another way (looked at every 1.5 s, which costs nothing); a window came to the
/// front in the last 3 s (apps opening and closing change the buttons), or the last read gave
/// another layout than the one before (it is still changing); and every 10 s anyway, for what none of these shows (a new tray icon, a button switched on in Settings).
fn layout_read_due(
    asked: bool,
    moved: bool,
    now: u64,
    fast_until: u64,
    read_at: Option<u64>,
) -> bool {
    asked
        || moved
        || (now < fast_until && fast_until - now <= LAYOUT_FAST_MS)
        || read_at.is_none_or(|at| now < at || now - at >= LAYOUT_SLOW_MS)
}

/// At least half of the taskbar `bar` is on its screen: it is shown, not slid away by auto-hide
/// (a hidden one keeps 2 px on the screen).
fn mostly_on(bar: Rect, screen: Rect) -> bool {
    let width = (bar.right.min(screen.right) - bar.left.max(screen.left)).max(0) as i64;
    let height = (bar.bottom.min(screen.bottom) - bar.top.max(screen.top)).max(0) as i64;
    2 * width * height >= bar.width() as i64 * bar.height() as i64
}

/// Looks at the taskbar and the process list on a COM (MTA) worker thread. A layout is sent
/// only when it changed (or was asked for); a missing UI Automation is retried, and the process
/// list keeps coming either way.
fn layout_worker(controller: usize) {
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    if !com {
        eprintln!("COM init failed: no taskbar layout");
    }
    let mut probe: Option<taskbar::Probe> = None;
    let mut last: Option<Layout> = None;
    // where the taskbar was at the last whole read, and when that was (Unix ms)
    let mut seen: Option<(usize, Rect, Edge, u32, bool)> = None;
    let mut read_at: Option<u64> = None;
    let class = wide("Shell_TrayWnd");
    let mut last_procs = Instant::now()
        .checked_sub(PROCS_POLL)
        .unwrap_or_else(Instant::now);
    while unsafe { IsWindow(controller as HWND) } != 0 {
        if com && probe.is_none() {
            probe = taskbar::Probe::new()
                .map_err(|e| eprintln!("UI Automation unavailable: {e}"))
                .ok();
        }
        let tray = unsafe { FindWindowW(class.as_ptr(), null()) };
        if let (Some(p), false) = (probe.as_ref(), tray.is_null()) {
            let mut r: RECT = unsafe { std::mem::zeroed() };
            unsafe { GetWindowRect(tray, &mut r) };
            let rect = Rect {
                left: r.left,
                top: r.top,
                right: r.right,
                bottom: r.bottom,
            };
            let screen = monitor_of(tray);
            let edge = Edge::of(rect, screen);
            let place = (
                tray as usize,
                rect,
                edge,
                unsafe { GetDpiForWindow(tray) },
                taskbar::icons_centered(),
            );
            let now = now_ms();
            // An auto-hidden taskbar that has slid off its screen: nothing to read (its buttons
            // are off the bar, the read is never whole) and nothing to place: the pet is its
            // child and out of sight with it. The next look after it is back reads it.
            let due = mostly_on(rect, screen)
                && layout_read_due(
                    LAYOUT_WANTED.load(Ordering::SeqCst),
                    seen != Some(place),
                    now,
                    LAYOUT_FAST_UNTIL.load(Ordering::SeqCst),
                    read_at,
                );
            match due.then(|| p.layout(tray as usize, rect, edge)) {
                None => {}           // nothing says the taskbar changed: no read this time
                Some(Ok(None)) => {} // not a whole taskbar (a menu is open): keep the last
                Some(Ok(Some(layout))) => {
                    seen = Some(place);
                    read_at = Some(now);
                    let wanted = LAYOUT_WANTED.swap(false, Ordering::SeqCst);
                    if wanted || last.as_ref() != Some(&layout) {
                        // a taskbar that changes goes on changing for a moment (its own
                        // animation, another scale): read at every look until it stands still,
                        // or a picture from the middle of it would stay for 10 s
                        LAYOUT_FAST_UNTIL.store(now + LAYOUT_FAST_MS, Ordering::SeqCst);
                        if post_boxed(controller, WM_APP_LAYOUT, layout.clone()) {
                            last = Some(layout);
                        } else {
                            LAYOUT_WANTED.store(true, Ordering::SeqCst); // again next time
                        }
                    }
                }
                Some(Err(e)) => {
                    eprintln!("taskbar read failed: {e}");
                    probe = None; // a new one next time (Explorer may have restarted)
                }
            }
        }
        if last_procs.elapsed() >= PROCS_POLL {
            last_procs = Instant::now();
            post_boxed(controller, WM_APP_PROCS, procs::snapshot());
        }
        std::thread::sleep(LAYOUT_POLL);
    }
}

unsafe extern "system" fn on_foreground(
    _hook: windows_sys::Win32::UI::Accessibility::HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    let controller = CONTROLLER.load(Ordering::SeqCst) as HWND;
    // a window opened, closed or came forward: the taskbar's buttons may change with it
    LAYOUT_FAST_UNTIL.store(now_ms() + LAYOUT_FAST_MS, Ordering::SeqCst);
    // another window in front: the moment the taskbar may take the pet's window (`embed`)
    unsafe { PostMessageW(controller, WM_APP_FOREGROUND, 0, 0) };
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    let path = procs::image_path(pid)
        .unwrap_or_default()
        .to_ascii_lowercase();
    if clawdy_core::procs::is_claude_desktop_exe(&path) {
        unsafe { PostMessageW(controller, WM_APP_DESKTOP_SEEN, 0, 0) };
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
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Something set for `at` (Unix ms) is due at `now`. Also when the clock went back (Windows
/// sets it right after sign-in): `at` is then further away than `wait`, the longest it is ever
/// set ahead, and waiting for it would take as long as the clock's step.
fn due(at: u64, now: u64, wait: u64) -> bool {
    now >= at || at - now > wait
}

/// How long a window the taskbar did not take waits after the next question: twice as long
/// each time, a minute at most.
fn next_embed_wait(wait: u64) -> u64 {
    (wait * 2).min(EMBED_WAIT_MAX_MS)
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
                // a chat's id holds its title, which is never logged (PROTOCOL §6)
                let id = if event.host == "desktop-chat" {
                    "a chat"
                } else {
                    event.session_id.as_str()
                };
                eprintln!("event {} from {} ({id})", event.event, event.host);
                match app.store.apply(&event) {
                    Some(OneShot::Done) => app.player.request(Shot::Done),
                    Some(OneShot::Error) => {
                        app.player.request(Shot::Error);
                        // away: nobody is there to read the bubble, the clip still plays
                        // (PROTOCOL §5.3)
                        if user_idle_ms() < behavior::AWAY_MS {
                            let text = app.i18n.t("bubble.error");
                            app.show_bubble(text, now_ms());
                        }
                    }
                    None => {}
                }
            });
            refresh_popup();
            0
        }
        WM_APP_PROCS => {
            let snap = *unsafe { Box::from_raw(lp as *mut procs::Snapshot) };
            with_app(|app| {
                let now = now_ms();
                app.store
                    .retain_alive(|pid| snap.pids.contains(&pid), snap.taken);
                // Claude Code from an old npm release has no `claude.exe`: it runs under
                // `node.exe`, and the live process of a session of its says that Claude runs
                let running = snap.claude_running || app.store.has_process();
                if running && !app.claude_running {
                    app.last_activity = now; // Claude was just started: wake up
                }
                // hooks at the start, when Claude starts and every 10 min (file I/O: never on
                // the UI thread)
                if running && !app.claude_running || due(app.hooks_at, now, HOOKS_EVERY_MS) {
                    app.hooks_at = now + HOOKS_EVERY_MS;
                    std::thread::spawn(ensure_hooks);
                }
                app.claude_running = running;
                app.refresh_theme(); // "Automatic" switches on 15 December and 16 January
            });
            refresh_popup();
            0
        }
        WM_TIMER if wp == TIMER_ANIM => {
            with_app(|app| app.tick());
            close_on_outside_click();
            0
        }
        WM_APP_CLICK if popup::is_open() => {
            // a second click on the pet closes the list
            popup::close();
            0
        }
        WM_APP_CLICK => {
            menu::close();
            // Collect what the popup needs, then open it outside the APP borrow:
            // the popup's window procedure runs re-entrantly during creation.
            let mut request = None;
            with_app(|app| request = app.popup_request());
            eprintln!(
                "click: open={} just_closed={} -> {}",
                popup::is_open(),
                popup::just_closed(),
                if request.is_some() {
                    "open list"
                } else {
                    "ignore"
                }
            );
            if let Some((rows, anchor, scale, i18n)) = request {
                // Opening the list means "seen": reminders wait 15 min (PROTOCOL §5.3).
                with_app(|app| app.snooze_until = now_ms() + behavior::SNOOZE_MS);
                popup::open(rows, anchor, scale, i18n);
            }
            0
        }
        WM_WTSSESSION_CHANGE => {
            with_app(|app| match wp {
                WTS_SESSION_LOCK => {
                    app.paused = true;
                    // a lock is an absence (PROTOCOL §5.3): the unlock is greeted as a return
                    app.brain.locked();
                    if let Some(b) = app.bubble.as_mut() {
                        b.hide();
                    }
                }
                WTS_SESSION_UNLOCK => app.paused = false,
                _ => {}
            });
            if wp == WTS_SESSION_LOCK {
                // the list and the menu do not stay open on a locked screen (PROTOCOL §5.3);
                // closed outside the borrow above, as everywhere: their procedures run at once
                popup::close();
                menu::close();
            }
            0
        }
        WM_APP_DESKTOP_SEEN => {
            with_app(|app| app.store.clear_host("desktop-chat"));
            refresh_popup();
            0
        }
        WM_APP_FOREGROUND => {
            // a window the taskbar did not take asks again at once, and from a second on
            with_app(|app| {
                if let Some(pet) = app.pet.as_mut().filter(|p| !p.embedded) {
                    pet.embed_at = 0;
                    pet.embed_wait = EMBED_WAIT_MS;
                }
            });
            0
        }
        WM_APP_MENU => {
            // the list and the menu never stay open together; a second right-click closes it
            popup::close();
            if menu::is_open() || menu::just_closed() {
                menu::close();
            } else {
                show_menu(hwnd);
            }
            0
        }
        WM_APP_MENU_CMD => {
            handle_menu(hwnd, wp);
            0
        }
        WM_SETTINGCHANGE => {
            // Light/dark switch: bubbles re-render in the new theme (the list and the menu read
            // the theme every time they open).
            let name = if lp == 0 {
                String::new()
            } else {
                unsafe { wstr(lp as *const u16) }
            };
            if name == "ImmersiveColorSet" {
                // Windows sends this one, and a sent message can come in the middle of a
                // call that holds the app (`SetParent`, a new window): `with_app` would skip
                // it. Posted to ourselves, it comes when nothing else runs.
                unsafe { PostMessageW(hwnd, WM_APP_THEME, 0, 0) };
            }
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_APP_THEME => {
            with_app(|app| {
                app.light_bar = gfx::light_mode(); // snow and pale colours follow the taskbar
                app.atlas.set_light(app.light_bar);
                if let Some(pet) = app.pet.as_mut() {
                    pet.last = None;
                }
                if let Some(g) = app.guest.as_mut() {
                    g.last = None; // the second pet too
                }
                if let Some(b) = app.bubble.as_mut() {
                    b.hide();
                }
            });
            0
        }
        WM_APP_UPDATE => {
            let news = *unsafe { Box::from_raw(lp as *mut UpdateNews) };
            with_app(|app| app.on_update(news));
            0
        }
        WM_APP_PET_GONE => {
            // Explorer restarted: our child window died with the old taskbar. (A window that
            // `keep_in_view` replaced says so too, but it is no longer the pet.)
            with_app(|app| {
                if app.guest.as_ref().is_some_and(|g| g.hwnd as usize == wp) {
                    app.guest = None; // died with the taskbar
                }
                if app.pet.as_ref().is_some_and(|p| p.hwnd as usize == wp) {
                    app.drop_guest();
                    app.pet = None;
                    app.layout = None;
                    LAYOUT_WANTED.store(true, Ordering::SeqCst);
                }
            });
            0
        }
        WM_CLOSE => {
            popup::close();
            with_app(|app| {
                app.bubble = None;
                app.drop_guest();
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
            unsafe { PostMessageW(controller, WM_APP_MENU, 0, 0) };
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

/// Clicking the bubble opens the list, like clicking the pet.
unsafe extern "system" fn bubble_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_LBUTTONUP => {
            let controller = CONTROLLER.load(Ordering::SeqCst) as HWND;
            unsafe { PostMessageW(controller, WM_APP_CLICK, 0, 0) };
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn with_app(f: impl FnOnce(&mut App)) {
    APP.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut()
            && let Some(app) = guard.as_mut()
        {
            f(app);
        }
    });
}

impl App {
    fn apply_layout(&mut self, layout: Layout) {
        if self.layout.as_ref() == Some(&layout) && self.pet.is_some() {
            return;
        }
        let previous_icons = self.layout.as_ref().map(|l| l.icons.len());
        self.layout = Some(layout.clone());
        let previous_side = self.placed_side;

        // the biggest pet that fits the taskbar's thickness
        let horizontal = layout.edge.horizontal();
        let thickness = if horizontal {
            layout.taskbar.height()
        } else {
            layout.taskbar.width()
        };
        let (compact, scale) = pet_size(thickness, horizontal, self.pixel_scale());

        // The side (PROTOCOL §5.4 "Side"; "left" exists only with centered icons): the chosen
        // one when it has room for the widest scene, else the other when that one has; when
        // neither has, the pet stays where it is. It hides only when neither has room for it.
        let (chosen, other, opposite) = match self.side {
            Side::Left => (layout.left_zone, layout.right_zone, Side::Right),
            Side::Right => (layout.right_zone, layout.left_zone, Side::Left),
        };
        let on_other = self.pet.is_some() && self.placed_side == opposite;
        let need = widest_scene(compact, scale, horizontal);
        let (zone, placed) = match takes_other_side(chosen, other, need, on_other) {
            Some(false) => (chosen, self.side),
            Some(true) => (other, opposite),
            None => (None, self.placed_side),
        };
        // Home, facing and the mirrored drawing follow the zone the pet really is in; on a
        // vertical taskbar it faces the desktop.
        let mirror = match layout.edge {
            Edge::Left => true,
            Edge::Right => false,
            _ => placed == Side::Left,
        };
        if placed != self.placed_side || mirror != self.player.mirror_all {
            self.placed_side = placed;
            self.player.mirror_all = mirror;
            self.relocate = true;
        }
        eprintln!(
            "layout: centered={} left={:?} right={:?} widest scene={need} -> zone={:?}",
            layout.centered, layout.left_zone, layout.right_zone, zone
        );
        let Some(zone) = zone else {
            self.drop_guest();
            if let Some(pet) = self.pet.take() {
                unsafe { DestroyWindow(pet.hwnd) };
            }
            return;
        };

        let same_tray = self.pet.as_ref().is_some_and(|p| p.tray == layout.tray);
        if !same_tray {
            self.drop_guest();
            if let Some(old) = self.pet.take() {
                unsafe { DestroyWindow(old.hwnd) };
            }
            self.pet = Pet::create(layout.tray, false).map(|(hwnd, embedded)| Pet {
                hwnd,
                tray: layout.tray,
                embedded,
                scale: 1,
                surface: None,
                zone: Span { left: 0, right: 0 },
                taskbar: layout.taskbar,
                edge: layout.edge,
                last: None,
                dst: POINT { x: 0, y: 0 },
                shown: false,
                embed_at: now_ms() + EMBED_WAIT_MS,
                embed_wait: EMBED_WAIT_MS,
                look_at: 0,
                tray_ordinary: false,
            });
            if self.pet.is_none() {
                LAYOUT_WANTED.store(true, Ordering::SeqCst); // try again with the next layout
            }
        }
        if compact != self.compact {
            self.compact = compact;
            self.atlas = Atlas::load_for(self.new_year, compact, self.light_bar);
            self.player.atlas_changed(&self.atlas, now_ms());
            self.relocate = true;
        }
        let geometry_changed = self
            .pet
            .as_ref()
            .is_some_and(|p| p.edge != layout.edge || p.scale != scale);
        if geometry_changed || self.relocate {
            // a scene on the old geometry cannot go on
            self.drop_guest();
            let b = Bounds::default();
            self.player.cancel_script(now_ms(), &b);
        }
        let more_icons = previous_icons.is_some_and(|n| layout.icons.len() > n);
        let Some(pet) = self.pet.as_mut() else { return };

        // Keep the pet where it is on the screen; when a new taskbar icon now covers it, the
        // icon knocks it away (PROTOCOL §5.4).
        let unchanged = same_tray
            && pet.edge == layout.edge
            && pet.scale == scale
            && placed == previous_side
            && !self.relocate;
        if unchanged {
            let len = if horizontal {
                self.atlas.fw
            } else {
                self.atlas.fh
            } * scale;
            let start = pet.zone.left + self.player.x;
            let dir = knock_dir(pet.zone, zone, start, len);
            self.player.x = start - zone.left;
            if dir != 0 && more_icons && !self.paused {
                eprintln!("knocked away by a taskbar icon ({dir})");
                self.player.knock(dir, now_ms());
            }
        }
        if unchanged {
            // the window moves with its zone: the snow stays where it is on the screen
            let shift = (pet.zone.left - zone.left) as f32;
            for f in self.snow.iter_mut() {
                if horizontal {
                    f.0 += shift;
                } else {
                    f.1 += shift;
                }
            }
        }
        pet.place(zone, layout.taskbar, layout.edge, scale);
        self.icons = layout
            .icons
            .iter()
            .map(|i| (i.left + i.right) / 2 - zone.left)
            .collect();
    }

    /// Asks GitHub for a newer release on a worker thread; the answer comes as WM_APP_UPDATE.
    fn check_updates(&mut self, manual: bool) {
        if self.update.busy {
            return;
        }
        self.update.busy = true;
        let controller = CONTROLLER.load(Ordering::SeqCst);
        std::thread::spawn(move || {
            let news = UpdateNews::Checked {
                manual,
                result: update::check(),
            };
            if !post_boxed(controller, WM_APP_UPDATE, news) {
                UPDATE_LOST.store(true, Ordering::SeqCst);
            }
        });
    }

    /// Downloads and runs the installer of `release` (only for an installed copy).
    fn install_update(&mut self, release: update::Release, manual: bool) {
        if self.update.busy {
            return;
        }
        if !installed_copy() {
            eprintln!(
                "update {}: not installing a development build",
                release.version
            );
            return;
        }
        self.update.busy = true;
        let controller = CONTROLLER.load(Ordering::SeqCst);
        std::thread::spawn(move || {
            // Download, check and start the installer here: CreateProcess can take seconds while
            // antivirus scans a fresh file, and the UI thread must never stall (the pet lives in
            // Explorer's taskbar).
            let result = update::download(&release).and_then(|file| {
                update::install(&file, settings::autostart_enabled()).map(|()| file)
            });
            let news = UpdateNews::Downloaded { manual, result };
            if !post_boxed(controller, WM_APP_UPDATE, news) {
                UPDATE_LOST.store(true, Ordering::SeqCst);
            }
        });
    }

    fn on_update(&mut self, news: UpdateNews) {
        self.update.busy = false;
        let now = now_ms();
        match news {
            UpdateNews::Checked { manual, result } => match result {
                Ok(Some(release)) => {
                    eprintln!("update: {} is available", release.version);
                    self.update.available = Some(release.clone());
                    if manual {
                        let text = self
                            .i18n
                            .f("bubble.update.available", &[("version", release.version)]);
                        self.show_bubble(text, now);
                    } else {
                        self.install_update(release, false);
                    }
                }
                Ok(None) => {
                    self.update.available = None;
                    if manual {
                        self.show_bubble(self.i18n.t("bubble.update.latest"), now);
                    }
                }
                Err(e) => {
                    eprintln!("update check failed: {e}");
                    if manual {
                        self.show_bubble(self.i18n.t("bubble.update.failed"), now);
                    } else {
                        self.update.next_check = self.update.next_check.min(now + UPDATE_RETRY_MS);
                    }
                }
            },
            UpdateNews::Downloaded { manual, result } => {
                match result {
                    Ok(file) => {
                        // the installer stops this app and starts the new version
                        eprintln!("update: running {}", file.display());
                        let controller = CONTROLLER.load(Ordering::SeqCst) as HWND;
                        unsafe { PostMessageW(controller, WM_CLOSE, 0, 0) };
                    }
                    Err(e) => {
                        eprintln!("update failed: {e}");
                        if manual {
                            self.show_bubble(self.i18n.t("bubble.update.failed"), now);
                        } else {
                            // as after a check that failed: again in 15 min, not in a day
                            self.update.next_check =
                                self.update.next_check.min(now + UPDATE_RETRY_MS);
                        }
                    }
                }
            }
        }
    }

    /// Removes the second pet's window (the pet window went away or the scene was dropped).
    fn drop_guest(&mut self) {
        if let Some(g) = self.guest.take() {
            unsafe { DestroyWindow(g.hwnd) };
        }
    }

    /// UI scale of the taskbar's monitor (1.0 at 96 DPI).
    fn scale(&self) -> f32 {
        let dpi = self
            .layout
            .as_ref()
            .map_or(96, |l| unsafe { GetDpiForWindow(l.tray as HWND) });
        if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
    }

    /// Integer upscaling for the pixel art (1 at 100 %, 2 at 150–249 %, ...).
    fn pixel_scale(&self) -> i32 {
        (self.scale().round() as i32).max(1)
    }

    fn bounds(&self) -> Option<Bounds> {
        let pet = self.pet.as_ref()?;
        let surface = pet.surface.as_ref()?;
        let scale = pet.scale;
        if !pet.edge.horizontal() {
            // A vertical taskbar: positions run down the zone; it stands at the bottom of it and
            // hops up and down. The taskbar icons are where the second pet comes from.
            let max = (surface.h - self.atlas.fh * scale).max(0);
            let icons = self.icons.clone();
            return Some(Bounds {
                min_x: 0,
                max_x: max,
                home: max,
                scale,
                vertical: true,
                icons,
                glyph: (12.0 * self.scale()).round() as i32,
            });
        }
        let max_x = (surface.w - self.atlas.fw * scale).max(0);
        // Debug builds only: CLAWDY_DEBUG_HOME_AT_ICONS puts the pet's home next to the taskbar
        // icons, so a new app's icon lands on it (a live test of the knock).
        let at_icons =
            cfg!(debug_assertions) && std::env::var_os("CLAWDY_DEBUG_HOME_AT_ICONS").is_some();
        let home = if (self.placed_side == Side::Right) != at_icons {
            max_x
        } else {
            0
        };
        Some(Bounds {
            min_x: 0,
            max_x,
            home,
            scale,
            ..Bounds::default()
        })
    }

    /// Moves the snowflakes (New Year, whatever the pet does); returns true when the frame changed.
    fn step_snow(&mut self, now: u64, snowing: bool) -> bool {
        if !snowing {
            let had = !self.snow.is_empty();
            self.snow.clear();
            self.snow_at = 0;
            return had;
        }
        let Some((dt, next)) = snow_step(self.snow_at, now) else {
            return false;
        };
        self.snow_at = next;
        let Some(pet) = self.pet.as_ref() else {
            return false;
        };
        let Some(surface) = pet.surface.as_ref() else {
            return false;
        };
        let (w, h) = (surface.w as f32, surface.h as f32);
        let mut seed = now as u32 ^ 0x9E37_79B9;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed % 10_000) as f32 / 10_000.0
        };
        let want = ((w / 45.0) as usize).clamp(4, 14);
        while self.snow.len() < want {
            self.snow.push((rnd() * w, rnd() * h, 3.0 + rnd() * 4.0));
        }
        for f in self.snow.iter_mut() {
            if f.0 < 0.0 || f.0 >= w {
                *f = (rnd() * w, 0.0, 3.0 + rnd() * 4.0); // left the window when it moved
            }
            f.1 += f.2 * dt * pet.scale as f32;
            if rnd() < 0.04 {
                f.0 += if rnd() < 0.5 { -1.0 } else { 1.0 };
            }
            if f.1 >= h - 1.0 {
                *f = (rnd() * w, 0.0, 3.0 + rnd() * 4.0);
            }
        }
        true
    }

    /// Re-reads the effective pet theme ("Automatic" depends on the date) and swaps the atlas.
    fn refresh_theme(&mut self) {
        let ny = self.settings.theme.is_new_year();
        if ny != self.new_year {
            self.new_year = ny;
            self.atlas = Atlas::load_for(ny, self.compact, self.light_bar);
            self.player.atlas_changed(&self.atlas, now_ms());
            if let Some(pet) = self.pet.as_mut() {
                pet.last = None;
            }
            if let Some(g) = self.guest.as_mut() {
                g.last = None; // the second pet in the new theme's colours
            }
        }
    }

    fn waiting_text(&self, count: usize) -> String {
        if count > 1 {
            self.i18n
                .f("bubble.waiting.many", &[("count", count.to_string())])
        } else {
            self.i18n.t("bubble.waiting.one")
        }
    }

    /// What Windows says about notifications, asked at most once a second: one answer serves
    /// both "not seen" and Do Not Disturb (PROTOCOL §5.3).
    fn notify_state(&mut self, now: u64) -> Option<i32> {
        // the first condition: the clock went back
        if now < self.notify_at || now >= self.notify_at + NOTIFY_STATE_MS {
            self.notify_at = now;
            self.notify = notification_state();
            // Windows says "a full-screen app" for the whole desktop: one on another monitor,
            // or Presentation Settings alone, leaves the pet's taskbar in view. So the window
            // in front must also cover the main monitor, where that taskbar is.
            self.covered = full_screen_state(self.notify)
                && foreground_rect().is_some_and(|r| covers(r, gfx::screen_size()));
        }
        self.notify
    }

    /// Shows a bubble for 8 s, unless Windows notifications are off (Do Not Disturb etc.).
    fn show_bubble(&mut self, text: String, now: u64) {
        if !notifications_allowed(self.notify_state(now)) {
            return;
        }
        self.bubble_text = Some(text);
        self.bubble_until = now + behavior::BUBBLE_MS;
    }

    fn tick(&mut self) {
        if self.paused {
            return;
        }
        let now = now_ms();
        // a turn the user interrupted: no hook says so, its transcript does (every 2 s)
        if due(self.interrupts_at, now, INTERRUPTS_EVERY_MS) {
            self.interrupts_at = now + INTERRUPTS_EVERY_MS;
            self.interrupts.check(&mut self.store);
        }
        self.notify_state(now); // for `unseen` here and a reminder's bubble below
        let world = World {
            now,
            claude_running: self.claude_running,
            working: self.store.working_count(now),
            compacting: self.store.all_compacting(now),
            wait: self.store.wait(),
            last_activity: self.last_activity.max(self.store.last_event),
            user_idle_ms: user_idle_ms(),
            snooze_until: self.snooze_until,
            unseen: self.covered,
        };
        let (base, remind) = self.brain.decide(&world);
        if self.last_base != Some(base) {
            eprintln!("state: {base:?}");
            if base == Base::Idle {
                // the beanie falls 3-6 minutes after the pet became idle (PROTOCOL §5.5): not at
                // once on coming back to idle after a long time of work
                self.next_hat_fall = now + 180_000 + (now.wrapping_mul(2654435761) % 180_000);
            }
            self.last_base = Some(base);
        }
        if let Some(r) = remind {
            eprintln!("reminder: {r:?}");
            let count = world.wait.map_or(0, |w| w.count);
            let text = match r {
                Reminder::Wave => {
                    self.player.request(Shot::Wave);
                    self.waiting_text(count)
                }
                Reminder::Scene => {
                    self.player.request(Shot::Scene);
                    self.i18n.t("bubble.attention")
                }
                Reminder::BubbleOnly => self.i18n.t("bubble.attention"),
                Reminder::Return { oldest, count } => {
                    self.player.request(Shot::Wave);
                    self.i18n.returned(now.saturating_sub(oldest), count)
                }
            };
            self.show_bubble(text, now);
        }

        if UPDATE_LOST.swap(false, Ordering::SeqCst) {
            self.update.busy = false;
        }
        if due(self.update.next_check, now, UPDATE_EVERY_MS) {
            self.update.next_check = now + UPDATE_EVERY_MS;
            if installed_copy() {
                self.check_updates(false);
            }
        }

        if self.new_year && base == Base::Idle && now >= self.next_hat_fall {
            self.player.request(Shot::HatFall);
            // next time in 3-6 minutes
            self.next_hat_fall = now + 180_000 + (now.wrapping_mul(2654435761) % 180_000);
        }
        // New Year: it snows all the time, whatever the pet does (PROTOCOL §5.5)
        let snowing = self.new_year;
        let snow_moved = self.step_snow(now, snowing);

        if let Some(pet) = self.pet.as_mut() {
            pet.keep_in_view(now, self.covered);
        }
        // Explorer was stopped: the pet's window, a child of its taskbar, is gone with it, and
        // no message says so (seen 2026-12-21: 2.5 s of drawing into a dead window). No pet
        // until the next layout, with the new taskbar, makes one.
        if self
            .pet
            .as_ref()
            .is_some_and(|p| unsafe { IsWindow(p.hwnd) } == 0)
        {
            eprintln!("the pet window is gone with its taskbar");
            self.drop_guest();
            self.pet = None;
            self.layout = None;
            LAYOUT_WANTED.store(true, Ordering::SeqCst);
        }
        let Some(b) = self.bounds() else {
            // no pet to hang a bubble on (Explorer restarts, the taskbar has no room for it)
            if let Some(bubble) = self.bubble.as_mut() {
                bubble.hide();
            }
            return;
        };
        if self.relocate {
            self.player.x = b.home;
            self.relocate = false;
        }
        self.player.x = self.player.x.clamp(b.min_x, b.max_x);
        let changed = self.player.tick(now, base, &self.atlas, &b);
        let Some(pet) = self.pet.as_mut() else { return };
        if changed || snow_moved || pet.last.is_none() {
            pet.render(
                &self.atlas,
                &self.player,
                &self.snow,
                snow_style(self.light_bar),
            );
        }
        show_guest(&mut self.guest, pet, &self.atlas, &self.player);

        let anchor = pet.anchor(self.player.x, &self.atlas);
        let scale = self.scale();
        // a bubble never lies over a full-screen app: hidden while the pet is not seen, and back
        // for the rest of its time when the pet is seen again (PROTOCOL §5.3)
        let hidden = popup::is_open() || menu::is_open() || self.covered;
        if let Some(bubble) = self.bubble.as_mut() {
            match &self.bubble_text {
                Some(text) if now < self.bubble_until && !hidden => {
                    bubble.show(text, anchor, scale)
                }
                _ => bubble.hide(),
            }
        }
    }

    /// Everything needed to open the list, or None when the click should just close it.
    #[allow(clippy::type_complexity)]
    fn popup_request(&mut self) -> Option<(Vec<popup::Row>, Anchor, f32, Rc<I18n>)> {
        if popup::is_open() || popup::just_closed() {
            return None; // the click that closed it must not reopen it
        }
        let rows = self.popup_rows();
        let pet = self.pet.as_ref()?;
        let anchor = pet.anchor(self.player.x, &self.atlas);
        if let Some(b) = self.bubble.as_mut() {
            b.hide();
        }
        self.bubble_text = None; // seen: it must not come back when the list closes
        Some((rows, anchor, self.scale(), self.i18n.clone()))
    }

    /// One row per session waiting for the user, for the list.
    fn popup_rows(&self) -> Vec<popup::Row> {
        self.store
            .waiting()
            .into_iter()
            .map(|s| popup::Row {
                title: s.title(),
                subtitle: self.i18n.host(&s.host),
                since: s.since,
                attention: s.state == SessionState::Attention,
                error: s.error,
                target: focus::Target {
                    host: s.host.clone(),
                    claude_pid: s.pid,
                    cwd: s.cwd.clone(),
                },
            })
            .collect()
    }
}

/// Keeps an open list in step with the sessions (called after anything that changes them).
fn refresh_popup() {
    if !popup::is_open() {
        return;
    }
    let mut rows = None;
    with_app(|app| rows = Some(app.popup_rows()));
    if let Some(rows) = rows {
        popup::set_rows(rows);
    }
}

impl Pet {
    /// A layered window in the taskbar (its child when possible; else top-most). A click-through
    /// one never takes the mouse (the second pet over the taskbar icons).
    fn create(tray: usize, click_through: bool) -> Option<(HWND, bool)> {
        let hwnd = Pet::window(click_through)?;
        let embedded = embed(hwnd, tray);
        eprintln!("pet window created, embedded in taskbar: {embedded}");
        Some((hwnd, embedded))
    }

    /// A layered window of its own, not shown yet.
    fn window(click_through: bool) -> Option<HWND> {
        let class = wide("ClawdyPet");
        let title = wide("Clawdy pet");
        let hinstance = unsafe { GetModuleHandleW(null()) };
        let through = if click_through { WS_EX_TRANSPARENT } else { 0 };
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | through,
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
        Some(hwnd)
    }

    /// For a window the taskbar did not take (`embed` says when that is). Asks the taskbar again
    /// with a new window: at once when the taskbar is back among the ordinary windows (looked
    /// for every second) or another window comes to the front, and otherwise after 1 s, 2, 4…
    /// up to a minute. Until it agrees, keeps this one in view: Windows puts the taskbar over a
    /// top-most window whenever the taskbar is used, and a full-screen app must not have the
    /// pet on top of it. While the taskbar is in the Start menu's layer nothing of ours can
    /// show over it: the pet is out of sight until the user's next click anywhere.
    fn keep_in_view(&mut self, now: u64, covered: bool) {
        if self.embedded || !self.shown {
            return;
        }
        if due(self.look_at, now, EMBED_WAIT_MS) {
            self.look_at = now + EMBED_WAIT_MS;
            let ordinary = among_ordinary_windows(self.tray as HWND);
            if ordinary && !self.tray_ordinary {
                self.embed_at = 0;
                self.embed_wait = EMBED_WAIT_MS;
            }
            self.tray_ordinary = ordinary;
        }
        if due(self.embed_at, now, EMBED_WAIT_MAX_MS) {
            self.embed_at = now + self.embed_wait;
            self.embed_wait = next_embed_wait(self.embed_wait);
            if let Some(hwnd) = Pet::window(false) {
                if embed(hwnd, self.tray) {
                    eprintln!("the taskbar took the pet window now");
                    // the old window's WM_APP_PET_GONE names a window that is no longer the pet
                    unsafe { DestroyWindow(self.hwnd) };
                    self.hwnd = hwnd;
                    self.embedded = true;
                    self.shown = false;
                    self.place(self.zone, self.taskbar, self.edge, self.scale);
                    return;
                }
                unsafe { DestroyWindow(hwnd) };
            }
        }
        unsafe {
            let visible = IsWindowVisible(self.hwnd) != 0;
            if covered {
                if visible {
                    ShowWindow(self.hwnd, SW_HIDE);
                }
            } else if !visible || below(self.hwnd, self.tray as HWND) {
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
    }

    /// Puts the window over `zone` of the taskbar: the zone's full length along the taskbar and
    /// the taskbar's full thickness across it.
    fn place(&mut self, zone: Span, taskbar: Rect, edge: Edge, scale: i32) {
        let screen = if edge.horizontal() {
            Rect {
                left: zone.left,
                top: taskbar.top,
                right: zone.right,
                bottom: taskbar.bottom,
            }
        } else {
            Rect {
                left: taskbar.left,
                top: zone.left,
                right: taskbar.right,
                bottom: zone.right,
            }
        };
        let (w, h) = (screen.width(), screen.height());
        if self.surface.as_ref().is_none_or(|s| s.w != w || s.h != h) {
            self.surface = Dib::new(w, h);
        }
        self.scale = scale;
        self.zone = zone;
        self.taskbar = taskbar;
        self.edge = edge;
        self.last = None;

        // Child coordinates are relative to the taskbar window.
        self.dst = if self.embedded {
            POINT {
                x: screen.left - taskbar.left,
                y: screen.top - taskbar.top,
            }
        } else {
            POINT {
                x: screen.left,
                y: screen.top,
            }
        };
        if !self.shown {
            // The first time only: show it there. Later moves come with the next picture.
            self.shown = true;
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    if self.embedded {
                        HWND_TOP
                    } else {
                        HWND_TOPMOST
                    },
                    self.dst.x,
                    self.dst.y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
    }

    /// Top of the pet's frame in the window on a horizontal taskbar: centred, or standing on a
    /// low taskbar's bottom edge.
    fn frame_top(&self, window_h: i32, fh: i32) -> i32 {
        pet_top(window_h, fh * self.scale)
    }

    /// Where the frame is drawn in the window for position `pos` along the taskbar.
    fn frame_at(&self, pos: i32, atlas: &Atlas) -> (i32, i32) {
        let Some(s) = self.surface.as_ref() else {
            return (0, 0);
        };
        if self.edge.horizontal() {
            (pos, self.frame_top(s.h, atlas.fh))
        } else {
            ((s.w - atlas.fw * self.scale) / 2, pos)
        }
    }

    /// The screen point next to the pet just outside the taskbar, where the bubble's tail points
    /// and the list opens: above a bottom taskbar, below a top one, beside a vertical one.
    fn anchor(&self, pos: i32, atlas: &Atlas) -> Anchor {
        let s = self.scale;
        let centre_x = self.zone.left + pos + atlas.fw * s / 2;
        let centre_y = self.zone.left + pos + atlas.fh * s * 2 / 3;
        match self.edge {
            Edge::Bottom => Anchor {
                x: centre_x,
                y: self.taskbar.top - 2,
                edge: Edge::Bottom,
            },
            Edge::Top => Anchor {
                x: centre_x,
                y: self.taskbar.bottom + 2,
                edge: Edge::Top,
            },
            Edge::Left => Anchor {
                x: self.taskbar.right + 2,
                y: centre_y,
                edge: Edge::Left,
            },
            Edge::Right => Anchor {
                x: self.taskbar.left - 2,
                y: centre_y,
                edge: Edge::Right,
            },
        }
    }

    fn render(
        &mut self,
        atlas: &Atlas,
        p: &Player,
        snow: &[(f32, f32, f32)],
        (colours, size): ([u32; 2], i32),
    ) {
        let pos = p.draw_pos(atlas);
        let key = (p.clip, p.frame, pos, p.mirrored(), p.shadow);
        if self.last == Some(key) && snow.is_empty() {
            return; // nothing changed: no redraw
        }
        let (x, y) = self.frame_at(pos, atlas);
        let Some(s) = self.surface.as_mut() else {
            return;
        };
        let (sw, sh) = (s.w, s.h);
        let buf = s.pixels();
        buf.fill(0);
        atlas.draw(
            buf,
            sw as usize,
            p.clip,
            p.frame,
            x,
            y,
            self.scale,
            p.mirrored(),
        );
        // a contact shadow on the head under the second pet's feet
        anim::contact_shadow(buf, sw, atlas, p, x, self.scale);
        for &(fx, fy, speed) in snow {
            let colour = colours[usize::from(speed >= 5.0)]; // the faster ones are nearer
            let (x0, y0) = (fx as i32, fy as i32);
            for dy in 0..self.scale * size {
                for dx in 0..self.scale * size {
                    let (x, y) = (x0 + dx, y0 + dy);
                    if x >= 0 && y >= 0 && x < sw && y < sh {
                        let i = (y * sw + x) as usize;
                        if buf[i] == 0 {
                            buf[i] = colour;
                        }
                    }
                }
            }
        }
        update_layered(self.hwnd, s, Some(self.dst));
        self.last = Some(key);
    }
}

/// Makes `hwnd` a child of the taskbar: it hides with the taskbar and is in the right place among
/// the windows. False when Windows refuses, and the window stays one of its own; the reason is
/// written to the log once.
///
/// When it refuses (Windows 11 build 26300, measured 2026-12-21): while the Start menu is open
/// Windows keeps the taskbar in a layer of windows above the ordinary ones (window band 6, not
/// 1). There it takes no child (`SetParent` fails with error 87) and no window of ours can lie
/// over it. The layer is left when some window comes to the front.
fn embed(hwnd: HWND, tray: usize) -> bool {
    static LOGGED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    // Debug builds only: CLAWDY_DEBUG_NO_EMBED keeps the window out of the taskbar (a live test
    // of the top-most window that stands in for it).
    if cfg!(debug_assertions) && std::env::var_os("CLAWDY_DEBUG_NO_EMBED").is_some() {
        return false;
    }
    unsafe {
        SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_CHILD | WS_CLIPSIBLINGS) as isize);
        SetLastError(0);
        SetParent(hwnd, tray as HWND);
        if GetParent(hwnd) as usize == tray {
            return true;
        }
        let error = GetLastError();
        SetWindowLongPtrW(hwnd, GWL_STYLE, WS_POPUP as isize);
        SetParent(hwnd, null_mut());
        if LOGGED.swap(error, Ordering::SeqCst) != error {
            eprintln!("the taskbar does not take the pet window: error {error}");
        }
        false
    }
}

/// `window` is one of the ordinary top-level windows: a walk through them finds it. A window
/// Windows keeps in a higher layer (the taskbar while the Start menu is open) is not there.
fn among_ordinary_windows(window: HWND) -> bool {
    let mut next = unsafe { GetTopWindow(null_mut()) };
    while !next.is_null() {
        if next == window {
            return true;
        }
        next = unsafe { GetWindow(next, GW_HWNDNEXT) };
    }
    false
}

/// `other` is somewhere above `hwnd` in the order Windows draws the windows in.
fn below(hwnd: HWND, other: HWND) -> bool {
    let mut above = unsafe { GetWindow(hwnd, GW_HWNDPREV) };
    while !above.is_null() {
        if above == other {
            return true;
        }
        above = unsafe { GetWindow(above, GW_HWNDPREV) };
    }
    false
}

/// Shows `s` in the layered window `hwnd` (per-pixel alpha); with `dst`, also moves and resizes
/// it to `s` there, in the same call.
fn update_layered(hwnd: HWND, s: &Dib, dst: Option<POINT>) {
    let size = SIZE { cx: s.w, cy: s.h };
    let src = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let ok = unsafe {
        UpdateLayeredWindow(
            hwnd,
            null_mut(),
            dst.as_ref().map_or(null(), |p| p as *const POINT),
            &size,
            s.dc,
            &src,
            0,
            &blend,
            ULW_ALPHA,
        )
    };
    if ok == 0 {
        eprintln!(
            "UpdateLayeredWindow failed: {}",
            std::io::Error::last_os_error()
        );
    }
}

/// Shows, moves or hides the second pet's window for the scene on a vertical taskbar.
fn show_guest(slot: &mut Option<GuestWin>, pet: &Pet, atlas: &Atlas, p: &Player) {
    let Some(g) = p.guest else {
        if let Some(old) = slot.take() {
            unsafe { DestroyWindow(old.hwnd) };
        }
        return;
    };
    // a window the taskbar did not take, while it has taken the pet's since: a new one
    if slot.as_ref().is_some_and(|g| !g.embedded && pet.embedded)
        && let Some(old) = slot.take()
    {
        unsafe { DestroyWindow(old.hwnd) };
    }
    if slot.is_none() {
        let Some((hwnd, embedded)) = Pet::create(pet.tray, true) else {
            return;
        };
        *slot = Some(GuestWin {
            hwnd,
            embedded,
            surface: None,
            last: None,
        });
    }
    let Some(win) = slot.as_mut() else { return };
    let s = pet.scale;
    let (w, h) = (atlas.fw * s, atlas.fh * s);
    if win.surface.as_ref().is_none_or(|d| d.w != w || d.h != h) {
        win.surface = Dib::new(w, h);
    }
    if win.last == Some((g, s)) {
        return;
    }
    let Some(d) = win.surface.as_mut() else {
        return;
    };
    let buf = d.pixels();
    buf.fill(0);
    atlas.draw(buf, w as usize, g.clip, g.frame, 0, 0, s, !p.mirror_all);
    if let Some(cut) = g.cut {
        // behind the icon: nothing at or past the cut line
        let from = (cut - g.pos).clamp(0, h) as usize;
        buf[from * w as usize..].fill(0);
    }
    update_layered(win.hwnd, d, None);
    // screen position: centred across the taskbar like the pet, `pos` down its zone
    let (sx, sy) = (
        pet.taskbar.left + (pet.taskbar.width() - w) / 2,
        pet.zone.left + g.pos,
    );
    let (x, y, after) = if win.embedded {
        (sx - pet.taskbar.left, sy - pet.taskbar.top, HWND_TOP)
    } else {
        (sx, sy, HWND_TOPMOST)
    };
    unsafe { SetWindowPos(win.hwnd, after, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW) };
    win.last = Some((g, s));
}

/// Snowflakes (PROTOCOL §5.5): colours (premultiplied ARGB, far and near) and size in pet pixels.
/// White, 1 px, on a dark taskbar; on a light one two darker blue-greys at 2×2 px, so they show.
fn snow_style(light_bar: bool) -> ([u32; 2], i32) {
    if light_bar {
        ([0xFF6F_87A8, 0xFF4F_6A8F], 2)
    } else {
        ([0xFFF2_F2F2, 0xFFF2_F2F2], 1)
    }
}

/// Milliseconds since the last keyboard or mouse input.
fn user_idle_ms() -> u64 {
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    if unsafe { GetLastInputInfo(&mut info) } == 0 {
        return 0;
    }
    unsafe { GetTickCount() }.wrapping_sub(info.dwTime) as u64
}

/// What Windows says about showing notifications now (a `QUNS_*` value); None when it cannot
/// tell.
fn notification_state() -> Option<i32> {
    use windows_sys::Win32::UI::Shell::SHQueryUserNotificationState;
    let mut state = 0;
    let hr = unsafe { SHQueryUserNotificationState(&mut state) };
    (hr == 0).then_some(state)
}

/// The snow's clock (PROTOCOL §5.5: moved every 60 ms). `last` is when the step before was due
/// (0: none yet). None: not yet. Else how many seconds of falling this step is, and the new
/// `last`. The timer's ticks come a little late (25 ms asked, 31 ms given), so the next step
/// is due 60 ms after this one was due, not after the tick that made it: counted from the
/// ticks, a step would take 62 ms or more. After a pause (lock, sleep) the snow goes on from
/// where it stopped: one long step would send every flake past the bottom at once.
fn snow_step(last: u64, now: u64) -> Option<(f32, u64)> {
    const STEP_MS: u64 = 60;
    if last == 0 || now < last {
        return Some((0.0, now)); // the first step, or the clock went back: go on from here
    }
    match now - last {
        late if late < STEP_MS => None,
        late if late < 2 * STEP_MS => Some((STEP_MS as f32 / 1000.0, last + STEP_MS)),
        _ => Some((2.0 * STEP_MS as f32 / 1000.0, now)),
    }
}

/// Windows says a full-screen app runs somewhere (a `QUNS_*` value from `notification_state`).
fn full_screen_state(state: Option<i32>) -> bool {
    use windows_sys::Win32::UI::Shell::{QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN};
    matches!(state, Some(QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN))
}

/// The window the user works in, in screen pixels.
fn foreground_rect() -> Option<Rect> {
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let window = unsafe { GetForegroundWindow() };
    (!window.is_null() && unsafe { GetWindowRect(window, &mut r) } != 0).then_some(Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    })
}

/// `window` covers the whole main monitor, whose corner is (0, 0) and size is `screen`: the
/// taskbar the pet lives on is under it. A maximized window ends at the taskbar and does not.
fn covers(window: Rect, (width, height): (i32, i32)) -> bool {
    window.left <= 0 && window.top <= 0 && window.right >= width && window.bottom >= height
}

/// False under Do Not Disturb / quiet hours / presentation mode / a full-screen app; true when
/// Windows cannot tell.
fn notifications_allowed(state: Option<i32>) -> bool {
    use windows_sys::Win32::UI::Shell::QUNS_ACCEPTS_NOTIFICATIONS;
    state.is_none_or(|s| s == QUNS_ACCEPTS_NOTIFICATIONS)
}

/// Closes the list and the menu when a mouse button goes down anywhere else (the pet itself
/// toggles them through its click messages). Windows does not always deactivate them: a window
/// of a background app may never become the foreground one.
fn close_on_outside_click() {
    let (menu_open, popup_open) = (menu::is_open(), popup::is_open());
    if !menu_open && !popup_open {
        return;
    }
    let down = unsafe {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
        [0x01, 0x02, 0x04]
            .iter()
            .any(|&vk| (GetAsyncKeyState(vk) as u16 & 0x8000) != 0)
    };
    if !down {
        return;
    }
    let mut pt = POINT { x: 0, y: 0 };
    let under = unsafe {
        GetCursorPos(&mut pt);
        WindowFromPoint(pt)
    };
    let mut pet = null_mut();
    with_app(|app| pet = app.pet.as_ref().map_or(null_mut(), |p| p.hwnd));
    if under == pet || menu::contains(under) || popup::contains(under) {
        return;
    }
    menu::close();
    popup::close();
}

/// The full rectangle of the monitor a window is on.
fn monitor_of(hwnd: HWND) -> Rect {
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromWindow,
    };
    let mut mi: MONITORINFO = unsafe { std::mem::zeroed() };
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    unsafe { GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY), &mut mi) };
    let m = mi.rcMonitor;
    Rect {
        left: m.left,
        top: m.top,
        right: m.right,
        bottom: m.bottom,
    }
}

/// Reads a NUL-terminated UTF-16 string.
unsafe fn wstr(p: *const u16) -> String {
    let mut n = 0;
    while unsafe { *p.add(n) } != 0 && n < 256 {
        n += 1;
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n) })
}

/// The right-click menu (own window in the system theme, see menu.rs).
fn show_menu(controller: HWND) {
    let mut items = None;
    let mut scale = 1.0;
    with_app(|app| {
        let left_ok = app.layout.as_ref().is_none_or(|l| l.centered);
        // on a vertical taskbar "left/right of the icons" is above/below them
        let vertical = app.layout.as_ref().is_some_and(|l| !l.edge.horizontal());
        let (left_key, right_key) = if vertical {
            ("settings.side.above", "settings.side.below")
        } else {
            ("settings.side.left", "settings.side.right")
        };
        let st = app.settings;
        let i = &app.i18n;
        let choice = |id, text: String, checked, enabled| menu::Item::Choice {
            id,
            text,
            checked,
            enabled,
        };
        let sub = |text: String, items: Vec<menu::Item>| menu::Item::Sub { text, items };
        items = Some(vec![
            sub(
                i.t("menu.position"),
                vec![
                    choice(ID_SIDE_LEFT, i.t(left_key), st.side == Side::Left, left_ok),
                    choice(ID_SIDE_RIGHT, i.t(right_key), st.side == Side::Right, true),
                ],
            ),
            sub(
                i.t("menu.theme"),
                vec![
                    choice(
                        ID_THEME_DEFAULT,
                        i.t("settings.theme.default"),
                        st.theme == PetTheme::Default,
                        true,
                    ),
                    choice(
                        ID_THEME_NEWYEAR,
                        i.t("settings.theme.newyear"),
                        st.theme == PetTheme::NewYear,
                        true,
                    ),
                    menu::Item::Separator,
                    choice(
                        ID_THEME_AUTO,
                        i.t("settings.theme.auto"),
                        st.theme == PetTheme::Auto,
                        true,
                    ),
                ],
            ),
            sub(
                i.t("settings.language"),
                vec![
                    choice(
                        ID_LANG_AUTO,
                        i.t("settings.language.auto"),
                        st.language == Language::Auto,
                        true,
                    ),
                    menu::Item::Separator,
                    choice(
                        ID_LANG_UK,
                        i.t("settings.language.uk"),
                        st.language == Language::Uk,
                        true,
                    ),
                    choice(
                        ID_LANG_EN,
                        i.t("settings.language.en"),
                        st.language == Language::En,
                        true,
                    ),
                ],
            ),
            menu::Item::Separator,
            choice(
                ID_AUTOSTART,
                i.t("settings.autostart"),
                settings::autostart_enabled(),
                true,
            ),
            match (&app.update.available, app.update.busy) {
                (_, true) => choice(ID_UPDATE, i.t("menu.update.checking"), false, false),
                (Some(r), _) => choice(
                    ID_UPDATE,
                    i.f("menu.update.install", &[("version", r.version.clone())]),
                    false,
                    true,
                ),
                (None, _) => choice(ID_UPDATE, i.t("menu.update.check"), false, true),
            },
            choice(ID_QUIT, i.t("menu.quit"), false, true),
        ]);
        scale = app.scale();
    });
    let Some(items) = items else { return };
    let mut pt = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut pt) };
    menu::open(items, pt.x, pt.y, scale, controller, WM_APP_MENU_CMD);
}

fn handle_menu(controller: HWND, cmd: usize) {
    match cmd {
        ID_QUIT => unsafe {
            PostMessageW(controller, WM_CLOSE, 0, 0);
        },
        ID_AUTOSTART => settings::set_autostart(!settings::autostart_enabled()),
        ID_UPDATE => with_app(|app| match app.update.available.clone() {
            Some(release) => app.install_update(release, true),
            None => app.check_updates(true),
        }),
        ID_SIDE_LEFT | ID_SIDE_RIGHT => with_app(|app| {
            let side = if cmd == ID_SIDE_LEFT {
                Side::Left
            } else {
                Side::Right
            };
            app.settings.side = side;
            app.settings.save();
            app.side = side;
            app.relocate = true;
            if let Some(pet) = app.pet.as_mut() {
                pet.surface = None;
            }
            // re-place at once with the layout we have (no wait for the next poll)
            if let Some(layout) = app.layout.take() {
                app.apply_layout(layout);
            }
        }),
        ID_THEME_DEFAULT | ID_THEME_NEWYEAR | ID_THEME_AUTO => with_app(|app| {
            app.settings.theme = match cmd {
                ID_THEME_DEFAULT => PetTheme::Default,
                ID_THEME_NEWYEAR => PetTheme::NewYear,
                _ => PetTheme::Auto,
            };
            app.settings.save();
            app.refresh_theme();
        }),
        ID_LANG_AUTO | ID_LANG_UK | ID_LANG_EN => with_app(|app| {
            app.settings.language = match cmd {
                ID_LANG_UK => Language::Uk,
                ID_LANG_EN => Language::En,
                _ => Language::Auto,
            };
            app.settings.save();
            app.i18n = Rc::new(I18n::load(app.settings.language, system_is_ukrainian));
        }),
        _ => {}
    }
}

/// Whether the Windows UI language is Ukrainian (for the Automatic language setting).
fn system_is_ukrainian() -> bool {
    const LANG_UKRAINIAN: u16 = 0x22;
    (unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3FF)
        == LANG_UKRAINIAN
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_snow_moves_every_60_ms_whatever_the_timer_does() {
        // the timer ticks every 31 or 32 ms: counted from the ticks, a step took 62 ms or more
        let (mut last, mut now, mut steps, mut fallen) = (0u64, 1_000_000u64, 0u32, 0.0f32);
        let start = now;
        while now < start + 60_000 {
            if let Some((dt, next)) = snow_step(last, now) {
                assert!(last == 0 || dt == 0.06, "a step of {dt} s");
                (last, steps, fallen) = (next, steps + 1, fallen + dt);
            }
            now += 31 + now % 2;
        }
        // a minute of snow: 1000 steps and 60 s of falling, the first step aside
        assert!((999..=1001).contains(&steps), "{steps} steps");
        assert!((fallen - 60.0).abs() < 0.1, "{fallen} s");
    }

    #[test]
    fn the_taskbar_is_read_whole_only_when_it_may_have_changed() {
        let read = Some(100_000);
        // nothing happened and the last read is fresh: no read
        assert!(!layout_read_due(false, false, 101_500, 0, read));
        assert!(!layout_read_due(false, false, 109_999, 0, read));
        // the app asks, the taskbar moved, or 10 s went by
        assert!(layout_read_due(true, false, 101_500, 0, read));
        assert!(layout_read_due(false, true, 101_500, 0, read));
        assert!(layout_read_due(false, false, 110_000, 0, read));
        // a window came to the front at 100 s: every look until 103 s reads
        assert!(layout_read_due(false, false, 101_500, 103_000, read));
        assert!(layout_read_due(false, false, 102_999, 103_000, read));
        assert!(!layout_read_due(false, false, 103_000, 103_000, read));
        // never read yet; and the clock set back an hour does not stop the reads for an hour
        assert!(layout_read_due(false, false, 1, 0, None));
        assert!(layout_read_due(false, false, 50_000, 0, Some(3_650_000)));
        assert!(!layout_read_due(
            false,
            false,
            50_000,
            3_650_000,
            Some(49_000)
        ));
    }

    #[test]
    fn a_taskbar_slid_off_its_screen_is_hidden() {
        let rect = |left, top, right, bottom| Rect {
            left,
            top,
            right,
            bottom,
        };
        let screen = rect(0, 0, 2560, 1440);
        // shown at each edge (measured 2026-12-16), and auto-hidden at the bottom (2026-12-21)
        assert!(mostly_on(rect(0, 1392, 2560, 1440), screen));
        assert!(mostly_on(rect(0, 0, 2560, 32), screen));
        assert!(mostly_on(rect(0, 0, 48, 1440), screen));
        assert!(mostly_on(rect(2512, 0, 2560, 1440), screen));
        assert!(!mostly_on(rect(0, 1438, 2560, 1486), screen));
        // hidden at the top, on the left and on the right: 2 px left on the screen
        assert!(!mostly_on(rect(0, -46, 2560, 2), screen));
        assert!(!mostly_on(rect(-46, 0, 2, 1440), screen));
        assert!(!mostly_on(rect(2558, 0, 2606, 1440), screen));
    }

    #[test]
    fn a_deadline_survives_the_clock_going_back() {
        // set 2 s ahead, as the look at the transcripts is
        assert!(!due(10_000, 9_000, 2_000));
        assert!(due(10_000, 10_000, 2_000));
        assert!(due(10_000, 10_001, 2_000));
        // the clock went back an hour: due now, not in an hour
        assert!(due(3_610_000, 10_000, 2_000));
        // never set: due at once
        assert!(due(0, 10_000, 2_000));
    }

    #[test]
    fn the_taskbar_is_asked_again_less_and_less_often() {
        let mut waits = vec![EMBED_WAIT_MS];
        for _ in 0..8 {
            waits.push(next_embed_wait(waits[waits.len() - 1]));
        }
        assert_eq!(
            waits,
            [
                1_000, 2_000, 4_000, 8_000, 16_000, 32_000, 60_000, 60_000, 60_000
            ]
        );
    }

    #[test]
    fn only_a_cargo_target_folder_makes_a_dev_build() {
        // this workspace's own `target` folder (the file itself need not exist)
        let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        assert!(dev_build(&workspace.join("target/release/clawdy.exe")));
        assert!(dev_build(&workspace.join("Target/debug/deps/clawdy.exe")));
        // installed, also for a user whose name is "target"
        for installed in [
            r"C:\Users\someone\AppData\Local\Programs\Clawdy\clawdy.exe",
            r"C:\Users\target\AppData\Local\Programs\Clawdy\clawdy.exe",
        ] {
            assert!(!dev_build(std::path::Path::new(installed)), "{installed}");
        }
    }

    #[test]
    fn the_snow_goes_on_from_where_it_stopped() {
        assert_eq!(snow_step(0, 5_000), Some((0.0, 5_000)));
        assert_eq!(snow_step(5_000, 5_059), None);
        assert_eq!(snow_step(5_000, 5_060), Some((0.06, 5_060)));
        assert_eq!(snow_step(5_000, 5_091), Some((0.06, 5_060)));
        // a minute locked: one step of 0.12 s, not a minute of falling at once
        assert_eq!(snow_step(5_000, 65_000), Some((0.12, 65_000)));
        // the clock went back
        assert_eq!(snow_step(5_000, 4_000), Some((0.0, 4_000)));
    }

    #[test]
    fn only_a_window_over_the_whole_main_monitor_hides_the_pet() {
        let screen = (2560, 1440);
        let rect = |left, top, right, bottom| Rect {
            left,
            top,
            right,
            bottom,
        };
        // a full-screen video or game on the main monitor
        assert!(covers(rect(0, 0, 2560, 1440), screen));
        // a maximized window ends at the taskbar (48 px), borders hanging over the other edges
        assert!(!covers(rect(-8, -8, 2568, 1400), screen));
        // full screen on a second monitor, to the right or to the left of the main one
        assert!(!covers(rect(2560, 0, 4480, 1080), screen));
        assert!(!covers(rect(-1920, 0, 0, 1080), screen));
        // and Windows must say "full screen" first: the desktop itself covers the monitor too
        use windows_sys::Win32::UI::Shell::{
            QUNS_ACCEPTS_NOTIFICATIONS, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_QUIET_TIME,
            QUNS_RUNNING_D3D_FULL_SCREEN,
        };
        assert!(full_screen_state(Some(QUNS_BUSY)));
        assert!(full_screen_state(Some(QUNS_RUNNING_D3D_FULL_SCREEN)));
        for seen in [
            QUNS_ACCEPTS_NOTIFICATIONS,
            QUNS_PRESENTATION_MODE,
            QUNS_QUIET_TIME,
        ] {
            assert!(!full_screen_state(Some(seen)));
        }
        assert!(!full_screen_state(None));
    }
}
