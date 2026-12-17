//! Named pipe server that receives hook events (docs/PROTOCOL.md §3).

use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_PIPE_CONNECTED, GetLastError, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM,
    LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND, ReadFile,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::sessions::Event;
use crate::taskbar::wide;

const MAX_MESSAGE: usize = 64 * 1024;
/// Clients read at once; more are disconnected unread (PROTOCOL §3).
const MAX_CLIENTS: usize = 16;
static CLIENTS: AtomicUsize = AtomicUsize::new(0);

pub fn pipe_name() -> String {
    format!(
        r"\\.\pipe\clawdy-{}",
        pipe_user(&std::env::var("USERNAME").unwrap_or_default())
    )
}

/// The username part of the pipe name (PROTOCOL §3): its ASCII letters, digits, `-` and `_`,
/// plus a hash of the whole name when anything else was dropped, so users whose names are not
/// ASCII (Cyrillic, say) never share one pipe.
pub fn pipe_user(name: &str) -> String {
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

/// Runs forever on its own thread; posts each parsed event to `target` as `msg` with a
/// `Box<Event>` in LPARAM. Each connected client is read on a short-lived thread, so the next
/// pipe instance exists again at once: a hook that finds no instance loses its event.
pub fn serve(target: usize, msg: u32) {
    let name = wide(&pipe_name());
    // only this user and SYSTEM may open the pipe
    let security = own_security();
    let attributes = security.as_ref().map(|sd| SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: 0,
    });
    if attributes.is_none() {
        eprintln!("pipe: no security descriptor; not serving");
        return;
    }
    let mut first = true;
    loop {
        // The first instance must be new: a name someone else already created is not joined.
        let first_flag = if first {
            FILE_FLAG_FIRST_PIPE_INSTANCE
        } else {
            0
        };
        let pipe = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_INBOUND | first_flag,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                0,
                MAX_MESSAGE as u32,
                0,
                attributes.as_ref().map_or(null(), |a| a as *const _),
            )
        };
        if pipe == INVALID_HANDLE_VALUE {
            eprintln!("cannot create pipe: {}", std::io::Error::last_os_error());
            std::thread::sleep(std::time::Duration::from_secs(2));
            continue;
        }
        first = false;
        let connected = unsafe { ConnectNamedPipe(pipe, null_mut()) } != 0
            || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        if !connected {
            unsafe { CloseHandle(pipe) };
            continue;
        }
        if CLIENTS.fetch_add(1, Ordering::SeqCst) >= MAX_CLIENTS {
            CLIENTS.fetch_sub(1, Ordering::SeqCst);
            unsafe {
                DisconnectNamedPipe(pipe);
                CloseHandle(pipe);
            }
            continue;
        }
        let handle = pipe as usize; // HANDLE is not Send
        let spawned = std::thread::Builder::new()
            .name("clawdy-pipe-client".into())
            .spawn(move || {
                handle_client(handle as HANDLE, target, msg);
                CLIENTS.fetch_sub(1, Ordering::SeqCst);
            });
        if spawned.is_err() {
            handle_client(pipe, target, msg);
            CLIENTS.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// A security descriptor kept for the life of the process.
struct Descriptor(PSECURITY_DESCRIPTOR);

/// Full access for the current user and SYSTEM, nobody else (the default DACL also lets other
/// local users write).
fn own_security() -> Option<Descriptor> {
    let sid = current_user_sid()?;
    let sddl = wide(&format!("D:P(A;;GA;;;{sid})(A;;GA;;;SY)"));
    let mut sd: PSECURITY_DESCRIPTOR = null_mut();
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            null_mut(),
        )
    };
    (ok != 0 && !sd.is_null()).then_some(Descriptor(sd))
}

/// The current user's SID as a string (`S-1-5-21-…`).
fn current_user_sid() -> Option<String> {
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let mut len = 0u32;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut len);
        let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), len, &mut len);
        CloseHandle(token);
        if ok == 0 {
            return None;
        }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut text: *mut u16 = null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 || text.is_null() {
            return None;
        }
        let mut n = 0;
        while *text.add(n) != 0 {
            n += 1;
        }
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
        LocalFree(text.cast());
        Some(sid)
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

#[cfg(test)]
mod tests {
    use super::pipe_user;

    #[test]
    fn ascii_names_stay_as_they_are() {
        assert_eq!(pipe_user("rovch"), "rovch");
        assert_eq!(pipe_user("John_Doe-2"), "John_Doe-2");
    }

    #[test]
    fn other_names_get_a_hash_so_they_never_collide() {
        let a = pipe_user("Руслан");
        let b = pipe_user("Олена");
        assert!(a.starts_with('-') && a.len() == 9, "{a}");
        assert_ne!(a, b);
        assert_eq!(a, pipe_user("Руслан")); // the hook computes the same name
        let mixed = pipe_user("Jan Kowalski");
        assert!(mixed.starts_with("JanKowalski-"), "{mixed}");
    }
}
