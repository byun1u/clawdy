//! Clawdy for macOS: a pixel pet beside the notch, in the menu bar or beside the Dock that shows
//! Claude's state (docs/macos.md). Step 2: the pet animating in a test window, plus the
//! diagnostics flags; the places come in the next steps.
//!
//! Run: `Clawdy [--state <name>] [--new-year] [--light] [--compact] [--zoom <n>]` (test window)
//!      `Clawdy --print-screen`   what the system says about each display, then exit
//!      `Clawdy --debug-layout`   outline it on every display (Ctrl+C quits)
//!      `Clawdy --version`

mod demo;
mod overlay;
mod pet;
mod placement;
mod screens;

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
        demo::run(mtm, &args);
        Vec::new()
    };
    app.run();
}
