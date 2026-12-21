//! Process checks: is any Claude running, which Claude Code processes are alive.

use std::collections::HashSet;

use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// Any `claude.exe`: the CLI, Claude Code inside Claude Desktop, or Claude Desktop itself.
    pub claude_running: bool,
    /// The processes that can be a session's Claude Code (`claude_process`), not every process:
    /// Windows gives a dead process's number to the next one started, and a session whose
    /// Claude died in the middle of a tool would be kept working by a stranger for good.
    pub pids: HashSet<u32>,
    /// When it was taken (Unix ms): a session heard from after that is not judged by it.
    pub taken: u64,
}

pub fn snapshot() -> Snapshot {
    let mut snap = Snapshot {
        taken: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64),
        ..Snapshot::default()
    };
    unsafe {
        let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if h == INVALID_HANDLE_VALUE {
            return snap;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(h, &mut entry);
        while ok != 0 {
            let len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let exe = String::from_utf16_lossy(&entry.szExeFile[..len]);
            if claude_process(&exe) {
                snap.pids.insert(entry.th32ProcessID);
            }
            if exe.eq_ignore_ascii_case("claude.exe") {
                snap.claude_running = true;
            }
            ok = Process32NextW(h, &mut entry);
        }
        CloseHandle(h);
    }
    snap
}

/// A process the hook helper can name as a session's Claude Code (PROTOCOL §2 `claude_pid`):
/// `claude.exe`, or `node.exe` for an old npm release.
fn claude_process(exe: &str) -> bool {
    exe.eq_ignore_ascii_case("claude.exe") || exe.eq_ignore_ascii_case("node.exe")
}

/// Full path of a process's executable, if we may query it.
pub fn image_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        (ok != 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_claude_code_processes_keep_a_session() {
        assert!(claude_process("claude.exe"));
        assert!(claude_process("Claude.EXE"));
        assert!(claude_process("node.exe"));
        // a process that got the number of a dead Claude is not that Claude
        for other in [
            "svchost.exe",
            "claude-helper.exe",
            "nodejs.exe",
            "claude",
            "",
        ] {
            assert!(!claude_process(other), "{other}");
        }
        // this test runs in neither: its own process is not in the list
        assert!(!snapshot().pids.contains(&std::process::id()));
    }
}
