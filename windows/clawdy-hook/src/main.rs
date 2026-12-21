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

use clawdy_core::procs::{is_claude_code_node, is_claude_desktop_exe, is_vscode_like_exe};
use clawdy_core::sessions::tool_key;
use serde_json::{Value, json};
use windows_sys::Wdk::System::Threading::{
    NtQueryInformationProcess, ProcessCommandLineInformation,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, GENERIC_WRITE, GetLastError, HANDLE,
    INVALID_HANDLE_VALUE, STATUS_SUCCESS, UNICODE_STRING,
};
use windows_sys::Win32::Security::{
    EqualSid, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, OPEN_EXISTING, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, WriteFile,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Pipes::{GetNamedPipeServerProcessId, WaitNamedPipeW};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};

const MAX_STDIN: u64 = 1 << 20;
/// How long a hook waits for a busy pipe, per attempt: the hook must stay well under 20 ms even
/// when the pipe is busy (four attempts at most), so a busy moment may lose one event.
const PIPE_WAIT_MS: u32 = 4;
const MAX_DEPTH: usize = 16;

/// The helper never runs longer than this, whatever blocks (PROTOCOL §3; the macOS helper has
/// the same limit).
const DEADLINE: std::time::Duration = std::time::Duration::from_millis(500);

fn main() {
    // When the hook ran: read first, before the steps that take a varying time (the process
    // list). Two hooks of one session started a few ms apart keep their order in the app.
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    // Never a crash report or an exit code other than 0, and never a hook that hangs.
    std::panic::set_hook(Box::new(|_| std::process::exit(0)));
    std::thread::spawn(|| {
        std::thread::sleep(DEADLINE);
        std::process::exit(0);
    });
    // Any failure: exit silently with 0.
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
            "wt_session": env("WT_SESSION"),
            "tmux_pane": env("TMUX_PANE"),
            "tmux": env("TMUX"),
        },
        "ts": ts,
    });
    let mut line = serde_json::to_vec(&message).ok()?;
    line.push(b'\n');
    send(&pipe_name(), &line)
}

fn pipe_name() -> Vec<u16> {
    wide(&format!(
        r"\\.\pipe\clawdy-{}",
        pipe_user(&std::env::var("USERNAME").unwrap_or_default())
    ))
}

/// The username part of the pipe name (PROTOCOL §3; the app has the same function): its ASCII
/// letters, digits, `-` and `_`, plus a hash of the whole name when anything else was dropped,
/// so users whose names are not ASCII (Cyrillic, say) never share one pipe.
fn pipe_user(name: &str) -> String {
    let kept: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if kept.chars().count() == name.chars().count() {
        return kept;
    }
    let mut hash: u32 = 0x811C_9DC5; // FNV-1a over the UTF-16 units
    for unit in name.encode_utf16() {
        for byte in unit.to_le_bytes() {
            hash = (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
        }
    }
    format!("{kept}-{hash:08x}")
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
                // the server may only identify us, not act as us
                SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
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
        // Only to Clawdy running as this user: a pipe of the same name created by someone else
        // gets nothing (PROTOCOL §3).
        if !server_is_same_user(h) {
            unsafe { CloseHandle(h) };
            return None;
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

/// The pipe's server process runs as the same user as this helper.
fn server_is_same_user(pipe: HANDLE) -> bool {
    let mut pid = 0u32;
    if unsafe { GetNamedPipeServerProcessId(pipe, &mut pid) } == 0 {
        return false;
    }
    let server = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if server.is_null() {
        return false;
    }
    let theirs = token_user(server);
    unsafe { CloseHandle(server) };
    let ours = token_user(unsafe { GetCurrentProcess() });
    match (theirs, ours) {
        (Some(a), Some(b)) => unsafe {
            let a = &*(a.as_ptr() as *const TOKEN_USER);
            let b = &*(b.as_ptr() as *const TOKEN_USER);
            EqualSid(a.User.Sid, b.User.Sid) != 0
        },
        _ => false,
    }
}

/// The TOKEN_USER of a process (8-byte aligned buffer).
fn token_user(process: HANDLE) -> Option<Vec<u64>> {
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let mut len = 0u32;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut len);
        let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), len, &mut len);
        CloseHandle(token);
        (ok != 0).then_some(buf)
    }
}

/// Walks up the process tree: the nearest `claude.exe` that is not the Claude Desktop app
/// itself is the Claude Code process, and so is a `node.exe` whose command line names the npm
/// package (an old npm release, PROTOCOL §2). `host` tells where that Claude Code runs.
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
            if is_claude_desktop_exe(&path) {
                host = "desktop-code"; // reached the Claude Desktop app
                break;
            }
            if claude_pid.is_none() {
                claude_pid = Some(pid);
                if path.contains("\\claude-data\\") || path.contains("\\claude-code\\") {
                    host = "desktop-code";
                }
            }
        } else if name == "node.exe" {
            // only Node pays for reading a command line, and only until Claude Code is found
            if claude_pid.is_none()
                && command_line(pid).is_some_and(|args| is_claude_code_node(&name, &args))
            {
                claude_pid = Some(pid);
            }
        } else if is_vscode_like_exe(&name) {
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

/// The command line of a process, whole as it was started (`ProcessCommandLineInformation`,
/// Windows 8.1 and newer: a `UNICODE_STRING`, then its text, both in our buffer). None when
/// anything fails: the process is then not taken for Claude Code.
fn command_line(pid: u32) -> Option<String> {
    let header = std::mem::size_of::<UNICODE_STRING>();
    // 8-byte aligned, with room for the longest text a UNICODE_STRING holds (64 KB): a longer
    // buffer is never needed, a shorter one would fail on a long command line
    let mut buf = vec![0u64; (header + 0x1_0000).div_ceil(8)];
    let size = buf.len() * 8;
    let status = unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut returned = 0u32;
        let status = NtQueryInformationProcess(
            h,
            ProcessCommandLineInformation,
            buf.as_mut_ptr().cast(),
            size as u32,
            &mut returned,
        );
        CloseHandle(h);
        status
    };
    if status != STATUS_SUCCESS {
        return None;
    }
    let units = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u16>(), size / 2) };
    let text = unsafe { &*buf.as_ptr().cast::<UNICODE_STRING>() };
    // the text must lie in our buffer, after the header: nothing else is ever read
    let offset = (text.Buffer as usize).checked_sub(buf.as_ptr() as usize)?;
    if offset < header || offset % 2 != 0 {
        return None;
    }
    let text = units
        .get(offset / 2..)?
        .get(..usize::from(text.Length) / 2)?;
    Some(String::from_utf16_lossy(text))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
