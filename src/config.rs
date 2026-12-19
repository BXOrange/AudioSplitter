//! Einstellungen aus `config.toml`. Fehlende Einträge erhalten Standardwerte.

use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub threshold_db: f64,
    pub min_gap_s: f64,
    pub block_ms: u32,
    pub min_segment_s: f64,
    pub keep_silence_s: f64,
    pub mp3_quality: u8,
    pub smtc_poll_ms: u64,
    pub ffmpeg_path: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            threshold_db: -45.0,
            min_gap_s: 2.0,
            block_ms: 50,
            min_segment_s: 10.0,
            keep_silence_s: 0.5,
            mp3_quality: 2,
            smtc_poll_ms: 500,
            ffmpeg_path: "ffmpeg".into(),
        }
    }
}

impl Config {
    /// Lädt die angegebene Datei. Ohne Angabe wird `config.toml` im aktuellen
    /// Ordner verwendet, falls vorhanden, sonst die Standardwerte.
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let default_path = Path::new("config.toml");
        let path = match path {
            Some(path) => path,
            None if default_path.exists() => default_path,
            None => return Ok(Self::default()),
        };
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("{} kann nicht gelesen werden", path.display()))?;
        Self::parse(&text).with_context(|| format!("{} ist ungültig", path.display()))
    }

    fn parse(text: &str) -> Result<Self> {
        let config: Self = toml::from_str(text)?;
        ensure!(config.threshold_db < 0.0, "threshold_db muss negativ sein");
        ensure!(config.min_gap_s > 0.0, "min_gap_s muss größer als 0 sein");
        ensure!(config.block_ms > 0, "block_ms muss größer als 0 sein");
        ensure!(
            config.min_segment_s >= 0.0,
            "min_segment_s darf nicht negativ sein"
        );
        ensure!(
            config.keep_silence_s >= 0.0,
            "keep_silence_s darf nicht negativ sein"
        );
        ensure!(
            config.mp3_quality <= 9,
            "mp3_quality muss zwischen 0 und 9 liegen"
        );
        ensure!(
            config.smtc_poll_ms > 0,
            "smtc_poll_ms muss größer als 0 sein"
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
    }
}
