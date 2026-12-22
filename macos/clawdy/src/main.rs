//! Clawdy for macOS: a pixel pet in the menu bar or beside the Dock that shows
//! Claude's state (docs/macos.md): the states of the user's Claude Code sessions come from the
//! hooks (`clawdy-hook` → socket).
//!
//! Run: `Clawdy [--place topbar|dock] [--side left|right] [--state <name>] [--new-year]`
//!      (the place and side come from the settings; the flags override them, unsaved;
//!      `--demo` plays every state in turn instead of the real ones from the hooks)
//!      `Clawdy --install-hooks | --uninstall-hooks [--settings <path>]`
//!      `Clawdy --test-window [--state <name>] [--new-year] [--light] [--compact] [--zoom <n>]`
//!      `Clawdy --print-screen`   what the system says about each display, then exit
//!      `Clawdy --debug-layout`   outline it on every display (Ctrl+C quits)
//!      `Clawdy --focus-pid <pid> [--cwd <dir>]`   development: brings that process's window
//!      forward as if it were a waiting session, prints whether it did, then exit
//!      `Clawdy --version`
//!
//! Environment: `CLAWDY_LOG` (set to anything) prints diagnostics to stderr;
//!              `CLAWDY_NO_AX` (set to anything) makes the app behave as without Accessibility.
//!              `CLAWDY_FRAMES` (set to anything) prints each frame shown with its time.

mod app;
mod ax;
mod bubble;
mod demo;
mod desktop;
mod dock;
mod focus;
mod glass;
mod guide;
mod hooks;
mod l10n;
mod list;
mod menu;
mod menubar;
mod overlay;
mod pet;
mod placement;
mod procs;
mod screens;
mod settings;
mod topbar;
mod update;

use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |f: &str| args.iter().any(|a| a == f);
    if flag("--version") {
        println!("Clawdy {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    // LSUIElement in Info.plist does the same for the bundle; this covers running the bare binary.
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let settings_arg = args
        .iter()
        .position(|a| a == "--settings")
        .and_then(|i| args.get(i + 1))
        .map(std::path::PathBuf::from);
    if flag("--install-hooks") || flag("--uninstall-hooks") {
        std::process::exit(hooks::command(
            flag("--install-hooks"),
            settings_arg.as_deref(),
        ));
    }
    // development: `--focus-pid <pid> [--cwd <dir>]` brings that process's window forward
    if let Some(pid) = args
        .iter()
        .position(|a| a == "--focus-pid")
        .and_then(|i| args.get(i + 1)?.parse().ok())
    {
        let cwd = args
            .iter()
            .position(|a| a == "--cwd")
            .and_then(|i| args.get(i + 1).cloned());
        println!("{}", focus::focus_pid(pid, cwd));
        return;
    }
    if flag("--print-screen") {
        print!("{}", screens::report(mtm));
        return;
    }
    let value = |f: &str| {
        args.iter()
            .position(|a| a == f)
            .and_then(|i| args.get(i + 1))
            .map(String::as_str)
    };
    let _overlay = if flag("--debug-layout") {
        overlay::show(mtm)
    } else {
        if flag("--test-window") {
            demo::run(mtm, &args);
        } else {
            let started = app::run(
                mtm,
                app::Overrides {
                    place: value("--place").and_then(settings::parse_place),
                    side: value("--side").and_then(settings::parse_side),
                    state: value("--state")
                        .and_then(|s| demo::STATES.iter().position(|(n, ..)| *n == s)),
                    new_year: flag("--new-year"),
                    demo: flag("--demo"),
                },
            );
            if !started {
                return; // another Clawdy is running
            }
        }
        Vec::new()
    };
    app.run();
    hooks::close();
}
