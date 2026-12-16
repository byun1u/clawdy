//! Clawdy for Windows: a pixel pet in the taskbar's free zone that shows Claude's state.
//!
//! Run:  `clawdy.exe [--side left|right] [--fast-reminders]`
//! Hooks: `clawdy.exe --install-hooks [--settings <path>]`, `clawdy.exe --uninstall-hooks [...]`
//! Input: left click opens the waiting list, right click opens the menu (side, autostart,
//! language, quit). `--log <file>` writes diagnostics to a file (release builds have no console).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod anim;
mod behavior;
mod bubble;
mod desktop_toasts;
mod focus;
mod gfx;
mod hooks_install;
mod i18n;
mod ipc;
mod popup;
mod procs;
mod sessions;
mod settings;
mod taskbar;

use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bubble::Bubble;
use gfx::Dib;
use i18n::I18n;
use anim::{Atlas, Bounds, PET_H, PET_W, Player, Shot};
use behavior::{Base, Brain, Reminder, World};
use sessions::{Event, OneShot, SessionState, Store};
use settings::{Language, Settings, Side};
use taskbar::{Layout, Rect, Span, wide};
use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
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
const PROCS_POLL: Duration = Duration::from_secs(3);

static CONTROLLER: AtomicUsize = AtomicUsize::new(0);

/// The visible pet window plus its drawing surface.
struct Pet {
    hwnd: HWND,
    tray: usize,
    embedded: bool,
    scale: i32,
    surface: Option<Dib>,
    /// Screen x of the zone's left edge and the taskbar's top edge.
    origin_x: i32,
    taskbar_top: i32,
    last: Option<(&'static str, usize, i32, bool)>,
}

struct App {
    settings: Settings,
    side: Side,
    pet: Option<Pet>,
    layout: Option<Layout>,
    store: Store,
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
    /// The screen is locked: everything pauses.
    paused: bool,
    /// Put the pet at its home position at the next tick (start, side change).
    relocate: bool,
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
        let ok = focus::focus_now(&focus::Target { host, claude_pid, cwd: None });
        eprintln!("focus-test: {}", if ok { "window found" } else { "no window" });
        std::process::exit(if ok { 0 } else { 1 });
    }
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
    let classes: [(&str, WNDPROC, *const u16); 4] = [
        ("ClawdyController", Some(controller_proc), null()),
        ("ClawdyPet", Some(pet_proc), IDC_HAND),
        (bubble::CLASS, Some(bubble_proc), IDC_HAND),
        (popup::CLASS, Some(popup::proc), IDC_HAND),
    ];
    let names: Vec<Vec<u16>> = classes.iter().map(|(n, _, _)| wide(n)).collect();
    for ((_, proc, cursor), name) in classes.iter().zip(&names) {
        unsafe {
            let mut wc: WNDCLASSEXW = std::mem::zeroed();
            wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
            wc.lpfnWndProc = *proc;
            wc.hInstance = hinstance;
            wc.lpszClassName = name.as_ptr();
            wc.hCursor = LoadCursorW(null_mut(), if cursor.is_null() { IDC_ARROW } else { *cursor });
            RegisterClassExW(&wc);
        }
    }

