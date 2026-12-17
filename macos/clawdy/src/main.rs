//! Clawdy for macOS: a pixel pet beside the notch, in the menu bar or beside the Dock that shows
//! Claude's state (docs/macos.md). Step 6: the pet in its place (settings, fallback and return), playing every state in turn
//! (real states come with the hooks, step 8).
//!
//! Run: `Clawdy [--place topbar|dock|notch] [--side left|right] [--state <name>] [--new-year]`
//!      (the place and side come from the settings; the flags override them, unsaved)
//!      `Clawdy --test-window [--state <name>] [--new-year] [--light] [--compact] [--zoom <n>]`
//!      `Clawdy --print-screen`   what the system says about each display, then exit
//!      `Clawdy --debug-layout`   outline it on every display (Ctrl+C quits)
//!      `Clawdy --version`

mod app;
mod ax;
mod demo;
mod dock;
mod l10n;
mod menubar;
mod overlay;
mod pet;
mod placement;
mod screens;
mod settings;
mod topbar;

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
            app::run(
                mtm,
                app::Overrides {
                    place: value("--place").and_then(settings::parse_place),
                    side: value("--side").and_then(settings::parse_side),
                    state: value("--state")
                        .and_then(|s| demo::STATES.iter().position(|(n, ..)| *n == s)),
                    new_year: flag("--new-year"),
                },
            );
        }
        Vec::new()
    };
    app.run();
}
