//! UI strings from `shared/i18n/*.json`: the Language setting, or (Automatic) Ukrainian if the
//! system UI language is Ukrainian, English otherwise. `CLAWDY_LANG=uk|en` overrides (for testing).
//! Each app reads its own system language and passes it in.

use std::collections::HashMap;

/// The Language setting.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Language {
    Auto,
    Uk,
    En,
}

const EN: &str = include_str!("../../shared/i18n/en.json");
const UK: &str = include_str!("../../shared/i18n/uk.json");

pub struct I18n {
    strings: HashMap<String, String>,
}

impl I18n {
    /// `CLAWDY_LANG=uk|en` overrides the setting (for testing). `system_is_ukrainian` is asked
    /// only for `Language::Auto`.
    pub fn load(language: Language, system_is_ukrainian: impl FnOnce() -> bool) -> I18n {
        let ukrainian = match (std::env::var("CLAWDY_LANG").ok().as_deref(), language) {
            (Some("uk"), _) => true,
            (Some("en"), _) => false,
            (_, Language::Uk) => true,
            (_, Language::En) => false,
            (_, Language::Auto) => system_is_ukrainian(),
        };
        let mut strings: HashMap<String, String> = serde_json::from_str(EN).unwrap_or_default();
        if ukrainian {
            let uk: HashMap<String, String> = serde_json::from_str(UK).unwrap_or_default();
            strings.extend(uk);
        }
        I18n { strings }
    }

    pub fn t(&self, key: &str) -> String {
        self.strings
            .get(key)
            .cloned()
            .unwrap_or_else(|| key.to_owned())
    }

    /// `t` with `{name}` placeholders replaced.
    pub fn f(&self, key: &str, args: &[(&str, String)]) -> String {
        let mut s = self.t(key);
        for (name, value) in args {
            s = s.replace(&format!("{{{name}}}"), value);
        }
        s
    }

    pub fn duration(&self, ms: u64) -> String {
        let minutes = ms / 60_000;
        if minutes == 0 {
            self.t("duration.just_now")
        } else if minutes < 60 {
            self.f("duration.minutes", &[("n", minutes.to_string())])
        } else {
            self.f(
                "duration.hours",
                &[
                    ("n", (minutes / 60).to_string()),
                    ("m", (minutes % 60).to_string()),
                ],
            )
        }
    }

    pub fn host(&self, host: &str) -> String {
        self.t(&format!("host.{host}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_languages_have_the_same_keys() {
        let en: HashMap<String, String> = serde_json::from_str(EN).unwrap();
        let uk: HashMap<String, String> = serde_json::from_str(UK).unwrap();
        let mut a: Vec<_> = en.keys().collect();
        let mut b: Vec<_> = uk.keys().collect();
        a.sort();
        b.sort();
        assert_eq!(a, b);
    }

    #[test]
    fn durations() {
        let i = I18n {
            strings: serde_json::from_str(EN).unwrap(),
        };
        assert_eq!(i.duration(30_000), "just now");
        assert_eq!(i.duration(5 * 60_000), "5 min");
        assert_eq!(i.duration(75 * 60_000), "1 h 15 min");
        assert_eq!(
            i.f("bubble.waiting.many", &[("count", "3".into())]),
            "Waiting for you · 3 chats"
        );
    }
}
