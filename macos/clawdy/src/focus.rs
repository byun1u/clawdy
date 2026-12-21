//! Bring a waiting session's **existing** window or tab to the front (docs/macos.md §7, CLAUDE.md:
//! never open a new one). From the session's Claude Code process: its controlling terminal
//! (`tty`), the app it runs in (the outermost `.app` among its ancestors) and the terminal pane
//! the hook saw (PROTOCOL §2 `term`).
//!
//! How, by host:
//!
//! - **tmux** (in any terminal): `tmux select-window` / `select-pane` on that pane (and
//!   `switch-client` when its session is not shown), then the client's terminal as below.
//! - **Terminal.app**: AppleScript: the tab whose `tty` is the session's → selected, its window
//!   first.
//! - **iTerm2**: AppleScript: the session whose `tty` matches → selected with its tab and window.
//! - **WezTerm**: `wezterm cli activate-pane --pane-id`.
//! - **kitty**: `kitten @ focus-window` (when its remote control is on).
//! - **VS Code and editors built on it, Ghostty, Warp, Alacritty, others**: the window whose
//!   title has the session's folder is raised (Accessibility), then the app is activated.
//! - **Claude Desktop**: the app is activated.
//!
//! AppleScript runs in `osascript` off the main thread; macOS asks the user once per target app
//! (`NSAppleEventsUsageDescription` in Info.plist).

use std::ffi::{CStr, c_int};
use std::process::Command;

use clawdy_core::procs::is_claude_code;
use clawdy_core::sessions::Term;
use objc2_application_services::AXUIElement;
use objc2_core_foundation::{CFArray, CFBoolean, CFString};

use crate::ax;

#[derive(Clone, Debug)]
pub struct Target {
    pub host: String,
    pub claude_pid: Option<u32>,
    pub cwd: Option<String>,
    pub term: Term,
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

/// The app a process runs in: the outermost `.app` of the nearest ancestor inside one (a helper
/// app inside an editor, such as `Code Helper.app`, counts as the editor), its name, and the pid
/// of that app's own process (for its windows) when found further up.
struct HostApp {
    path: String,
    name: String,
    pid: Option<i32>,
}

/// The outermost `.app` an executable lies in. None for a program outside any app, and for
/// Claude Code itself: since 2.1.353 the native installer runs it from a bundle of its own
/// (`…/claude.app/Contents/MacOS/claude`), which is not the terminal or editor a session runs
/// in. Taken for one, the session's row opened that bundle (a new Claude Code, with no
/// terminal) and its own tab stayed where it was.
fn outer_app(p: &str) -> Option<&str> {
    if is_claude_code(p) {
        return None;
    }
    p.find(".app/").map(|i| &p[..i + 4])
}

fn host_app(pid: u32) -> Option<HostApp> {
    let mut pid = pid as i32;
    let mut found: Option<HostApp> = None;
    for _ in 0..MAX_DEPTH {
        if pid <= 1 {
            break;
        }
        let p = path(pid);
        if let Some(outer) = outer_app(&p) {
            let main = p.strip_prefix(outer).is_some_and(|rest| {
                rest.strip_prefix("/Contents/MacOS/")
                    .is_some_and(|exe| !exe.contains('/'))
            });
            match &mut found {
                None => {
                    found = Some(HostApp {
                        path: outer.to_owned(),
                        name: outer
                            .rsplit('/')
                            .next()
                            .unwrap_or("")
                            .trim_end_matches(".app")
                            .to_owned(),
                        pid: main.then_some(pid),
                    });
                }
                Some(h) if h.path == outer && main => h.pid = Some(pid),
                Some(h) if h.path != outer => break,
                _ => {}
            }
            if found.as_ref().is_some_and(|h| h.pid.is_some()) {
                break;
            }
        } else if found.is_some() {
            break;
        }
        pid = ppid(pid)?;
    }
    found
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

/// Runs a program, true when it succeeded.
fn run(program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .output()
        .is_ok_and(|o| o.status.success())
}

/// A program's output, trimmed.
fn output(program: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(program).args(args).output().ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).trim().to_owned())
}

/// tmux: shows the session's pane in its window and session, and returns the pid and tty of a
/// tmux client that shows it (its terminal is brought forward next). The tmux binary is the
/// server's own executable (`TMUX` = socket,server pid,session): apps get no shell `PATH`.
fn tmux_pane(term: &Term) -> Option<(u32, String)> {
    let pane = term.tmux_pane.as_deref()?;
    let mut parts = term.tmux.as_deref()?.split(',');
    let socket = parts.next()?;
    let server: i32 = parts.next()?.parse().ok()?;
    let tmux = path(server);
    if !tmux.ends_with("/tmux") || !pane.starts_with('%') {
        return None;
    }
    let t = |args: &[&str]| {
        let mut all = vec!["-S", socket];
        all.extend_from_slice(args);
        output(&tmux, &all)
    };
    let session = t(&["display-message", "-p", "-t", pane, "#{session_id}"])?;
    let clients = t(&[
        "list-clients",
        "-F",
        "#{client_pid} #{client_tty} #{session_id}",
    ])?;
    let clients: Vec<(u32, String, String)> = clients
        .lines()
        .filter_map(|l| {
            let mut f = l.split(' ');
            Some((
                f.next()?.parse().ok()?,
                f.next()?.to_owned(),
                f.next()?.to_owned(),
            ))
        })
        .collect();
    // a client already on that session, else any client switched to it
    let (pid, tty, on) = clients
        .iter()
        .find(|c| c.2 == session)
        .or_else(|| clients.first())?
        .clone();
    if on != session {
        t(&["switch-client", "-c", &tty, "-t", pane])?;
    }
    t(&["select-window", "-t", pane])?;
    t(&["select-pane", "-t", pane])?;
    Some((pid, tty))
}

