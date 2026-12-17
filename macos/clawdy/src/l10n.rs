//! UI strings for macOS: `core::i18n` with the system language (Ukrainian if the first preferred
//! language is Ukrainian, else English), unless the Language setting picks one.

use clawdy_core::i18n::I18n;
use objc2_foundation::NSLocale;

pub fn system_is_ukrainian() -> bool {
    NSLocale::preferredLanguages()
        .firstObject()
        .is_some_and(|l| l.to_string().starts_with("uk"))
}

/// The strings in the Language setting (Automatic = the system's language).
pub fn load() -> I18n {
    I18n::load(crate::settings::language(), system_is_ukrainian)
}
