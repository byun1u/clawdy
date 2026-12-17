//! Automatic updates from GitHub Releases (docs/PROTOCOL.md §7): the latest release is read with
//! WinHTTP, its installer is downloaded to the temp folder and checked (size, SHA-256), then run
//! silently; it stops this app, keeps the autostart choice and starts the new version.
//! Everything here blocks: call it from a worker thread.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use serde_json::Value;
use windows_sys::Win32::Networking::WinHttp::*;
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_SHA256_ALGORITHM, BCryptCloseAlgorithmProvider, BCryptHash, BCryptOpenAlgorithmProvider,
};

use crate::taskbar::wide;

pub use clawdy_core::release::Release;
use clawdy_core::release::{API_HOST, LATEST, from_json};
/// This app's version (the release tag without the `v`; CI keeps them equal).
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// Largest response read: the release JSON, or the installer.
const MAX_JSON: usize = 1 << 20;
const MAX_INSTALLER: usize = 64 << 20;

/// This platform's asset in a release.
fn installer_name(version: &str) -> String {
    format!("Clawdy-Setup-{version}.exe")
}

/// The latest release if it is newer than this app; Ok(None) when there is none (also when the
/// project has no release yet).
pub fn check() -> Result<Option<Release>, String> {
    let body = match get(API_HOST, LATEST, "application/vnd.github+json", MAX_JSON) {
        Ok(body) => body,
        Err(e) if e == "HTTP 404" => return Ok(None),
        Err(e) => return Err(e),
    };
    let v: Value = serde_json::from_slice(&body).map_err(|e| format!("release JSON: {e}"))?;
    Ok(from_json(&v, CURRENT, installer_name))
}

/// Downloads the release's installer to the temp folder and checks it.
pub fn download(r: &Release) -> Result<PathBuf, String> {
    let rest = r.url.strip_prefix("https://").ok_or("not an https URL")?;
    let (host, path) = rest.split_at(rest.find('/').ok_or("bad URL")?);
    let bytes = get(host, path, "application/octet-stream", MAX_INSTALLER)?;
    if bytes.len() as u64 != r.size {
        return Err(format!("size {} instead of {}", bytes.len(), r.size));
    }
    if sha256(&bytes) != Some(r.sha256) {
        return Err("SHA-256 does not match".into());
    }
    // a folder of its own for this download, created now (not a file someone could have put
    // in place beforehand)
    let dir = std::env::temp_dir().join(format!(
        "clawdy-update-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis())
    ));
    std::fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let file = dir.join(format!("Clawdy-Setup-{}.exe", r.version));
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&file)
        .and_then(|mut f| std::io::Write::write_all(&mut f, &bytes))
        .map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(file)
}

/// Deletes the folders of earlier downloads (`%TEMP%\clawdy-update-*`).
pub fn remove_old_downloads() {
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with("clawdy-update-")
            && entry.file_type().is_ok_and(|t| t.is_dir())
        {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Runs the installer silently: it stops this app, keeps (or not) the autostart entry, merges the
/// hooks and starts the new version (`/LAUNCH=1`).
pub fn install(installer: &Path, autostart: bool) -> Result<(), String> {
    let tasks = if autostart {
        "/MERGETASKS=autostart"
    } else {
        "/MERGETASKS=!autostart"
    };
    std::process::Command::new(installer)
        .args([
            "/VERYSILENT",
            "/SUPPRESSMSGBOXES",
            "/NORESTART",
            "/LAUNCH=1",
            tasks,
        ])
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("{}: {e}", installer.display()))
}

/// A WinHTTP handle, closed when dropped.
struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn handle(h: *mut c_void, what: &str) -> Result<Handle, String> {
    if h.is_null() {
        Err(format!("{what}: {}", std::io::Error::last_os_error()))
    } else {
        Ok(Handle(h))
    }
}

/// HTTPS GET (redirects followed, system proxy): the body if the status is 200.
fn get(host: &str, path: &str, accept: &str, limit: usize) -> Result<Vec<u8>, String> {
    let agent = wide(&format!("Clawdy/{CURRENT}"));
    let host = wide(host);
    let verb = wide("GET");
    let object = wide(path);
    let headers = wide(&format!("Accept: {accept}\r\n"));
    unsafe {
        let session = handle(
            WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                null(),
                null(),
                0,
            ),
            "WinHttpOpen",
        )?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 30_000);
        let connect = handle(
            WinHttpConnect(session.0, host.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0),
            "WinHttpConnect",
        )?;
        let request = handle(
            WinHttpOpenRequest(
                connect.0,
                verb.as_ptr(),
                object.as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE,
            ),
            "WinHttpOpenRequest",
        )?;
        WinHttpAddRequestHeaders(
            request.0,
            headers.as_ptr(),
            u32::MAX,
            WINHTTP_ADDREQ_FLAG_ADD,
        );
        if WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(request.0, null_mut()) == 0
        {
            return Err(format!("request: {}", std::io::Error::last_os_error()));
        }
        let mut status: u32 = 0;
        let mut len = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status as *mut u32).cast(),
            &mut len,
            null_mut(),
        );
        if status != 200 {
            return Err(format!("HTTP {status}"));
        }
        let mut body = Vec::new();
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let mut read = 0u32;
            if WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut read,
            ) == 0
            {
                return Err(format!("read: {}", std::io::Error::last_os_error()));
            }
            if read == 0 {
                return Ok(body);
            }
            body.extend_from_slice(&chunk[..read as usize]);
            if body.len() > limit {
                return Err("response too large".into());
            }
        }
    }
}

fn sha256(data: &[u8]) -> Option<[u8; 32]> {
    let mut alg = null_mut();
    let mut out = [0u8; 32];
    unsafe {
        if BCryptOpenAlgorithmProvider(&mut alg, BCRYPT_SHA256_ALGORITHM, null(), 0) != 0 {
            return None;
        }
        let status = BCryptHash(
            alg,
            null(),
            0,
            data.as_ptr(),
            data.len() as u32,
            out.as_mut_ptr(),
            out.len() as u32,
        );
        BCryptCloseAlgorithmProvider(alg, 0);
        (status == 0).then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_a_known_value() {
        // SHA-256 of "test"
        assert_eq!(
            sha256(b"test"),
            clawdy_core::release::hex32(
                "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"
            )
        );
    }

    /// Reaches GitHub (follows the redirect to raw.githubusercontent.com, checks size and hash):
    /// `cargo test -- --ignored download`.
    #[test]
    #[ignore]
    fn download_follows_redirects_and_checks_the_file() {
        let local = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../LICENSE")).unwrap();
        let mut r = Release {
            version: "test".into(),
            url: "https://github.com/byun1u/clawdy/raw/main/LICENSE".into(),
            size: local.len() as u64,
            sha256: sha256(&local).unwrap(),
        };
        let file = download(&r).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), local);
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
        r.sha256 = [0; 32];
        assert_eq!(download(&r), Err("SHA-256 does not match".into()));
    }

    /// Reaches GitHub: `cargo test -- --ignored update_check`.
    #[test]
    #[ignore]
    fn update_check_reaches_github() {
        assert!(check().is_ok());
    }
}
