//! Is Claude running, and are the sessions' processes alive (PROTOCOL §4–5.1), read on a
//! background thread every 3 s: the process numbers, and the processes' paths until a Claude is
//! found (`proc_listallpids` + `proc_pidpath`, ~1 ms on the M1 for all of them). Claude Code
//! however it was installed (`core::procs`); Claude Desktop is an app whose executable is
//! `Claude`.

use std::collections::HashSet;

use clawdy_core::procs::{is_claude_code, is_claude_code_node};
use std::time::Duration;

/// As on Windows (PROTOCOL §4).
const EVERY: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    /// Claude Code (CLI, VS Code, Claude Desktop's Code tab) or Claude Desktop runs.
    pub claude_running: bool,
    /// Every process number in use. Whether one is still a session's Claude Code is asked
    /// apart, for the sessions' own (`claude_process`).
    pub pids: HashSet<u32>,
    /// When it was taken (Unix ms): a session heard from after that is not judged by it.
    pub taken: u64,
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

pub fn snapshot() -> Snapshot {
    let taken = unix_ms();
    let n = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    let mut pids = vec![0i32; (n.max(0) as usize) + 64];
    let n = unsafe {
        libc::proc_listallpids(
            pids.as_mut_ptr().cast(),
            (pids.len() * std::mem::size_of::<i32>()) as i32,
        )
    };
    pids.truncate(n.max(0) as usize);
    let mut snap = Snapshot {
        taken,
        ..Snapshot::default()
    };
    let mut buf = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    for pid in pids {
        if pid <= 0 {
            continue;
        }
        snap.pids.insert(pid as u32);
        if snap.claude_running {
            continue;
        }
        let len = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
        if len <= 0 {
            continue;
        }
        let path = String::from_utf8_lossy(&buf[..len as usize]);
        // Claude Code however it was installed (native, npm, old npm under Node), or Claude
        // Desktop (its own executable; whatever its app folder is called)
        if is_claude_code(&path)
            || path.rsplit('/').next() == Some("node")
                && proc_args(pid).is_some_and(|a| is_claude_code_node(&path, &a))
            || path.ends_with(".app/Contents/MacOS/Claude")
        {
            snap.claude_running = true;
        }
    }
    snap
}

/// The process with this number is one the hook helper can name as a session's Claude Code
/// (PROTOCOL §2 `claude_pid`, §4): a Claude Code executable, or `node` (an old npm release).
/// A number alone is not enough: macOS gives a dead process's number to another program once
/// the numbers went round (they go up to 99999), and a session whose Claude died in the middle
/// of a tool would be kept working by a stranger for good. Asked only for the sessions' own
/// processes, when a snapshot comes: one path read each.
pub fn claude_process(pid: u32) -> bool {
    let mut buf = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let len = unsafe { libc::proc_pidpath(pid as i32, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if len <= 0 {
        return false;
    }
    can_be_claude_code(&String::from_utf8_lossy(&buf[..len as usize]))
}

fn can_be_claude_code(path: &str) -> bool {
    is_claude_code(path) || path.rsplit('/').next() == Some("node")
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

/// Takes a snapshot every 3 s (`EVERY`) on its own thread and hands it over.
pub fn watch(on_snapshot: impl Fn(Snapshot) + Send + 'static) {
    let _ = std::thread::Builder::new()
        .name("clawdy-procs".into())
        .spawn(move || {
            loop {
                on_snapshot(snapshot());
                std::thread::sleep(EVERY);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_claude_code_process_keeps_a_session() {
        assert!(can_be_claude_code(
            "/Users/me/.local/share/claude/versions/bundles/2.1.354@b8af.fb97/claude.app/Contents/MacOS/claude"
        ));
        assert!(can_be_claude_code("/opt/homebrew/bin/node"));
        // a stranger that got the number of a Claude that died
        assert!(!can_be_claude_code("/bin/zsh"));
        assert!(!can_be_claude_code(
            "/Applications/Claude.app/Contents/MacOS/Claude"
        ));
        // this test's own process is alive and is not Claude Code; a number nobody has is none
        assert!(!claude_process(std::process::id()));
        assert!(!claude_process(u32::MAX));
    }
}
