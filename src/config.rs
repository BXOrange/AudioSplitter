//! Einstellungen aus `config.toml`. Fehlende Einträge erhalten Standardwerte.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use toml::Value;

use crate::{apps, i18n::Language, tr};

/// Größter erlaubter Wert für `title_search_s`. So viel Ton bleibt doppelt im Speicher.
pub const MAX_TITLE_SEARCH_S: f64 = 10.0;

/// Woran geschnitten wird, Einstellung `split_mode`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SplitMode {
    #[default]
    Silence,
    /// Beim Wechsel des gemeldeten Titels. Stille schneidet nur, solange keiner
    /// gemeldet wird.
    Title,
}

impl SplitMode {
    /// Schreibweise in `config.toml`.
    pub fn code(self) -> &'static str {
        match self {
            Self::Silence => "silence",
            Self::Title => "title",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub language: Language,
    pub out_dir: String,
    /// Programmnamen wie `spotify.exe`. Leer heißt: alles aufnehmen.
    pub apps: BTreeSet<String>,
    pub split_mode: SplitMode,
    pub title_search_s: f64,
    pub threshold_db: f64,
    pub min_gap_s: f64,
    pub block_ms: u32,
    pub min_segment_s: f64,
    pub keep_silence_s: f64,
    pub mp3_quality: u8,
    pub embed_cover: bool,
    pub smtc_poll_ms: u64,
    pub ffmpeg_path: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            language: Language::Auto,
            out_dir: "aufnahmen".into(),
            apps: BTreeSet::new(),
            split_mode: SplitMode::Silence,
            title_search_s: 2.0,
            threshold_db: -45.0,
            min_gap_s: 2.0,
            block_ms: 50,
            min_segment_s: 10.0,
            keep_silence_s: 0.5,
            mp3_quality: 2,
            embed_cover: true,
            smtc_poll_ms: 500,
            ffmpeg_path: "ffmpeg".into(),
        }
    }
}

impl Config {
    /// Lädt die Konfiguration und liefert auch ihren Pfad. Ohne Angabe gilt
    /// `config.toml` im aktuellen Ordner, sonst die neben dem Programm. Fehlt
    /// auch diese, gelten die Standardwerte.
    pub fn locate(path: Option<&Path>) -> Result<(Self, PathBuf)> {
        if let Some(path) = path {
            return Ok((Self::load(path)?, std::path::absolute(path)?));
        }
        let mut path = std::env::current_dir()?.join("config.toml");
        if !path.exists() {
            path = std::env::current_exe()?.with_file_name("config.toml");
        }
        let config = if path.exists() {
            Self::load(&path)?
        } else {
            Self::default()
        };
        Ok((config, path))
    }

    fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).with_context(|| {
            tr!(
                "Cannot read {}",
                "{} kann nicht gelesen werden",
                path.display()
            )
        })?;
        Self::parse(&text).with_context(|| tr!("{} is invalid", "{} ist ungültig", path.display()))
    }

    /// Schreibt alle Einstellungen samt Erklärungen nach `path`.
    pub fn save(&self, path: &Path) -> Result<()> {
        std::fs::write(path, self.to_toml()).with_context(|| {
            tr!(
                "Cannot save {}",
                "{} kann nicht gespeichert werden",
                path.display()
            )
        })
    }

    fn to_toml(&self) -> String {
        // Regler liefern sonst Werte wie 0.30000000000000004.
        let number = |value: f64| Value::Float((value * 1000.0).round() / 1000.0);
        let text = |value: &str| Value::String(value.into());
        format!(
            "\
# Language of the program: \"auto\" (German on German systems, otherwise English), \"en\" or \"de\"
language = {}
# Output folder, relative to the folder of this file
out_dir = {}
# Record only these applications, e.g. [\"spotify.exe\"]. Empty = all
apps = {}
# Where to split: \"silence\" or \"title\" (when the reported title changes; silence then only splits while no title is reported)
split_mode = {}
# With \"title\": split at the quietest point within this time before and after the change (seconds)
title_search_s = {}
# Levels below this threshold count as silence (dBFS, RMS per block)
threshold_db = {}
# Minimum length of a gap that splits the recording (seconds)
min_gap_s = {}
# Block length of the level measurement (milliseconds)
block_ms = {}
# Shorter segments are discarded (seconds, not counting silence at the edges)
min_segment_s = {}
# Maximum silence kept at each edge of a segment (seconds)
keep_silence_s = {}
# LAME VBR quality: 0 = best, 9 = smallest file
mp3_quality = {}
# Embed the cover reported by the system into the MP3
embed_cover = {}
# Interval between title queries while recording (milliseconds)
smtc_poll_ms = {}
# Name in PATH or full path
ffmpeg_path = {}
",
            text(self.language.code()),
            text(&self.out_dir),
            Value::Array(self.apps.iter().map(|app| text(app)).collect()),
            text(self.split_mode.code()),
            number(self.title_search_s),
            number(self.threshold_db),
            number(self.min_gap_s),
            self.block_ms,
            number(self.min_segment_s),
            number(self.keep_silence_s),
            self.mp3_quality,
            self.embed_cover,
            self.smtc_poll_ms,
            text(&self.ffmpeg_path),
        )
    }

    fn parse(text: &str) -> Result<Self> {
        let mut config: Self = toml::from_str(text)?;
        config.apps = apps::normalize_all(&config.apps);
        ensure!(
            (0.0..=MAX_TITLE_SEARCH_S).contains(&config.title_search_s),
            tr!(
                "title_search_s must be between 0 and {MAX_TITLE_SEARCH_S}",
                "title_search_s muss zwischen 0 und {MAX_TITLE_SEARCH_S} liegen"
            )
        );
        ensure!(
            config.threshold_db < 0.0,
            tr!(
                "threshold_db must be negative",
                "threshold_db muss negativ sein"
            )
        );
        ensure!(
            config.min_gap_s > 0.0,
            tr!(
                "min_gap_s must be greater than 0",
                "min_gap_s muss größer als 0 sein"
            )
        );
        ensure!(
            config.block_ms > 0,
            tr!(
                "block_ms must be greater than 0",
                "block_ms muss größer als 0 sein"
            )
        );
        ensure!(
            config.min_segment_s >= 0.0,
            tr!(
                "min_segment_s must not be negative",
                "min_segment_s darf nicht negativ sein"
            )
        );
        ensure!(
            config.keep_silence_s >= 0.0,
            tr!(
                "keep_silence_s must not be negative",
                "keep_silence_s darf nicht negativ sein"
            )
        );
        ensure!(
            config.mp3_quality <= 9,
            tr!(
                "mp3_quality must be between 0 and 9",
                "mp3_quality muss zwischen 0 und 9 liegen"
            )
        );
        ensure!(
            config.smtc_poll_ms > 0,
            tr!(
                "smtc_poll_ms must be greater than 0",
                "smtc_poll_ms muss größer als 0 sein"
            )
        );
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_config_matches_defaults() {
        let config = Config::parse(include_str!("../config.toml")).unwrap();
        assert_eq!(config, Config::default());
    }

    #[test]
    fn saved_config_keeps_comments_and_values() {
        let shipped = include_str!("../config.toml").replace("\r\n", "\n");
        assert_eq!(Config::default().to_toml(), shipped);

        let config = Config {
            out_dir: r#"D:\Müller's "Musik""#.into(),
            apps: ["spotify.exe".into(), "vlc.exe".into()].into(),
            keep_silence_s: 0.1 + 0.2,
            language: Language::De,
            split_mode: SplitMode::Title,
            ..Config::default()
        };
        let reloaded = Config::parse(&config.to_toml()).unwrap();
        assert_eq!(reloaded.out_dir, config.out_dir);
        assert_eq!(reloaded.apps, config.apps);
        assert_eq!(reloaded.split_mode, SplitMode::Title);
        assert_eq!(reloaded.language, config.language);
        assert_eq!(reloaded.keep_silence_s, 0.3);
    }

    #[test]
    fn app_names_may_be_written_loosely() {
        let config = Config::parse(r#"apps = ["Spotify", "VLC.exe", ""]"#).unwrap();
        let expected = ["Spotify", "VLC.exe"].map(apps::normalize);
        assert_eq!(config.apps, expected.into());
    }

    #[test]
    fn missing_entries_use_defaults() {
        let config = Config::parse("min_gap_s = 1.5").unwrap();
        assert_eq!(
            config,
            Config {
                min_gap_s: 1.5,
                ..Config::default()
            }
        );
    }

    #[test]
    fn rejects_typos_and_invalid_values() {
        assert!(Config::parse("min_gap = 1.5").is_err());
        assert!(Config::parse("threshold_db = 3.0").is_err());
        assert!(Config::parse("block_ms = 0").is_err());
        assert!(Config::parse("split_mode = \"titel\"").is_err());
        assert!(Config::parse("title_search_s = -1.0").is_err());
        assert!(Config::parse("title_search_s = 60.0").is_err());
        assert!(Config::parse(r#"language = "fr""#).is_err());
    }
}
