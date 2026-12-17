//! Reading GitHub's latest release for the self-update (docs/PROTOCOL.md §7): which version it
//! is, whether it is newer, and this platform's asset with its size and SHA-256. The download
//! and the install are each app's own.

use serde_json::Value;

/// Assets are only taken from this project's own releases.
pub const DOWNLOADS: &str = "https://github.com/byun1u/clawdy/releases/download/";
/// The latest release in GitHub's REST API (`api.github.com`).
pub const LATEST: &str = "/repos/byun1u/clawdy/releases/latest";
pub const API_HOST: &str = "api.github.com";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub url: String,
    pub size: u64,
    pub sha256: [u8; 32],
}

/// `1.2.3` or `v1.2.3`; anything else (pre-release suffixes too) is not a version.
pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let mut parts = s.trim().trim_start_matches('v').split('.');
    let mut next = || parts.next()?.parse::<u32>().ok();
    let v = (next()?, next()?, next()?);
    parts.next().is_none().then_some(v)
}

pub fn newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

pub fn hex32(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

/// The release in GitHub's JSON, if it is newer than `current` and has the asset that
/// `asset_name` gives for its version (Windows: `Clawdy-Setup-X.Y.Z.exe`, macOS:
/// `Clawdy-X.Y.Z-macOS.zip`), from this project's releases and with a published SHA-256.
pub fn from_json(v: &Value, current: &str, asset_name: impl Fn(&str) -> String) -> Option<Release> {
    let tag = v.get("tag_name")?.as_str()?;
    if !newer(tag, current) || v.get("draft").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let version = tag.trim_start_matches('v').to_string();
    let name = asset_name(&version);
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

    fn exe(v: &str) -> String {
        format!("Clawdy-Setup-{v}.exe")
    }

    fn mac(v: &str) -> String {
        format!("Clawdy-{v}-macOS.zip")
    }

    #[test]
    fn a_newer_release_with_the_asset_is_offered() {
        let r = from_json(
            &release_json("v0.2.0", "Clawdy-Setup-0.2.0.exe"),
            "0.1.0",
            exe,
        )
        .unwrap();
        assert_eq!(r.version, "0.2.0");
        assert_eq!(r.size, 2335843);
        assert!(r.url.ends_with("/v0.2.0/Clawdy-Setup-0.2.0.exe"));
        assert_eq!(r.sha256[0], 0x9f);
        // each platform takes only its own asset
        let v = release_json("v0.2.0", "Clawdy-0.2.0-macOS.zip");
        assert!(from_json(&v, "0.1.0", mac).is_some());
        assert_eq!(from_json(&v, "0.1.0", exe), None);
    }

    #[test]
    fn the_same_or_older_release_or_one_without_the_asset_is_not() {
        let same = release_json("v0.1.0", "Clawdy-Setup-0.1.0.exe");
        assert_eq!(from_json(&same, "0.1.0", exe), None);
        let no_installer = release_json("v0.2.0", "clawdy.zip");
        assert_eq!(from_json(&no_installer, "0.1.0", exe), None);
    }

    #[test]
    fn an_asset_from_elsewhere_or_without_a_hash_is_not_offered() {
        let mut v = release_json("v0.2.0", "Clawdy-Setup-0.2.0.exe");
        v["assets"][1]["browser_download_url"] =
            "https://example.com/Clawdy-Setup-0.2.0.exe".into();
        assert_eq!(from_json(&v, "0.1.0", exe), None);
        let mut v = release_json("v0.2.0", "Clawdy-Setup-0.2.0.exe");
        v["assets"][1].as_object_mut().unwrap().remove("digest");
        assert_eq!(from_json(&v, "0.1.0", exe), None);
    }
}
