//! Claude Code hook helper (docs/PROTOCOL.md §2–3).
//!
//! Claude Code runs this for every registered hook event with the event JSON on stdin.
//! It forwards one line to the running Clawdy app over a named pipe.
//! Rules: never print anything, always exit 0, finish fast, send no prompt/tool content.
#![windows_subsystem = "windows"]

use std::collections::HashMap;
use std::io::Read;
use std::ptr::{null, null_mut};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, GENERIC_WRITE, GetLastError,
    INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, OPEN_EXISTING, WriteFile};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Pipes::WaitNamedPipeW;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};

const MAX_STDIN: u64 = 1 << 20;
const PIPE_WAIT_MS: u32 = 200;
const MAX_DEPTH: usize = 16;

fn main() {
    // Any failure: exit silently with 0.
    let _ = run();
}

fn run() -> Option<()> {
    let mut input = String::new();
    std::io::stdin()
        .take(MAX_STDIN)
        .read_to_string(&mut input)
        .ok()?;
    let hook: Value = serde_json::from_str(&input).ok()?;

    let (claude_pid, host) = ancestry();
    let message = json!({
        "v": 1,
        "event": hook.get("hook_event_name").and_then(Value::as_str)?,
        "session_id": hook.get("session_id").and_then(Value::as_str)?,
        "cwd": hook.get("cwd"),
        "transcript_path": hook.get("transcript_path"),
        "notification_type": hook.get("notification_type"),
        "tool_name": hook.get("tool_name"),
        "host": host,
        "claude_pid": claude_pid,
        "term": { "wt_session": std::env::var("WT_SESSION").ok(), "tmux_pane": std::env::var("TMUX_PANE").ok() },
        "ts": SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_millis() as u64,
    });
    let mut line = serde_json::to_vec(&message).ok()?;
    line.push(b'\n');
    send(&pipe_name(), &line)
}

fn pipe_name() -> Vec<u16> {
    let user: String = std::env::var("USERNAME")
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    wide(&format!(r"\\.\pipe\clawdy-{user}"))
}

fn send(name: &[u16], data: &[u8]) -> Option<()> {
    for attempt in 0..4 {
        let h = unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE {
            match unsafe { GetLastError() } {
                ERROR_PIPE_BUSY if unsafe { WaitNamedPipeW(name.as_ptr(), PIPE_WAIT_MS) } != 0 => {
                    continue;
                }
                // The app re-creates its pipe instance right after each client: a hook that
                // lands in that gap sees "not found". Retry briefly; the app may also not run.
                ERROR_FILE_NOT_FOUND if attempt < 3 => {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                    continue;
                }
                _ => return None,
            }
        }
        let mut written = 0u32;
        unsafe {
            WriteFile(
                h,
                data.as_ptr(),
                data.len() as u32,
                &mut written,
                null_mut(),
            );
            CloseHandle(h);
        }
        return Some(());
    }
    None
}

/// Walks up the process tree: the nearest `claude.exe` that is not the Claude Desktop app
/// itself is the Claude Code process. `host` tells where that Claude Code runs.
fn ancestry() -> (Option<u32>, &'static str) {
    let tree = process_tree();
    let mut pid = unsafe { GetCurrentProcessId() };
    let mut claude_pid = None;
    let mut host = "cli";
    for _ in 0..MAX_DEPTH {
        let Some((parent, name)) = tree.get(&pid) else {
            break;
        };
        let name = name.to_ascii_lowercase();
        if name == "claude.exe" {
            let path = image_path(pid).unwrap_or_default().to_ascii_lowercase();
            if path.contains("\\windowsapps\\claude_") {
                host = "desktop-code"; // reached the Claude Desktop app
                break;
            }
            if claude_pid.is_none() {
                claude_pid = Some(pid);
                if path.contains("\\claude-data\\") || path.contains("\\claude-code\\") {
                    host = "desktop-code";
                }
            }
        } else if name == "code.exe" || name == "code - insiders.exe" {
            if claude_pid.is_some() {
                host = "vscode";
            }
            break;
        }
        if *parent == 0 || *parent == pid {
            break;
        }
        pid = *parent;
    }
    (claude_pid, host)
}

fn process_tree() -> HashMap<u32, (u32, String)> {
    let mut map = HashMap::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return map;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut entry);
        while ok != 0 {
            let len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
            map.insert(entry.th32ProcessID, (entry.th32ParentProcessID, name));
            ok = Process32NextW(snap, &mut entry);
        }
        CloseHandle(snap);
    }
    map
}

fn image_path(pid: u32) -> Option<String> {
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

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
