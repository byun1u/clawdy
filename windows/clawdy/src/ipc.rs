//! Named pipe server that receives hook events (docs/PROTOCOL.md §3).

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_PIPE_CONNECTED, GetLastError, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM,
};
use windows_sys::Win32::Storage::FileSystem::{PIPE_ACCESS_INBOUND, ReadFile};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::sessions::Event;
use crate::taskbar::wide;

const MAX_MESSAGE: usize = 64 * 1024;

pub fn pipe_name() -> String {
    let user: String = std::env::var("USERNAME")
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    format!(r"\\.\pipe\clawdy-{user}")
}

/// Runs forever on its own thread; posts each parsed event to `target` as `msg` with a
/// `Box<Event>` in LPARAM. Each connected client is read on a short-lived thread, so the next
/// pipe instance exists again at once: a hook that finds no instance loses its event.
pub fn serve(target: usize, msg: u32) {
    let name = wide(&pipe_name());
    loop {
        let pipe = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_INBOUND,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                0,
                MAX_MESSAGE as u32,
                0,
                null(),
            )
        };
        if pipe == INVALID_HANDLE_VALUE {
            eprintln!("cannot create pipe: {}", std::io::Error::last_os_error());
            std::thread::sleep(std::time::Duration::from_secs(2));
            continue;
        }
        let connected = unsafe { ConnectNamedPipe(pipe, null_mut()) } != 0
            || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        if !connected {
            unsafe { CloseHandle(pipe) };
            continue;
        }
        let handle = pipe as usize; // HANDLE is not Send
        let spawned = std::thread::Builder::new()
            .name("clawdy-pipe-client".into())
            .spawn(move || handle_client(handle as HANDLE, target, msg));
        if spawned.is_err() {
            handle_client(pipe, target, msg);
        }
    }
}

fn handle_client(pipe: HANDLE, target: usize, msg: u32) {
    let data = read_all(pipe);
    unsafe {
        DisconnectNamedPipe(pipe);
        CloseHandle(pipe);
    }
    for line in String::from_utf8_lossy(&data).lines() {
        if let Some(event) = Event::parse(line) {
            let boxed = Box::into_raw(Box::new(event));
            if unsafe { PostMessageW(target as HWND, msg, 0, boxed as LPARAM) } == 0 {
                drop(unsafe { Box::from_raw(boxed) });
            }
        }
    }
}

fn read_all(pipe: HANDLE) -> Vec<u8> {
    let mut data = Vec::new();
    let mut buf = [0u8; 4096];
    while data.len() < MAX_MESSAGE {
        let mut read = 0u32;
        let ok = unsafe {
            ReadFile(
                pipe,
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut read,
                null_mut(),
            )
        };
        if ok == 0 || read == 0 {
            break;
        }
        data.extend_from_slice(&buf[..read as usize]);
    }
    data
}
