//! Claude Code hook helper (docs/PROTOCOL.md §2–3), macOS.
//!
//! Claude Code runs this for every registered hook event with the event JSON on stdin. It
//! forwards one line to the running Clawdy app over its Unix socket.
//! Rules: never print anything, always exit 0, finish fast (< 20 ms), send no prompt or tool
//! content.

use std::ffi::{CStr, c_char, c_int};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use clawdy_core::procs::{is_claude_code, is_claude_code_node};
use clawdy_core::sessions::tool_key;
use clawdy_core::unix_ms;
use serde_json::{Value, json};

/// A tool event carries the tool's whole input and answer (an image too): over 1 MiB it was cut,
/// did not parse and was lost.
const MAX_STDIN: u64 = 16 << 20;
const MAX_DEPTH: usize = 16;
/// PROTOCOL §3: give up writing after this long.
const SEND_TIMEOUT: Duration = Duration::from_millis(200);

/// Never take longer than this, whatever blocks (a connect to a busy socket, a slow process
/// table): Claude Code waits for hooks.
const DEADLINE: Duration = Duration::from_millis(500);

fn main() {
    // When the hook ran: read first, before the steps that take a varying time (the process
    // table). Two hooks of one session started a few ms apart keep their order in the app.
    let ts = unix_ms();
    // Any failure, even a panic: exit silently with 0 (the hook runs before `panic = "abort"`).
    std::panic::set_hook(Box::new(|_| std::process::exit(0)));
    std::thread::spawn(|| {
        std::thread::sleep(DEADLINE);
        std::process::exit(0);
    });
    let _ = run(ts);
}

fn run(ts: u64) -> Option<()> {
    let mut input = String::new();
    std::io::stdin()
        .take(MAX_STDIN)
        .read_to_string(&mut input)
        .ok()?;
    let hook: Value = serde_json::from_str(&input).ok()?;

    let (claude_pid, host) = ancestry();
    let env = |k: &str| std::env::var(k).ok();
    let message = json!({
        "v": 1,
        "event": hook.get("hook_event_name").and_then(Value::as_str)?,
        "session_id": hook.get("session_id").and_then(Value::as_str)?,
        "cwd": hook.get("cwd"),
        "notification_type": hook.get("notification_type"),
        // the app reads it only to notice an interrupted turn (PROTOCOL §1)
        "transcript": hook.get("transcript_path"),
        "host": host,
        "claude_pid": claude_pid,
        // set by Claude Code when the hook runs inside a subagent (PROTOCOL §2)
        "agent": hook.get("agent_id"),
        // which tool call a tool event or a permission request is about: a hash, no content
        "tool": tool_key(&hook),
        "term": {
            "tmux_pane": env("TMUX_PANE"),
            "tmux": env("TMUX"),
            "wezterm_pane": env("WEZTERM_PANE"),
            "kitty_window_id": env("KITTY_WINDOW_ID"),
            "kitty_listen_on": env("KITTY_LISTEN_ON"),
            "tty": claude_pid.and_then(tty),
        },
        "ts": ts,
    });
    let mut line = serde_json::to_vec(&message).ok()?;
    line.push(b'\n');
    let mut stream = UnixStream::connect(socket_path()?).ok()?;
    stream.set_write_timeout(Some(SEND_TIMEOUT)).ok()?;
    stream.write_all(&line).ok()
}

/// The app's socket (PROTOCOL §3; the app has the same function): `clawdy.sock` in the user's
/// own temporary folder, read from the system (a host may not pass `TMPDIR` on).
fn socket_path() -> Option<PathBuf> {
    let mut buf = [0 as c_char; 1024];
    let n = unsafe { libc::confstr(libc::_CS_DARWIN_USER_TEMP_DIR, buf.as_mut_ptr(), buf.len()) };
    if n == 0 || n > buf.len() {
        return None;
    }
    let dir = unsafe { CStr::from_ptr(buf.as_ptr()) }.to_str().ok()?;
    Some(PathBuf::from(dir).join("clawdy.sock"))
}

/// A process's BSD info (parent, name, controlling terminal).
fn bsd_info(pid: i32) -> Option<libc::proc_bsdinfo> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as c_int;
    let n = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    (n == size).then_some(info)
}

fn path(pid: i32) -> String {
    let mut buf = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf8_lossy(&buf[..n as usize]).into_owned()
}

