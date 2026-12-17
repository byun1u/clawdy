//! Clawdy for macOS: a pixel pet beside the notch, in the menu bar or beside the Dock that shows
//! Claude's state (docs/macos.md). Step 4: the pet in the top bar, playing every state in turn
//! (real states come with the hooks, step 8).
//!
//! Run: `Clawdy [--state <name>] [--new-year]`   the pet in the top bar
//!      `Clawdy --place dock [--side left|right] [--state <name>] [--new-year]`   beside the Dock
//!      `Clawdy --test-window [--state <name>] [--new-year] [--light] [--compact] [--zoom <n>]`
//!      `Clawdy --print-screen`   what the system says about each display, then exit
//!      `Clawdy --debug-layout`   outline it on every display (Ctrl+C quits)
//!      `Clawdy --version`

mod ax;
mod demo;
mod dock;
mod l10n;
mod menubar;
mod overlay;
mod pet;
mod placement;
mod screens;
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
    let _overlay = if flag("--debug-layout") {
        overlay::show(mtm)
    } else {
        let place = args
            .iter()
            .position(|a| a == "--place")
            .and_then(|i| args.get(i + 1))
            .map(String::as_str);
        if flag("--test-window") {
            demo::run(mtm, &args);
        } else if place != Some("dock") || !dock::run(mtm, &args) {
            // the top bar is the default, and where an unavailable Dock place falls back to
            topbar::run(mtm, &args);
        }
        Vec::new()
    };
    app.run();
}
