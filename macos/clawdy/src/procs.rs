//! Is Claude running, and are the sessions' processes alive (PROTOCOL §4–5.1), read on a
//! background thread every 5 s: every process's path once (`proc_listallpids` + `proc_pidpath`,
//! ~1 ms on the M1). Claude Code however it was installed (`core::procs`); Claude Desktop is an
//! app whose executable is `Claude`.

use std::collections::HashSet;

use clawdy_core::procs::{is_claude_code, is_claude_code_node};
use std::time::Duration;

/// As on Windows (PROTOCOL §4).
const EVERY: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    /// Claude Code (CLI, VS Code, Claude Desktop's Code tab) or Claude Desktop runs.
    pub claude_running: bool,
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

/// Takes a snapshot every 5 s on its own thread and hands it over.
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
