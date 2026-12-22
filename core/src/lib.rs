//! Clawdy's platform-free logic, shared by the Windows app (`windows/`) and the macOS app
//! (`macos/`) and their hook helpers: sprite atlases and animation (`anim`), scenes (`scenes`),
//! the pet's behaviour (`behavior`), its size in a bar and the knock rule (`fit`), the session
//! model (`sessions`), telling Claude's processes by their paths (`procs`), merging hooks into
//! Claude Code's settings (`hooks_install`), UI strings (`i18n`), reading the latest release
//! (`release`), and the name of the Windows pipe (`pipe`).
//!
//! No Win32 or AppKit here, only the standard library. Each app passes in what it reads from its
//! system (the tick's time, screen geometry, the system language). What this crate reads
//! itself: Claude Code's settings files, which it also writes (`hooks_install`), the end of
//! transcript files (`sessions`), the clock (`unix_ms`), and three environment variables: the
//! home folder (`hooks_install`), `CLAWDY_LANG` (`i18n`) and `USERNAME` (`pipe`).

pub mod anim;
pub mod behavior;
pub mod fit;
pub mod hooks_install;
pub mod i18n;
pub mod pipe;
pub mod procs;
pub mod release;
pub mod scenes;
pub mod sessions;

/// The time now, Unix ms (0 when the clock is set before 1970).
pub fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}
