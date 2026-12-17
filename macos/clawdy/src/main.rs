//! Clawdy for macOS: a pixel pet beside the notch, in the menu bar or beside the Dock that shows
//! Claude's state (docs/macos.md). Step 1: the app starts as an agent app (no Dock icon, no menu)
//! and waits; the pet and the places come in the next steps.
//!
//! Run: `Clawdy [--version]`

use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};

fn main() {
    if std::env::args().any(|a| a == "--version") {
        println!("Clawdy {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    // LSUIElement in Info.plist does the same for the bundle; this covers running the bare binary.
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    app.run();
}