/// Raises the app's window whose title has the session's folder (Accessibility; the app is
/// activated after). Editors and most terminals name their windows after the folder.
fn raise_window(app_pid: i32, cwd: Option<&str>) -> bool {
    let Some(folder) = cwd
        .and_then(|c| c.trim_end_matches('/').rsplit('/').next())
        .filter(|f| !f.is_empty())
        .map(str::to_lowercase)
    else {
        return false;
    };
    if !ax::trusted() {
        return false;
    }
    let app = unsafe { AXUIElement::new_application(app_pid) };
    unsafe { app.set_messaging_timeout(0.5) };
    let Some(windows) = ax::attr(&app, "AXWindows") else {
        return false;
    };
    let Some(windows) = windows.downcast_ref::<CFArray>() else {
        return false;
    };
    let Some(w) = (0..windows.len())
        .filter_map(|i| ax::element(windows, i))
        .find(|w| ax::text(w, "AXTitle").is_some_and(|t| t.to_lowercase().contains(&folder)))
    else {
        return false;
    };
    let yes = CFBoolean::new(true);
    unsafe {
        w.set_attribute_value(&CFString::from_static_str("AXMain"), yes);
        w.perform_action(&CFString::from_static_str("AXRaise"));
    }
    true
}

/// Brings the terminal or editor that runs `pid` (on `tty`) forward, its tab or pane first.
fn focus_host(pid: u32, tty: Option<String>, t: &Target) -> bool {
    let Some(app) = host_app(pid) else {
        return false;
    };
    let exe = |name: &str| format!("{}/Contents/MacOS/{name}", app.path);
    let selected = match (app.name.as_str(), tty) {
        ("Terminal", Some(tty)) => terminal_tab(&tty),
        ("iTerm" | "iTerm2", Some(tty)) => iterm_session(&tty),
        ("WezTerm", _) => t
            .term
            .wezterm_pane
            .as_deref()
            .is_some_and(|p| run(&exe("wezterm"), &["cli", "activate-pane", "--pane-id", p])),
        ("kitty", _) => match (&t.term.kitty_window_id, &t.term.kitty_listen_on) {
            (Some(id), Some(to)) => run(
                &exe("kitten"),
                &[
                    "@",
                    "--to",
                    to,
                    "focus-window",
                    "--match",
                    &format!("id:{id}"),
                ],
            ),
            _ => false,
        },
        _ => false,
    };
    if !selected && let Some(p) = app.pid {
        raise_window(p, t.cwd.as_deref());
    }
    // the app comes forward (Terminal and iTerm2 did it themselves)
    selected && matches!(app.name.as_str(), "Terminal" | "iTerm" | "iTerm2") || open_app(&app.path)
}

/// Brings the session forward, on its own thread (AppleScript may wait for the user's OK).
pub fn focus(target: Target) {
    let _ = std::thread::Builder::new()
        .name("clawdy-focus".into())
        .spawn(move || {
            let done = focus_now(&target);
            if std::env::var_os("CLAWDY_LOG").is_some() {
                // not the whole target: a Claude Desktop chat's `cwd` is its title, and titles
                // are never logged (PROTOCOL §6)
                eprintln!(
                    "clawdy focus: {} (pid {:?}) -> {done}",
                    target.host, target.claude_pid
                );
            }
        });
}

/// Development (`--focus-pid`): focuses a process as if it were a waiting session.
pub fn focus_pid(pid: u32, cwd: Option<String>) -> bool {
    focus_now(&Target {
        host: "cli".into(),
        claude_pid: Some(pid),
        cwd,
        term: Term {
            tty: tty(pid),
            ..Term::default()
        },
    })
}

fn focus_now(t: &Target) -> bool {
    if t.host.starts_with("desktop") {
        return activate_bundle("com.anthropic.claudefordesktop");
    }
    // inside tmux: its pane first, then the terminal of the client that shows it
    if let Some((client, tty)) = tmux_pane(&t.term) {
        return focus_host(client, Some(tty), t);
    }
    let Some(pid) = t.claude_pid else {
        return false;
    };
    focus_host(pid, tty(pid), t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_codes_own_bundle_is_not_the_host_app() {
        // the native installer since 2.1.353
        let code = "/Users/me/.local/share/claude/versions/bundles/2.1.354@b8af.fb97/claude.app/Contents/MacOS/claude";
        assert_eq!(outer_app(code), None);
        assert_eq!(outer_app("/Users/me/.local/bin/claude"), None);
        assert_eq!(outer_app("/bin/zsh"), None);
        // a terminal, and a helper app nested in an editor: the editor
        assert_eq!(
            outer_app("/System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal"),
            Some("/System/Applications/Utilities/Terminal.app")
        );
        let helper = "/Applications/Visual Studio Code.app/Contents/Frameworks/Code Helper (Plugin).app/Contents/MacOS/Code Helper (Plugin)";
        assert_eq!(
            outer_app(helper),
            Some("/Applications/Visual Studio Code.app")
        );
    }
}
