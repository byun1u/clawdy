//! User settings, stored in `%APPDATA%\Clawdy\settings.json`. Autostart lives in the registry
//! (`HKCU\...\Run\Clawdy`), which is its own source of truth.

use std::path::PathBuf;

use serde_json::{Value, json};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};

use crate::taskbar::wide;

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "Clawdy";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Language {
    Auto,
    Uk,
    En,
}

/// The pet's look. `Auto` = New Year from 15 December to 15 January, Default otherwise.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PetTheme {
    Default,
    NewYear,
    Auto,
}

impl PetTheme {
    /// Whether the New Year look is in effect today.
    pub fn is_new_year(self) -> bool {
        match self {
            PetTheme::Default => false,
            PetTheme::NewYear => true,
            PetTheme::Auto => {
                let mut t: windows_sys::Win32::Foundation::SYSTEMTIME =
                    unsafe { std::mem::zeroed() };
                unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
                (t.wMonth == 12 && t.wDay >= 15) || (t.wMonth == 1 && t.wDay <= 15)
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Settings {
    pub side: Side,
    pub language: Language,
    pub theme: PetTheme,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            side: Side::Right,
            language: Language::Auto,
            theme: PetTheme::Auto,
        }
    }
}

fn path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("Clawdy").join("settings.json"))
}

impl Settings {
    pub fn from_json(v: &Value) -> Settings {
        let mut s = Settings::default();
        if v.get("side").and_then(Value::as_str) == Some("left") {
            s.side = Side::Left;
        }
        s.language = match v.get("language").and_then(Value::as_str) {
            Some("uk") => Language::Uk,
            Some("en") => Language::En,
            _ => Language::Auto,
        };
        s.theme = match v.get("theme").and_then(Value::as_str) {
            Some("default") => PetTheme::Default,
            Some("newyear") => PetTheme::NewYear,
            _ => PetTheme::Auto,
        };
        s
    }

    pub fn to_json(self) -> Value {
        json!({
            "side": match self.side { Side::Left => "left", Side::Right => "right" },
            "language": match self.language { Language::Auto => "auto", Language::Uk => "uk", Language::En => "en" },
            "theme": match self.theme { PetTheme::Default => "default", PetTheme::NewYear => "newyear", PetTheme::Auto => "auto" },
        })
    }

    pub fn load() -> Settings {
        path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .map(|v| Settings::from_json(&v))
            .unwrap_or_default()
    }

    pub fn save(self) {
        let Some(p) = path() else { return };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(text) = serde_json::to_string_pretty(&self.to_json()) {
            // write a copy, then swap it in: a crash mid-write never leaves a cut-off file
            let tmp = p.with_extension("json.tmp");
            if std::fs::write(&tmp, text + "\n").is_ok() && std::fs::rename(&tmp, &p).is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
        }
    }
}

/// Whether Windows starts this very exe at sign-in (an entry left by a moved install does not
/// count: turning autostart on again points it here).
pub fn autostart_enabled() -> bool {
    let key = wide(RUN_KEY);
    let name = wide(RUN_VALUE);
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if rc != 0 {
        return false;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let value = String::from_utf16_lossy(&buf[..len]);
    let Ok(exe) = std::env::current_exe() else {
        return true;
    };
    value
        .trim()
        .trim_matches('"')
        .eq_ignore_ascii_case(&exe.display().to_string())
}

pub fn set_autostart(enabled: bool) {
    let key = wide(RUN_KEY);
    let name = wide(RUN_VALUE);
    unsafe {
        if enabled {
            let Ok(exe) = std::env::current_exe() else {
                return;
            };
            let command = wide(&format!("\"{}\"", exe.display()));
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                command.as_ptr().cast(),
                (command.len() * 2) as u32,
            );
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_round_trip_and_defaults() {
        let s = Settings {
            side: Side::Left,
            language: Language::Uk,
            theme: PetTheme::NewYear,
        };
        assert_eq!(Settings::from_json(&s.to_json()), s);
        assert_eq!(Settings::from_json(&json!({})), Settings::default());
        assert_eq!(
            Settings::from_json(&json!({"side": "nonsense"})).side,
            Side::Right
        );
    }
}
