//! Sprache der Programmtexte: Englisch, auf deutschen Systemen Deutsch.

use std::sync::atomic::{AtomicBool, Ordering};

use serde::Deserialize;

/// Ohne [`apply`] gilt Englisch.
static GERMAN: AtomicBool = AtomicBool::new(false);

/// Einstellung `language` in `config.toml`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    /// Wie das Betriebssystem, Englisch bei nicht unterstützten Sprachen.
    #[default]
    Auto,
    En,
    De,
}

impl Language {
    pub const ALL: [Self; 3] = [Self::Auto, Self::En, Self::De];

    /// Schreibweise in `config.toml`.
    pub fn code(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::En => "en",
            Self::De => "de",
        }
    }

    fn is_german(self, system: Option<&str>) -> bool {
        match self {
            Self::Auto => system
                .and_then(|locale| locale.split(['-', '_', '.']).next())
                .is_some_and(|code| code.eq_ignore_ascii_case("de")),
            Self::En => false,
            Self::De => true,
        }
    }
}

/// Stellt die Sprache für das ganze Programm um.
pub fn apply(language: Language) {
    let system = sys_locale::get_locale();
    GERMAN.store(language.is_german(system.as_deref()), Ordering::Relaxed);
}

/// Wählt den Text der eingestellten Sprache.
pub fn pick(english: &'static str, german: &'static str) -> &'static str {
    if german_active() { german } else { english }
}

#[doc(hidden)]
pub fn german_active() -> bool {
    GERMAN.load(Ordering::Relaxed)
}

/// Wie `format!`, mit dem englischen und dem deutschen Text nebeneinander:
/// `tr!("Saved: {}", "Gespeichert: {}", path)`.
#[macro_export]
macro_rules! tr {
    ($english:literal, $german:literal $(, $argument:expr)* $(,)?) => {
        if $crate::i18n::german_active() {
            format!($german $(, $argument)*)
        } else {
            format!($english $(, $argument)*)
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn german_is_used_only_on_german_systems() {
        for locale in ["de", "de-DE", "de_AT.UTF-8", "DE-CH"] {
            assert!(Language::Auto.is_german(Some(locale)), "{locale}");
        }
        for locale in ["en-US", "fr-FR", "den", "C", ""] {
            assert!(!Language::Auto.is_german(Some(locale)), "{locale}");
        }
        assert!(!Language::Auto.is_german(None));
    }

    #[test]
    fn setting_overrides_the_system() {
        assert!(!Language::En.is_german(Some("de-DE")));
        assert!(Language::De.is_german(Some("en-US")));
    }
}
