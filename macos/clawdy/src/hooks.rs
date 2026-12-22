//! Hook events (docs/PROTOCOL.md §1–3): the Unix socket the `clawdy-hook` helper writes to, and
//! merging our hooks into `~/.claude/settings.json` (`core::hooks_install`).
//!
//! The socket is `clawdy.sock` in the user's own temporary folder (mode 0700), itself 0600; only
//! clients running as this user are read (`getpeereid`). A socket that answers means another
//! Clawdy runs: this one does not start. Clients are read on a background thread, one line
//! (one event) each, at most 64 KB, with a 1 s read timeout.

use std::ffi::{CStr, c_char};
use std::io::{BufRead, BufReader, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use clawdy_core::hooks_install;
use clawdy_core::sessions::Event;

const MAX_CLIENT_BYTES: u64 = 64 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(1);

/// The app's socket (PROTOCOL §3; the helper has the same function).
pub fn socket_path() -> Option<PathBuf> {
    let mut buf = [0 as c_char; 1024];
    let n = unsafe { libc::confstr(libc::_CS_DARWIN_USER_TEMP_DIR, buf.as_mut_ptr(), buf.len()) };
    if n == 0 || n > buf.len() {
        return None;
    }
    let dir = unsafe { CStr::from_ptr(buf.as_ptr()) }.to_str().ok()?;
    Some(PathBuf::from(dir).join("clawdy.sock"))
}

#[derive(Debug)]
pub enum ServeError {
    /// Another Clawdy answers on the socket.
    AlreadyRunning,
    NoPath,
    /// Shown in the log (Debug).
    Io(#[allow(dead_code)] std::io::Error),
}

/// Clients read at once; more are dropped unread (PROTOCOL §3).
const MAX_CLIENTS: usize = 16;
static CLIENTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// One of the `MAX_CLIENTS` places, given back when the client's thread ends (or never starts).
struct Place;

impl Drop for Place {
    fn drop(&mut self) {
        CLIENTS.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Starts listening; every event goes to `on_event` (on a reader thread, one a client: a
/// client that stalls, up to `READ_TIMEOUT`, does not hold the others up).
pub fn serve(on_event: impl Fn(Event) + Send + Sync + 'static) -> Result<(), ServeError> {
    let path = socket_path().ok_or(ServeError::NoPath)?;
    if path.exists() {
        if UnixStream::connect(&path).is_ok() {
            return Err(ServeError::AlreadyRunning);
        }
        let _ = std::fs::remove_file(&path); // stale: nobody answers
    }
    let listener = UnixListener::bind(&path).map_err(ServeError::Io)?;
    OWN_SOCKET.store(true, std::sync::atomic::Ordering::Relaxed);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
        .map_err(ServeError::Io)?;
    std::thread::Builder::new()
        .name("clawdy-hooks".into())
        .spawn(move || {
            let me = unsafe { libc::getuid() };
            let on_event = std::sync::Arc::new(on_event);
            for client in listener.incoming().flatten() {
                if peer_uid(&client) != Some(me) {
                    continue; // someone else's process: never read
                }
                if CLIENTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= MAX_CLIENTS {
                    drop(Place); // too many at once: this one is not read
                    continue;
                }
                let place = Place;
                let on_event = on_event.clone();
                let _ = std::thread::Builder::new()
                    .name("clawdy-hook-client".into())
                    .spawn(move || {
                        let _place = place;
                        let _ = client.set_read_timeout(Some(READ_TIMEOUT));
                        let reader = BufReader::new(client.take(MAX_CLIENT_BYTES));
                        for line in reader.lines().map_while(Result::ok) {
                            if let Some(e) = Event::parse(&line) {
                                on_event(e);
                            }
                        }
                    });
            }
        })
        .map_err(ServeError::Io)?;
    Ok(())
}

fn peer_uid(s: &UnixStream) -> Option<u32> {
    let (mut uid, mut gid) = (0, 0);
    (unsafe { libc::getpeereid(s.as_raw_fd(), &mut uid, &mut gid) } == 0).then_some(uid)
}

/// This process made the socket (another Clawdy's must stay when a test window quits).
static OWN_SOCKET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Removes the socket file when the app quits (only one this process made).
pub fn close() {
    if !OWN_SOCKET.swap(false, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    if let Some(p) = socket_path() {
        let _ = std::fs::remove_file(p);
    }
}

/// The helper next to the app's own executable (`Clawdy.app/Contents/MacOS/clawdy-hook`).
pub fn helper_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let helper = exe.parent()?.join("clawdy-hook");
    helper.is_file().then_some(helper)
}

/// The app runs from where it cannot stay: a quarantined copy macOS moved to a random folder (App
/// Translocation: opened straight from a download; its path changes on every start), or the disk
/// image itself (a read-only volume, gone once ejected). Hooks must not point there.
pub fn not_installed() -> bool {
    std::env::current_exe()
        .is_ok_and(|e| e.to_string_lossy().contains("/AppTranslocation/") || read_only_volume(&e))
}

/// `p` is on a volume mounted read-only.
fn read_only_volume(p: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else {
        return false;
    };
    let mut fs: libc::statfs = unsafe { std::mem::zeroed() };
    unsafe { libc::statfs(c.as_ptr(), &mut fs) == 0 && fs.f_flags & libc::MNT_RDONLY as u32 != 0 }
}

/// The app was moved to the Trash (the user's, or a volume's).
fn in_trash() -> bool {
    std::env::current_exe().is_ok_and(|e| {
        let p = e.to_string_lossy();
        p.contains("/.Trash/") || p.contains("/.Trashes/")
    })
}

/// A development build. It never updates itself and keeps no hooks.
pub fn dev_build() -> bool {
    std::env::current_exe().is_ok_and(|exe| is_dev_build(&exe))
}

/// `exe` was built here and never installed: it lies under the `target` folder of a Cargo
/// workspace, or in the bundle `bundle.sh` makes next to one (`macos/build/Clawdy.app`). A
/// folder that is only named `target` (a user called so) is not one, as on Windows.
fn is_dev_build(exe: &Path) -> bool {
    let workspace = |dir: &Path| dir.join("Cargo.toml").is_file();
    exe.ancestors().skip(1).any(|dir| {
        dir.file_name().is_some_and(|name| name == "target") && dir.parent().is_some_and(workspace)
    }) || exe
        .ancestors()
        .find(|a| a.extension().is_some_and(|e| e == "app"))
        .and_then(|app| app.parent()?.parent())
        .is_some_and(workspace)
}

/// A copy users run, wherever it is (`/Applications`, `~/Applications`, another folder), not
/// a development build: those update themselves (PROTOCOL §7).
pub fn installed_copy() -> bool {
    !dev_build() && !not_installed()
}

/// `CLAUDE_CONFIG_DIR` (Claude's folder moved): from the app's environment, or the login
/// session's (`launchctl getenv`: apps started from the Dock do not get the shell's variables).
fn config_dir() -> Option<PathBuf> {
    let var = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            let out = std::process::Command::new("/bin/launchctl")
                .args(["getenv", "CLAUDE_CONFIG_DIR"])
                .output()
                .ok()?;
            let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            (!s.is_empty()).then(|| PathBuf::from(s))
        })?;
    // `~` as people write it
    match var.strip_prefix("~") {
        Ok(rest) => std::env::var_os("HOME").map(|h| PathBuf::from(h).join(rest)),
        Err(_) => Some(var),
    }
}

/// Keeps our hooks in every Claude settings file (PROTOCOL §1): `~/.claude` and a moved Claude
/// folder; points them here when the app was moved. Not from a development build (its hooks are
/// set by hand) or a copy that is `not_installed`. File work: call it off the main thread.
pub fn ensure() {
    // one at a time: at the start two threads may come here at once (the start itself and
    // "Claude was just started"), and two merges of one file would write over each other
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock();
    if dev_build() || not_installed() {
        return;
    }
    if in_trash() {
        // Deleted while it runs: its hooks go with it (they would do nothing, the command is
        // guarded, but they are ours to take away), and the app quits.
        for (settings, r) in hooks_install::apply_everywhere(config_dir().as_deref(), None) {
            log(&format!(
                "hooks: {} -> {r:?} (in the Trash)",
                settings.display()
            ));
        }
        close();
        std::process::exit(0);
    }
    let Some(helper) = helper_path() else {
        return;
    };
    for settings in hooks_install::settings_paths(config_dir().as_deref()) {
        if settings.parent().is_some_and(Path::is_dir) {
            let r = hooks_install::ensure_file(&settings, &helper);
            log(&format!("hooks: {} -> {r:?}", settings.display()));
        }
    }
}

/// `--install-hooks` / `--uninstall-hooks [--settings <path>]`: by hand (a development build,
/// and before the app is moved to the Trash: nothing else removes its hooks). Without a path:
/// every settings file the app keeps hooks in. Returns the process exit code.
pub fn command(install: bool, settings: Option<&Path>) -> i32 {
    let cmd = if install {
        match helper_path() {
            Some(h) => Some(hooks_install::hook_command(&h)),
            None => {
                eprintln!("clawdy-hook not found next to the app");
                return 1;
            }
        }
    } else {
        None
    };
    let results = match settings {
        Some(path) => vec![(
            path.to_path_buf(),
            hooks_install::apply_to_file(path, cmd.as_deref()),
        )],
        None => hooks_install::apply_everywhere(config_dir().as_deref(), cmd.as_deref()),
    };
    if results.is_empty() {
        eprintln!("no home folder");
        return 1;
    }
    for (settings, result) in &results {
        let what = if install { "install" } else { "uninstall" };
        match result {
            Ok(true) => println!("{what} {}: changed", settings.display()),
            Ok(false) => println!("{what} {}: nothing to do", settings.display()),
            Err(e) => eprintln!("{}: {e}", settings.display()),
        }
    }
    hooks_install::exit_code(&results)
}

/// Diagnostics to stderr when `CLAWDY_LOG` is set.
fn log(msg: &str) {
    if std::env::var_os("CLAWDY_LOG").is_some() {
        eprintln!("clawdy hooks: {msg}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sealed_system_volume_is_read_only_and_applications_is_not() {
        assert!(read_only_volume(Path::new("/usr/bin/true")));
        assert!(!read_only_volume(Path::new("/Applications")));
        assert!(!read_only_volume(Path::new("/no/such/file")));
    }

    #[test]
    fn only_a_cargo_workspace_makes_a_dev_build() {
        // this workspace's own `target` folder and the bundle `bundle.sh` makes beside it (the
        // files themselves need not exist)
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        assert!(is_dev_build(
            &workspace.join("target/aarch64-apple-darwin/release/Clawdy")
        ));
        assert!(is_dev_build(
            &workspace.join("build/Clawdy.app/Contents/MacOS/Clawdy")
        ));
        // installed, also for a user whose name is "target"
        for installed in [
            "/Applications/Clawdy.app/Contents/MacOS/Clawdy",
            "/Users/someone/Applications/Clawdy.app/Contents/MacOS/Clawdy",
            "/Users/target/Applications/Clawdy.app/Contents/MacOS/Clawdy",
        ] {
            assert!(!is_dev_build(Path::new(installed)), "{installed}");
        }
    }
}
