//! UI strings for macOS: `core::i18n` with the system language (Ukrainian if the first preferred
//! language is Ukrainian, else English). The Language setting comes with Settings (step 11).

use clawdy_core::i18n::{I18n, Language};
use objc2_foundation::NSLocale;

pub fn system_is_ukrainian() -> bool {
    NSLocale::preferredLanguages()
        .firstObject()
        .is_some_and(|l| l.to_string().starts_with("uk"))
}

pub fn load() -> I18n {
    I18n::load(Language::Auto, system_is_ukrainian)
}
