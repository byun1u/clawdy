//! Process checks: is any Claude running, which Claude Code processes are alive.

use std::collections::HashSet;

use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// Any `claude.exe`: the CLI, Claude Code inside Claude Desktop, or Claude Desktop itself.
    pub claude_running: bool,
    pub pids: HashSet<u32>,
}

pub fn snapshot() -> Snapshot {
    let mut snap = Snapshot::default();
    unsafe {
        let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if h == INVALID_HANDLE_VALUE {
            return snap;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(h, &mut entry);
        while ok != 0 {
            snap.pids.insert(entry.th32ProcessID);
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            if String::from_utf16_lossy(&entry.szExeFile[..len]).eq_ignore_ascii_case("claude.exe") {
                snap.claude_running = true;
            }
            ok = Process32NextW(h, &mut entry);
        }
        CloseHandle(h);
    }
    snap
}
