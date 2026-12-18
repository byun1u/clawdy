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

/// Starts listening; every event goes to `on_event` (on the reader thread).
pub fn serve(on_event: impl Fn(Event) + Send + 'static) -> Result<(), ServeError> {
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
            for client in listener.incoming().flatten() {
                if peer_uid(&client) != Some(me) {
                    continue; // someone else's process: never read
                }
                let _ = client.set_read_timeout(Some(READ_TIMEOUT));
                let reader = BufReader::new(client.take(MAX_CLIENT_BYTES));
                for line in reader.lines().map_while(Result::ok) {
                    if let Some(e) = Event::parse(&line) {
                        on_event(e);
                    }
                }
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

/// An installed copy (in an Applications folder), not a development build: only those merge
/// their hooks by themselves (PROTOCOL §1).
pub fn installed_copy() -> bool {
    std::env::current_exe().is_ok_and(|exe| {
        let p = exe.to_string_lossy();
        p.starts_with("/Applications/") || p.contains("/Applications/Clawdy.app/")
    })
}

/// Installed copies: add our hooks when `settings.json` has none (PROTOCOL §1). File work: call
/// it off the main thread.
pub fn ensure() {
    if !installed_copy() {
        return;
    }
    let (Some(settings), Some(helper)) = (hooks_install::default_settings_path(), helper_path())
    else {
        return;
    };
    let text = std::fs::read_to_string(&settings).unwrap_or_default();
    if text.contains(hooks_install::MARKER) {
        return;
    }
    let r = hooks_install::apply_to_file(&settings, Some(&hooks_install::hook_command(&helper)));
    log(&format!("hooks: {} -> {r:?}", settings.display()));
}

/// `--install-hooks` / `--uninstall-hooks [--settings <path>]` (development, and the uninstaller
/// later). Returns the process exit code.
pub fn command(install: bool, settings: Option<&Path>) -> i32 {
    let Some(settings) = settings
        .map(Path::to_path_buf)
        .or_else(hooks_install::default_settings_path)
    else {
        eprintln!("no home folder");
        return 1;
    };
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
    match hooks_install::apply_to_file(&settings, cmd.as_deref()) {
        Ok(changed) => {
            println!(
                "{} {}: {}",
                if install { "install" } else { "uninstall" },
                settings.display(),
                if changed { "changed" } else { "nothing to do" }
            );
            0
        }
        Err(e) => {
            eprintln!("{}: {e}", settings.display());
            1
        }
    }
}

/// Diagnostics to stderr when `CLAWDY_LOG` is set.
fn log(msg: &str) {
    if std::env::var_os("CLAWDY_LOG").is_some() {
        eprintln!("clawdy hooks: {msg}");
    }
}
