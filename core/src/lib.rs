//! Clawdy's platform-free logic, shared by the Windows app (`windows/`) and the macOS app
//! (`macos/`) and their hook helpers: sprite atlases and animation (`anim`), scenes (`scenes`),
//! the pet's behaviour (`behavior`), its size in a bar and the knock rule (`fit`), the session
//! model (`sessions`), telling Claude's processes by their paths (`procs`), merging hooks into
//! Claude Code's settings (`hooks_install`), UI strings (`i18n`), and reading the latest release
//! (`release`).
//!
//! No Win32 or AppKit here, only the standard library. Each app passes in what it reads from its
//! system (the tick's time, screen geometry, the system language). What this crate reads
//! itself: Claude Code's settings files, which it also writes (`hooks_install`), the end of
//! transcript files and the clock (`sessions`), and two environment variables: the home folder
//! (`hooks_install`) and `CLAWDY_LANG` (`i18n`).

pub mod anim;
pub mod behavior;
pub mod fit;
pub mod hooks_install;
pub mod i18n;
pub mod procs;
pub mod release;
pub mod scenes;
pub mod sessions;
