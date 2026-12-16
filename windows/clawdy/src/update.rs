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

const API_HOST: &str = "api.github.com";
const LATEST: &str = "/repos/byun1u/clawdy/releases/latest";
/// Installers are only taken from this project's own releases.
const DOWNLOADS: &str = "https://github.com/byun1u/clawdy/releases/download/";
/// This app's version (the release tag without the `v`; CI keeps them equal).
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// Largest response read: the release JSON, or the installer.
const MAX_JSON: usize = 1 << 20;
const MAX_INSTALLER: usize = 64 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    url: String,
    size: u64,
    sha256: [u8; 32],
}

/// `1.2.3` or `v1.2.3`; anything else (pre-release suffixes too) is not a version.
pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let mut parts = s.trim().trim_start_matches('v').split('.');
    let mut next = || parts.next()?.parse::<u32>().ok();
    let v = (next()?, next()?, next()?);
    parts.next().is_none().then_some(v)
}

fn newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

fn hex32(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

/// The release in GitHub's JSON, if it is newer than `current` and has this platform's installer.
fn from_json(v: &Value, current: &str) -> Option<Release> {
    let tag = v.get("tag_name")?.as_str()?;
    if !newer(tag, current) || v.get("draft").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let version = tag.trim_start_matches('v').to_string();
    let name = format!("Clawdy-Setup-{version}.exe");
    let asset = v
        .get("assets")?
        .as_array()?
        .iter()
        .find(|a| a.get("name").and_then(Value::as_str) == Some(name.as_str()))?;
    let url = asset.get("browser_download_url")?.as_str()?;
    if !url.starts_with(DOWNLOADS) {
        return None; // not from this project's releases
    }
    Some(Release {
        url: url.to_string(),
        size: asset.get("size")?.as_u64()?,
        // GitHub publishes the SHA-256 of every release asset: without it, no update
        sha256: asset
            .get("digest")
            .and_then(Value::as_str)
            .and_then(|d| d.strip_prefix("sha256:"))
            .and_then(hex32)?,
        version,
    })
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
    Ok(from_json(&v, CURRENT))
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
    fn versions_compare_by_number() {
        assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("0.10.0"), Some((0, 10, 0)));
        assert_eq!(parse_version("v1.2"), None);
        assert_eq!(parse_version("v1.2.3-rc1"), None);
        assert!(newer("v0.10.0", "0.9.9"));
        assert!(!newer("v0.1.0", "0.1.0"));
        assert!(!newer("v0.0.9", "0.1.0"));
        assert!(!newer("nightly", "0.1.0"));
    }

    fn release_json(tag: &str, asset: &str) -> Value {
        serde_json::json!({
            "tag_name": tag,
            "draft": false,
            "assets": [
                {"name": "something-else.zip", "size": 1, "browser_download_url": "https://x/y"},
                {
                    "name": asset,
                    "size": 2335843,
                    "browser_download_url":
                        format!("https://github.com/byun1u/clawdy/releases/download/{tag}/{asset}"),
                    "digest": "sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"
                }
            ]
        })
    }

    #[test]
    fn a_newer_release_with_the_installer_is_offered() {
        let r = from_json(&release_json("v0.2.0", "Clawdy-Setup-0.2.0.exe"), "0.1.0").unwrap();
        assert_eq!(r.version, "0.2.0");
        assert_eq!(r.size, 2335843);
        assert!(r.url.ends_with("/v0.2.0/Clawdy-Setup-0.2.0.exe"));
        assert_eq!(r.sha256[0], 0x9f);
    }

    #[test]
    fn the_same_or_older_release_or_one_without_the_installer_is_not() {
        let same = release_json("v0.1.0", "Clawdy-Setup-0.1.0.exe");
        assert_eq!(from_json(&same, "0.1.0"), None);
        let no_installer = release_json("v0.2.0", "clawdy.zip");
        assert_eq!(from_json(&no_installer, "0.1.0"), None);
    }

    #[test]
    fn an_installer_from_elsewhere_or_without_a_hash_is_not_offered() {
        let mut v = release_json("v0.2.0", "Clawdy-Setup-0.2.0.exe");
        v["assets"][1]["browser_download_url"] =
            "https://example.com/Clawdy-Setup-0.2.0.exe".into();
        assert_eq!(from_json(&v, "0.1.0"), None);
        let mut v = release_json("v0.2.0", "Clawdy-Setup-0.2.0.exe");
        v["assets"][1].as_object_mut().unwrap().remove("digest");
        assert_eq!(from_json(&v, "0.1.0"), None);
    }

    #[test]
    fn sha256_matches_a_known_value() {
        // SHA-256 of "test"
        assert_eq!(
            sha256(b"test"),
            hex32("9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08")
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
