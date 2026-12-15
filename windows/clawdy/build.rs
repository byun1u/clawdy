use embed_manifest::{embed_manifest, new_manifest};

fn main() {
    // The manifest declares Windows 8+ compatibility (required for layered *child* windows,
    // which is how the pet is embedded into the taskbar) and per-monitor-v2 DPI awareness.
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_manifest(new_manifest("Clawdy")).expect("unable to embed the application manifest");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
