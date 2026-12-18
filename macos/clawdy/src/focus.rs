//! Bring a waiting session's **existing** window or tab to the front (docs/macos.md §7, CLAUDE.md:
//! never open a new one). From the session's Claude Code process: its controlling terminal
//! (`tty`) and the app it runs in (the first ancestor inside an `.app`).
//!
//! | Host | How |
//! |---|---|
//! | Terminal.app | AppleScript: the tab whose `tty` is the session's → selected, its window first |
//! | iTerm2 | AppleScript: the session whose `tty` matches → selected with its tab and window |
//! | VS Code | `open -a "Visual Studio Code" <cwd>` focuses the window with that folder |
//! | Claude Desktop, Ghostty, Warp, others | the app is activated (no reliable tab API) |
//!
//! AppleScript runs in `osascript` off the main thread; macOS asks the user once per target app
//! (`NSAppleEventsUsageDescription` in Info.plist).

use std::ffi::{CStr, c_int};
use std::process::Command;

#[derive(Clone, Debug)]
pub struct Target {
    pub host: String,
    pub claude_pid: Option<u32>,
    pub cwd: Option<String>,
}

const MAX_DEPTH: usize = 24;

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
    if info.e_tdev == u32::MAX || info.e_tdev == 0 {
        return None;
    }
    let name = unsafe { libc::devname(info.e_tdev as libc::dev_t, libc::S_IFCHR) };
    if name.is_null() {
        return None;
    }
    Some(format!(
        "/dev/{}",
        unsafe { CStr::from_ptr(name) }.to_str().ok()?
    ))
}

/// The first ancestor that is an app (`….app/Contents/MacOS/…`): the app's path and name.
fn host_app(pid: u32) -> Option<(String, String)> {
    let mut pid = pid as i32;
    for _ in 0..MAX_DEPTH {
        if pid <= 1 {
            return None;
        }
        let p = path(pid);
        if let Some(i) = p.find(".app/Contents/MacOS/") {
            let name = p[..i].rsplit('/').next().unwrap_or("").to_owned();
            return Some((p[..i + 4].to_owned(), name));
        }
        pid = ppid(pid)?;
    }
    None
}

fn osascript(script: &str) -> bool {
    let Ok(o) = Command::new("/usr/bin/osascript")
        .args(["-e", script])
        .output()
    else {
        return false;
    };
    if std::env::var_os("CLAWDY_LOG").is_some() && !o.status.success() {
        eprintln!(
            "clawdy focus: osascript: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        );
    }
    o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "ok"
}

/// An AppleScript string literal (a tty path has no quotes, but never trust a path).
fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn terminal_tab(tty: &str) -> bool {
    osascript(&format!(
        r#"tell application "Terminal"
  repeat with w in windows
    repeat with t in tabs of w
      if tty of t is {tty} then
        set selected of t to true
        set index of w to 1
        activate
        return "ok"
      end if
    end repeat
  end repeat
end tell"#,
        tty = quoted(tty)
    ))
}

fn iterm_session(tty: &str) -> bool {
    osascript(&format!(
        r#"tell application "iTerm2"
  repeat with w in windows
    repeat with t in tabs of w
      repeat with s in sessions of t
        if tty of s is {tty} then
          tell w to select
          tell t to select
          tell s to select
          activate
          return "ok"
        end if
      end repeat
    end repeat
  end repeat
end tell"#,
        tty = quoted(tty)
    ))
}

/// Brings an app forward through LaunchServices (`open`): works from a background app, which
/// `NSRunningApplication.activate` does not since macOS 14 (cooperative activation).
fn open_app(path: &str) -> bool {
    Command::new("/usr/bin/open")
        .arg(path)
        .status()
        .is_ok_and(|s| s.success())
}

fn activate_bundle(id: &str) -> bool {
    Command::new("/usr/bin/open")
        .args(["-b", id])
        .status()
        .is_ok_and(|s| s.success())
}

/// Brings the session forward, on its own thread (AppleScript may wait for the user's OK).
pub fn focus(target: Target) {
    let _ = std::thread::Builder::new()
        .name("clawdy-focus".into())
        .spawn(move || {
            let done = focus_now(&target);
            if std::env::var_os("CLAWDY_LOG").is_some() {
                eprintln!("clawdy focus: {target:?} -> {done}");
            }
        });
}

fn focus_now(t: &Target) -> bool {
    if t.host == "vscode"
        && let Some(cwd) = t.cwd.as_ref().filter(|c| c.starts_with('/'))
    {
        // an absolute path only: `open` would read one starting with `-` as an option
        return Command::new("/usr/bin/open")
            .args(["-a", "Visual Studio Code", cwd])
            .status()
            .is_ok_and(|s| s.success());
    }
    if t.host.starts_with("desktop") {
        return activate_bundle("com.anthropic.claudefordesktop");
    }
    let Some(pid) = t.claude_pid else {
        return false;
    };
    let Some((app_path, app)) = host_app(pid) else {
        return false;
    };
    match (app.as_str(), tty(pid)) {
        ("Terminal", Some(tty)) if terminal_tab(&tty) => true,
        ("iTerm" | "iTerm2", Some(tty)) if iterm_session(&tty) => true,
        // no tab API (or the script failed): at least the app comes forward
        _ => open_app(&app_path),
    }
}
