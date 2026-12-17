fn main() {
    // File metadata (product name, version from Cargo.toml): required for code signing.
    // Resources need the Windows resource compiler, so they are embedded only when building on
    // Windows (releases are built there by CI). `cargo check --target x86_64-pc-windows-msvc`
    // from a Mac skips them.
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() && cfg!(windows) {
        let mut res = winresource::WindowsResource::new();
        res.set("ProductName", "Clawdy")
            .set("FileDescription", "Clawdy hook helper for Claude Code")
            .set("CompanyName", "Clawdy contributors")
            .set("LegalCopyright", "MIT License, Clawdy contributors")
            .set("OriginalFilename", "clawdy-hook.exe");
        res.compile().expect("unable to embed the version resource");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
