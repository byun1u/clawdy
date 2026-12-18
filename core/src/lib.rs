//! Clawdy's platform-free logic, shared by the Windows app (`windows/`) and the macOS app
//! (`macos/`): sprite atlases and animation, scenes, the pet's behaviour, the session model,
//! merging hooks into Claude Code's settings, UI strings, and reading the latest release. No OS calls here: each app passes
//! in what it reads from its system (time, screen geometry, the system language).

pub mod anim;
pub mod behavior;
pub mod fit;
pub mod hooks_install;
pub mod i18n;
pub mod procs;
pub mod release;
pub mod scenes;
pub mod sessions;
