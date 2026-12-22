//! Automatic updates from GitHub Releases (docs/PROTOCOL.md §7): the latest release is read, its
//! `Clawdy-X.Y.Z-macOS.zip` is downloaded and checked (size and SHA-256 from GitHub; when this app
//! is signed with a team identity, the new one must be signed by the same team), the new
//! `Clawdy.app` replaces this one in place and is started. HTTPS through the system's `curl`
//! (system proxy and certificates, nothing to bundle). Everything here blocks: call it from a
//! worker thread.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub use clawdy_core::release::Release;
use clawdy_core::release::{API_HOST, LATEST, from_json};

/// This app's version (the release tag without the `v`; CI keeps them equal).
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const MAX_JSON: u64 = 1 << 20;
const MAX_ZIP: u64 = 64 << 20;
/// Folders of earlier updates next to the app start with this.
const WORK: &str = ".clawdy-update-";

/// This platform's asset in a release.
fn asset_name(version: &str) -> String {
    format!("Clawdy-{version}-macOS.zip")
}

/// HTTPS GET into `out` (redirects followed, https only, at most `limit` bytes).
fn get(url: &str, accept: &str, limit: u64, out: &Path) -> Result<(), String> {
    let r = Command::new("/usr/bin/curl")
        .args([
            "--silent",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
        ])
        .args(["--connect-timeout", "10", "--max-time", "120"])
        .args(["--max-filesize", &limit.to_string()])
        .args(["--user-agent", &format!("Clawdy/{CURRENT}")])
        .args(["--header", &format!("Accept: {accept}")])
        .args(["--write-out", "%{http_code}", "--output"])
        .arg(out)
        .arg(url)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    let code = String::from_utf8_lossy(&r.stdout).trim().to_string();
    match code.as_str() {
        "200" => Ok(()),
        "" | "000" => Err(format!("curl exit {:?}", r.status.code())),
        _ => Err(format!("HTTP {code}")),
    }
}

/// A fresh folder of its own (created now, not one someone could have put in place).
fn fresh_dir(parent: &Path) -> Result<PathBuf, String> {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = parent.join(format!(
        "{WORK}{}-{n}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis())
    ));
    std::fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

/// The latest release if it is newer than this app; Ok(None) when there is none (also when the
/// project has no release yet, or the release has no macOS asset yet).
pub fn check() -> Result<Option<Release>, String> {
    let dir = fresh_dir(&std::env::temp_dir())?;
    let file = dir.join("latest.json");
    let r = get(
        &format!("https://{API_HOST}{LATEST}"),
        "application/vnd.github+json",
        MAX_JSON,
        &file,
    );
    let body = std::fs::read(&file);
    let _ = std::fs::remove_dir_all(&dir);
    match r {
        Ok(()) => {}
        Err(e) if e == "HTTP 404" => return Ok(None),
        Err(e) => return Err(e),
    }
    let body = body.map_err(|e| format!("release JSON: {e}"))?;
    let v: serde_json::Value =
        serde_json::from_slice(&body).map_err(|e| format!("release JSON: {e}"))?;
    Ok(from_json(&v, CURRENT, asset_name))
}

/// This app's bundle (`…/Clawdy.app`).
fn own_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let app = exe.parent()?.parent()?.parent()?.to_path_buf();
    (app.extension()? == "app").then_some(app)
}

/// Downloads the release, checks it and puts the new app in place of this one. Returns the
/// app's path to start (`relaunch`); this app must quit then.
pub fn install(r: &Release) -> Result<PathBuf, String> {
    let app = own_bundle().ok_or("not running from an app bundle")?;
    let parent = app.parent().ok_or("no folder")?;
    // next to the app: the same volume, so the two can change places in one step (`swap`)
    let dir = fresh_dir(parent)?;
    let result = install_in(r, &app, &dir);
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    result.map(|()| app)
}

fn install_in(r: &Release, app: &Path, dir: &Path) -> Result<(), String> {
    let zip = dir.join(asset_name(&r.version));
    get(&r.url, "application/octet-stream", MAX_ZIP, &zip)?;
    // the size first (curl's limit needs a Content-Length), then the hash, read in parts
    let len = std::fs::metadata(&zip)
        .map_err(|e| format!("{}: {e}", zip.display()))?
        .len();
    if len != r.size || len > MAX_ZIP {
        return Err(format!("size {len} instead of {}", r.size));
    }
    if sha256_file(&zip)? != r.sha256 {
        return Err("SHA-256 does not match".into());
    }
    put_in_place(&zip, app, dir)
}

