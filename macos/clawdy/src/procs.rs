//! Is Claude running, and are the sessions' processes alive (PROTOCOL §4–5.1), read on a
//! background thread every 5 s: every process's path once (`proc_listallpids` + `proc_pidpath`,
//! ~1 ms on the M1). Claude Code is the `claude` executable or its versioned binary
//! (`~/.local/share/claude/versions/2.1.352`, process name = the version); Claude Desktop is
//! `Claude.app`.

use std::collections::HashSet;
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(5);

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
        if path.rsplit('/').next() == Some("claude")
            || path.contains("/claude/versions/")
            || path.ends_with("/Claude.app/Contents/MacOS/Claude")
        {
            snap.claude_running = true;
        }
    }
    snap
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