    // A hidden top-level window: owns the timers and receives broadcasts such as
    // "TaskbarCreated" (Explorer restart), which child windows never get.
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
            pet: None,
            layout: None,
            store: Store::default(),
            claude_running: procs::snapshot().claude_running,
            i18n: Rc::new(I18n::load(settings.language)),
            bubble: Bubble::new(),
            atlas: Atlas::load(),
            player: Player::new(side == Side::Left),
            brain: Brain::default(),
            last_base: None,
            last_activity: now_ms(),
            snooze_until: 0,
            bubble_text: None,
            bubble_until: 0,
            paused: false,
            relocate: true,
        })
    });

    unsafe {
        SetTimer(controller, TIMER_ANIM, ANIM_MS, None);
        // Lock / unlock notifications (the pet pauses while the screen is locked).
        windows_sys::Win32::System::RemoteDesktop::WTSRegisterSessionNotification(controller, 0);
    }
    let target = controller as usize;
    std::thread::spawn(move || layout_worker(target));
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
    if let Ok(file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        unsafe { SetStdHandle(STD_ERROR_HANDLE, file.into_raw_handle() as _) };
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

unsafe extern "system" fn on_foreground(
    _hook: windows_sys::Win32::UI::Accessibility::HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    let path = procs::image_path(pid).unwrap_or_default().to_ascii_lowercase();
    if path.contains("\\windowsapps\\claude_") {
        let controller = CONTROLLER.load(Ordering::SeqCst) as HWND;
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
                match app.store.apply(&event) {
                    Some(OneShot::Done) => app.player.request(Shot::Done),
                    Some(OneShot::Error) => {
                        app.player.request(Shot::Error);
                        let text = app.i18n.t("bubble.error");
                        app.show_bubble(text, now_ms());
                    }
                    None => {}
                }
            });
            0
        }
        WM_APP_PROCS => {
            let snap = *unsafe { Box::from_raw(lp as *mut procs::Snapshot) };
            with_app(|app| {
                if snap.claude_running && !app.claude_running {
                    app.last_activity = now_ms(); // Claude was just started: wake up
                }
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
            // Collect what the popup needs, then open it outside the APP borrow:
            // the popup's window procedure runs re-entrantly during creation.
            let mut request = None;
            with_app(|app| request = app.popup_request());
            eprintln!(
                "click: open={} just_closed={} -> {}",
                popup::is_open(),
                popup::just_closed(),
                if request.is_some() { "open list" } else { "ignore" }
            );
            if let Some((rows, x, bottom, scale, i18n)) = request {
                // Opening the list means "seen": reminders wait 15 min (PROTOCOL §5.3).
                with_app(|app| app.snooze_until = now_ms() + behavior::SNOOZE_MS);
                popup::open(rows, x, bottom, scale, i18n);
            }
            0
        }
        WM_WTSSESSION_CHANGE => {
            with_app(|app| match wp {
                WTS_SESSION_LOCK => {
                    app.paused = true;
                    if let Some(b) = app.bubble.as_mut() {
                        b.hide();
                    }
                }
                WTS_SESSION_UNLOCK => app.paused = false,
                _ => {}
            });
            0
        }
        WM_APP_DESKTOP_SEEN => {
            with_app(|app| app.store.clear_host("desktop-chat"));
            0
        }
        WM_APP_MENU => {
            show_menu(hwnd);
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
            popup::close();
            with_app(|app| {
                app.bubble = None;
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
        let scale = self.pixel_scale();
        if let Some(pet) = self.pet.as_mut() {
            pet.place(zone, layout.taskbar, scale);
        }
    }

    /// UI scale of the taskbar's monitor (1.0 at 96 DPI).
    fn scale(&self) -> f32 {
        let dpi = self.layout.map_or(96, |l| unsafe { GetDpiForWindow(l.tray as HWND) });
        if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
    }

    /// Integer upscaling for the pixel art (1 at 100 %, 2 at 150–249 %, ...).
    fn pixel_scale(&self) -> i32 {
        (self.scale().round() as i32).max(1)
    }

    fn bounds(&self) -> Option<Bounds> {
        let pet = self.pet.as_ref()?;
        let w = pet.surface.as_ref()?.w;
        let scale = pet.scale;
        let max_x = (w - PET_W * scale).max(0);
        let home = if self.side == Side::Right { max_x } else { 0 };
        Some(Bounds { min_x: 0, max_x, home, scale })
    }

    fn waiting_text(&self, count: usize) -> String {
        if count > 1 {
            self.i18n.f("bubble.waiting.many", &[("count", count.to_string())])
        } else {
            self.i18n.t("bubble.waiting.one")
        }
    }

    /// Shows a bubble for 8 s, unless Windows notifications are off (Do Not Disturb etc.).
    fn show_bubble(&mut self, text: String, now: u64) {
        if !notifications_allowed() {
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
        let world = World {
            now,
            claude_running: self.claude_running,
            working: self.store.working_count(now),
            compacting: self.store.all_compacting(now),
            wait: self.store.wait(),
            last_activity: self.last_activity.max(self.store.last_event),
            user_idle_ms: user_idle_ms(),
            snooze_until: self.snooze_until,
        };
        let (base, remind) = self.brain.decide(&world);
        if self.last_base != Some(base) {
            eprintln!("state: {base:?}");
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
                    let waited = self.i18n.duration(now.saturating_sub(oldest));
                    self.i18n.f("bubble.return", &[("duration", waited), ("count", count.to_string())])
                }
            };
            self.show_bubble(text, now);
        }

        let Some(b) = self.bounds() else { return };
        if self.relocate {
            self.player.x = b.home;
            self.relocate = false;
        }
        self.player.x = self.player.x.clamp(b.min_x, b.max_x);
        let changed = self.player.tick(now, base, &self.atlas, &b);
        let Some(pet) = self.pet.as_mut() else { return };
        if changed || pet.last.is_none() {
            pet.render(&self.atlas, &self.player);
        }

        let (tip_x, tip_y) = pet.head_screen_pos(self.player.x);
        let scale = self.scale();
        if let Some(bubble) = self.bubble.as_mut() {
            match &self.bubble_text {
                Some(text) if now < self.bubble_until && !popup::is_open() => bubble.show(text, tip_x, tip_y, scale),
                _ => bubble.hide(),
            }
        }
    }

    /// Everything needed to open the list, or None when the click should just close it.
    #[allow(clippy::type_complexity)]
    fn popup_request(&mut self) -> Option<(Vec<popup::Row>, i32, i32, f32, Rc<I18n>)> {
        if popup::is_open() || popup::just_closed() {
            return None; // the click that closed it must not reopen it
        }
        let rows = self
            .store
            .waiting()
            .into_iter()
            .map(|s| popup::Row {
                title: s.title(),
                subtitle: self.i18n.host(&s.host),
                since: s.since,
                attention: s.state == SessionState::Attention,
                error: s.error,
                target: focus::Target { host: s.host.clone(), claude_pid: s.pid, cwd: s.cwd.clone() },
            })
            .collect();
        let pet = self.pet.as_ref()?;
        let (x, _) = pet.head_screen_pos(self.player.x);
        if let Some(b) = self.bubble.as_mut() {
            b.hide();
        }
        Some((rows, x, pet.taskbar_top, self.scale(), self.i18n.clone()))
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
            scale: 1,
            surface: None,
            origin_x: 0,
            taskbar_top: 0,
            last: None,
        })
    }

    fn place(&mut self, zone: Span, taskbar: Rect, scale: i32) {
        let h = taskbar.height();
        let w = zone.width();
        if self.surface.as_ref().is_none_or(|s| s.w != w || s.h != h) {
            self.surface = Dib::new(w, h);
        }
        self.scale = scale;
        self.origin_x = zone.left;
        self.taskbar_top = taskbar.top;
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

    /// Screen point just above the pet's head (where the bubble's tail points).
    fn head_screen_pos(&self, x: i32) -> (i32, i32) {
        (self.origin_x + x + PET_W * self.scale / 2, self.taskbar_top - 2)
    }

    fn render(&mut self, atlas: &Atlas, p: &Player) {
        let key = (p.clip, p.frame, p.x, p.mirrored());
        if self.last == Some(key) {
            return; // nothing changed: no redraw
        }
        let Some(s) = self.surface.as_ref() else { return };
        let buf = s.pixels();
        buf.fill(0);
        let y = (s.h - PET_H * self.scale) / 2;
        atlas.draw(buf, s.w as usize, p.clip, p.frame, p.x, y, self.scale, p.mirrored());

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
        self.last = Some(key);
    }
}

/// Milliseconds since the last keyboard or mouse input.
fn user_idle_ms() -> u64 {
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    if unsafe { GetLastInputInfo(&mut info) } == 0 {
        return 0;
    }
    unsafe { GetTickCount() }.wrapping_sub(info.dwTime) as u64
}

/// False under Do Not Disturb / quiet hours / presentation mode / a full-screen app.
fn notifications_allowed() -> bool {
    use windows_sys::Win32::UI::Shell::{QUNS_ACCEPTS_NOTIFICATIONS, SHQueryUserNotificationState};
    let mut state = 0;
    let hr = unsafe { SHQueryUserNotificationState(&mut state) };
    hr != 0 || state == QUNS_ACCEPTS_NOTIFICATIONS
}

/// The right-click menu. Built from a snapshot of the state and shown without holding the APP
/// borrow: TrackPopupMenu runs a modal loop that keeps dispatching our timer messages.
fn show_menu(controller: HWND) {
    let mut snapshot = None;
    with_app(|app| {
        let left_ok = app.layout.is_none_or(|l| l.centered);
        snapshot = Some((app.settings, left_ok, app.i18n.clone()));
    });
    let Some((settings, left_ok, i18n)) = snapshot else { return };
    let autostart = settings::autostart_enabled();

    let item = |menu: HMENU, id: usize, text: &str, checked: bool, enabled: bool| {
        let w = wide(text);
        let mut flags = MF_STRING;
        if checked {
            flags |= MF_CHECKED;
        }
        if !enabled {
            flags |= MF_GRAYED;
        }
        unsafe { AppendMenuW(menu, flags, id, w.as_ptr()) };
    };
    let cmd = unsafe {
        let menu = CreatePopupMenu();
        let lang = CreatePopupMenu();
        let left_text = if left_ok {
            i18n.t("settings.side.left")
        } else {
            format!("{} ({})", i18n.t("settings.side.left"), i18n.t("settings.side.left_unavailable"))
        };
        item(menu, ID_SIDE_LEFT, &left_text, settings.side == Side::Left, left_ok);
        item(menu, ID_SIDE_RIGHT, &i18n.t("settings.side.right"), settings.side == Side::Right, true);
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        item(menu, ID_AUTOSTART, &i18n.t("settings.autostart"), autostart, true);
        item(lang, ID_LANG_AUTO, &i18n.t("settings.language.auto"), settings.language == Language::Auto, true);
        item(lang, ID_LANG_UK, &i18n.t("settings.language.uk"), settings.language == Language::Uk, true);
        item(lang, ID_LANG_EN, &i18n.t("settings.language.en"), settings.language == Language::En, true);
        let lang_title = wide(&i18n.t("settings.language"));
        AppendMenuW(menu, MF_POPUP, lang as usize, lang_title.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        item(menu, ID_QUIT, &i18n.t("menu.quit"), false, true);

        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(controller);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_BOTTOMALIGN | TPM_RIGHTALIGN,
            pt.x,
            pt.y,
            0,
            controller,
            null(),
        );
        PostMessageW(controller, WM_NULL, 0, 0);
        DestroyMenu(menu); // also destroys the language submenu
        cmd as usize
    };

    match cmd {
        ID_QUIT => unsafe {
            PostMessageW(controller, WM_CLOSE, 0, 0);
        },
        ID_AUTOSTART => settings::set_autostart(!autostart),
        ID_SIDE_LEFT | ID_SIDE_RIGHT => with_app(|app| {
            let side = if cmd == ID_SIDE_LEFT { Side::Left } else { Side::Right };
            app.settings.side = side;
            app.settings.save();
            app.side = side;
            app.player.mirror_all = side == Side::Left;
            app.relocate = true;
            app.layout = None; // forces re-placement on the next layout poll
            if let Some(pet) = app.pet.as_mut() {
                pet.surface = None;
            }
        }),
        ID_LANG_AUTO | ID_LANG_UK | ID_LANG_EN => with_app(|app| {
            app.settings.language = match cmd {
                ID_LANG_UK => Language::Uk,
                ID_LANG_EN => Language::En,
                _ => Language::Auto,
            };
            app.settings.save();
            app.i18n = Rc::new(I18n::load(app.settings.language));
        }),
        _ => {}
    }
}