/// Unpacks `zip` (with `Clawdy.app` at its top) in `dir`, checks the new app's signature and
/// swaps it in for `app`.
fn put_in_place(zip: &Path, app: &Path, dir: &Path) -> Result<(), String> {
    let unpacked = dir.join("new");
    run(
        "/usr/bin/ditto",
        &[
            OsStr::new("-x"),
            OsStr::new("-k"),
            zip.as_os_str(),
            unpacked.as_os_str(),
        ],
    )?;
    let new = unpacked.join("Clawdy.app");
    if !new.join("Contents/MacOS/Clawdy").is_file() {
        return Err("no Clawdy.app in the archive".into());
    }
    check_signature(app, &new)?;
    // one atomic swap (same volume): there is always an app at `app`; the old one, still
    // running, ends up in the folder, which the next start deletes
    swap(&new, app)
}

/// Exchanges two paths in one step (`renamex_np` with `RENAME_SWAP`).
fn swap(a: &Path, b: &Path) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(|e| e.to_string());
    let (a_c, b_c) = (c(a)?, c(b)?);
    if unsafe { libc::renamex_np(a_c.as_ptr(), b_c.as_ptr(), libc::RENAME_SWAP) } == 0 {
        Ok(())
    } else {
        Err(format!(
            "swap the apps: {}",
            std::io::Error::last_os_error()
        ))
    }
}

