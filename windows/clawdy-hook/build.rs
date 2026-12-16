fn main() {
    // File metadata (product name, version from Cargo.toml): required for code signing.
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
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
