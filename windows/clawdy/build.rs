use embed_manifest::{embed_manifest, new_manifest};

fn main() {
    // The manifest declares Windows 8+ compatibility (required for layered *child* windows,
    // which is how the pet is embedded into the taskbar) and per-monitor-v2 DPI awareness.
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_manifest(new_manifest("Clawdy")).expect("unable to embed the application manifest");
        // File metadata (product name, version from Cargo.toml) and the icon: shown in Explorer,
        // Task Manager and the signature dialog; required for code signing.
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../shared/icons/clawdy.ico")
            .set("ProductName", "Clawdy")
            .set(
                "FileDescription",
                "Clawdy: a pixel pet on the taskbar that shows what Claude is doing",
            )
            .set("CompanyName", "Clawdy contributors")
            .set("LegalCopyright", "MIT License, Clawdy contributors")
            .set("OriginalFilename", "clawdy.exe");
        res.compile().expect("unable to embed the version resource");
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../shared/icons/clawdy.ico");
}