/// Walks up the process tree: the nearest `claude` is the Claude Code process; `host` says
/// where it runs (an ancestor inside Claude.app → `desktop-code`, inside VS Code → `vscode`).
fn ancestry() -> (Option<u32>, &'static str) {
    let mut pid = unsafe { libc::getppid() };
    let mut claude_pid = None;
    let mut host = "cli";
    for _ in 0..MAX_DEPTH {
        if pid <= 1 {
            break;
        }
        let Some(parent) = ppid(pid) else {
            break;
        };
        let p = path(pid);
        if claude_pid.is_none()
            && (is_claude_code(&p)
                || p.rsplit('/').next() == Some("node")
                    && proc_args(pid).is_some_and(|a| is_claude_code_node(&p, &a)))
        {
            claude_pid = Some(pid as u32);
        }
        if in_claude_desktop(&p) {
            host = "desktop-code";
            break;
        }
        if is_vscode_like(&p) {
            host = "vscode";
            break;
        }
        pid = parent;
    }
    (claude_pid, host)
}

/// Inside Claude Desktop's app, whatever its folder is called (its executable is `Claude`).
/// Not Claude Code's own bundle (`claude.app/Contents/MacOS/claude`, the native installer since
/// 2.1.353): on a volume that ignores case, as the Mac's is, a file named `claude` answers for
/// `Claude`, so the name is read from the folder, as it is written.
fn in_claude_desktop(p: &str) -> bool {
    p.contains("/Claude.app/")
        || p.split_once(".app/Contents/").is_some_and(|(app, _)| {
            std::fs::read_dir(format!("{app}.app/Contents/MacOS")).is_ok_and(|entries| {
                entries
                    .flatten()
                    .any(|e| e.file_name().as_encoded_bytes() == b"Claude")
            })
        })
}

/// VS Code or an editor built on it (Insiders, Cursor, Windsurf, VSCodium): the same extension
/// and terminal, so the same way to focus it.
fn is_vscode_like(p: &str) -> bool {
    const APPS: [&str; 6] = [
        "/Visual Studio Code",
        "/Code Helper",
        "/Cursor.app/",
        "/Windsurf.app/",
        "/VSCodium.app/",
        "/Code - Insiders",
    ];
    APPS.iter().any(|a| p.contains(a))
}

/// A process's command line (`KERN_PROCARGS2`: argc, the executable path, then the arguments),
/// joined by spaces; readable for the user's own processes, no permission needed.
fn proc_args(pid: i32) -> Option<String> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size: libc::size_t = 0;
    let ok = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if ok != 0 || size == 0 {
        return None;
    }
    let mut buf = vec![0u8; size];
    let ok = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buf.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if ok != 0 {
        return None;
    }
    buf.truncate(size);
    let text: Vec<String> = buf
        .get(4..)?
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .take(16)
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect();
    Some(text.join(" "))
}

/// A process's parent. The short info is readable for any process (the full one is not for
/// another user's, such as the root-owned `login` between Terminal and the shell).
fn ppid(pid: i32) -> Option<i32> {
    let mut info: libc::proc_bsdshortinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdshortinfo>() as c_int;
    let n = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDT_SHORTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdshortinfo).cast(),
            size,
        )
    };
    (n == size).then_some(info.pbsi_ppid as i32)
}

/// The controlling terminal of a process, as `/dev/ttys003`.
fn tty(pid: u32) -> Option<String> {
    let info = bsd_info(pid as i32)?;
    // NODEV (all ones): no controlling terminal
    if info.e_tdev == u32::MAX || info.e_tdev == 0 {
        return None;
    }
    let name = unsafe { libc::devname(info.e_tdev as libc::dev_t, libc::S_IFCHR) };
    if name.is_null() {
        return None;
    }
    let name = unsafe { CStr::from_ptr(name) }.to_str().ok()?;
    Some(format!("/dev/{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_codes_own_bundle_is_not_claude_desktop() {
        let dir = std::env::temp_dir().join(format!("clawdy-hook-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let make = |exe: &str| {
            let exe = dir.join(exe);
            std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
            std::fs::write(&exe, "").unwrap();
            exe.to_string_lossy().into_owned()
        };
        // Claude Code as the native installer lays it out since 2.1.353: on a volume that
        // ignores case its `claude` is also found under the name `Claude`
        let code = make("versions/bundles/2.1.354@b8af/claude.app/Contents/MacOS/claude");
        assert!(!in_claude_desktop(&code));
        // Claude Desktop under another folder name, and a helper app nested in it
        let desktop = make("Apps/Claude 2.app/Contents/MacOS/Claude");
        assert!(in_claude_desktop(&desktop));
        let nested =
            "Apps/Claude 2.app/Contents/Frameworks/Claude Helper.app/Contents/MacOS/Claude Helper";
        assert!(in_claude_desktop(&make(nested)));
        // by its usual name no file is looked at
        assert!(in_claude_desktop(
            "/Applications/Claude.app/Contents/Resources/x/claude"
        ));
        // a terminal, an editor, a plain program
        assert!(!in_claude_desktop(&make(
            "Apps/Terminal.app/Contents/MacOS/Terminal"
        )));
        assert!(!in_claude_desktop("/bin/zsh"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