/// A value from `codesign -dv` (it prints the details on stderr).
fn sign_info(p: &Path, key: &str) -> Option<String> {
    let out = Command::new("/usr/bin/codesign")
        .args([OsStr::new("-dv"), p.as_os_str()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .output()
        .ok()?;
    let prefix = format!("{key}=");
    String::from_utf8_lossy(&out.stderr)
        .lines()
        .find_map(|l| l.strip_prefix(prefix.as_str()).map(str::to_string))
}

/// The team identifier of a signed bundle (None when ad-hoc or self-signed).
fn team(p: &Path) -> Option<String> {
    sign_info(p, "TeamIdentifier").filter(|t| t != "not set")
}

/// The new app's signature must be valid and name this app; when this one has a team
/// identifier (Developer ID), the new one must have the same. Without one (the
/// releases are self-signed, docs/macos.md §8) the trust is the download's: from this project's releases over HTTPS, with
/// GitHub's size and SHA-256 (as for the unsigned Windows installer).
fn check_signature(current: &Path, new: &Path) -> Result<(), String> {
    if sign_info(new, "Identifier").as_deref() != Some("io.github.byun1u.clawdy") {
        return Err("not Clawdy's bundle identifier".into());
    }
    run(
        "/usr/bin/codesign",
        &[
            OsStr::new("--verify"),
            OsStr::new("--deep"),
            OsStr::new("--strict"),
            new.as_os_str(),
        ],
    )
    .map_err(|e| format!("signature: {e}"))?;
    match team(current) {
        Some(ours) if team(new).as_deref() != Some(ours.as_str()) => {
            Err(format!("not signed by team {ours}"))
        }
        _ => Ok(()),
    }
}

fn run(cmd: &str, args: &[&OsStr]) -> Result<(), String> {
    let s = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("{cmd}: {e}"))?;
    if s.success() {
        Ok(())
    } else {
        Err(format!("{cmd} exit {:?}", s.code()))
    }
}

/// Starts the app at `app` a moment after this one quits.
pub fn relaunch(app: &Path) {
    // wait until this process is gone (else `open` would only bring it forward)
    let _ = Command::new("/bin/sh")
        .args([
            "-c",
            "while /bin/kill -0 \"$1\" 2>/dev/null; do sleep 0.2; done; /usr/bin/open \"$0\"",
        ])
        .arg(app)
        .arg(std::process::id().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Deletes the folders an earlier update left next to the app (the old app among them).
pub fn remove_old_work() {
    let Some(parent) = own_bundle().and_then(|a| a.parent().map(Path::to_path_buf)) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(&parent) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(WORK)
            && entry.file_type().is_ok_and(|t| t.is_dir())
        {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// CommonCrypto's CC_SHA256_CTX (8 + 32 + 64 bytes).
#[repr(C)]
struct Sha256Ctx([u32; 26]);

unsafe extern "C" {
    // CommonCrypto, in libSystem
    fn CC_SHA256_Init(c: *mut Sha256Ctx) -> i32;
    fn CC_SHA256_Update(c: *mut Sha256Ctx, data: *const u8, len: u32) -> i32;
    fn CC_SHA256_Final(md: *mut u8, c: *mut Sha256Ctx) -> i32;
}

/// SHA-256 of a file, read 1 MB at a time.
fn sha256_file(p: &Path) -> Result<[u8; 32], String> {
    use std::io::Read;
    let mut f = std::fs::File::open(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let mut ctx = Sha256Ctx([0; 26]);
    let mut buf = vec![0u8; 1 << 20];
    unsafe { CC_SHA256_Init(&mut ctx) };
    loop {
        let n = f
            .read(&mut buf)
            .map_err(|e| format!("{}: {e}", p.display()))?;
        if n == 0 {
            break;
        }
        unsafe { CC_SHA256_Update(&mut ctx, buf.as_ptr(), n as u32) };
    }
    let mut out = [0u8; 32];
    unsafe { CC_SHA256_Final(out.as_mut_ptr(), &mut ctx) };
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_a_known_value() {
        let dir = fresh_dir(&std::env::temp_dir()).unwrap();
        let f = dir.join("t");
        std::fs::write(&f, b"test").unwrap();
        let got = sha256_file(&f).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(
            Some(got),
            clawdy_core::release::hex32(
                "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"
            )
        );
    }

    #[test]
    fn the_asset_is_the_macos_zip() {
        assert_eq!(asset_name("0.2.0"), "Clawdy-0.2.0-macOS.zip");
    }

    /// Swaps a copy of the built bundle for itself in a scratch folder (needs `./bundle.sh`
    /// first): `cargo test -- --ignored swap`.
    #[test]
    #[ignore]
    fn swap_puts_the_new_app_in_place() {
        let built = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../build/Clawdy.app"));
        assert!(built.is_dir(), "run ./bundle.sh first");
        let root = fresh_dir(&std::env::temp_dir()).unwrap();
        let app = root.join("Clawdy.app");
        let ok = |c: &mut Command| assert!(c.status().unwrap().success());
        ok(Command::new("/usr/bin/ditto").arg(built).arg(&app));
        let zip = root.join("new.zip");
        ok(Command::new("/usr/bin/ditto")
            .args(["-c", "-k", "--keepParent"])
            .arg(built)
            .arg(&zip));
        // mark the current one, to see it moved aside
        std::fs::write(app.join("Contents/old-marker"), b"").unwrap();
        let work = fresh_dir(&root).unwrap();
        put_in_place(&zip, &app, &work).unwrap();
        assert!(app.join("Contents/MacOS/Clawdy").is_file());
        assert!(!app.join("Contents/old-marker").exists());
        assert!(work.join("new/Clawdy.app/Contents/old-marker").exists());
        // a broken archive changes nothing
        std::fs::write(&zip, b"not a zip").unwrap();
        let work2 = fresh_dir(&root).unwrap();
        assert!(put_in_place(&zip, &app, &work2).is_err());
        assert!(app.join("Contents/MacOS/Clawdy").is_file());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Reaches GitHub: `cargo test -- --ignored update_check`.
    #[test]
    #[ignore]
    fn update_check_reaches_github() {
        assert!(check().is_ok());
    }

    /// Downloads a file of the repository through curl: `cargo test -- --ignored download`.
    #[test]
    #[ignore]
    fn download_follows_redirects() {
        let local = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../LICENSE")).unwrap();
        let dir = fresh_dir(&std::env::temp_dir()).unwrap();
        let out = dir.join("LICENSE");
        get(
            "https://github.com/byun1u/clawdy/raw/main/LICENSE",
            "application/octet-stream",
            MAX_ZIP,
            &out,
        )
        .unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), local);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
