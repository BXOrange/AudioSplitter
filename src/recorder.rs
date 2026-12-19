//! Format und Begleitdaten der Rohaufnahme, Titelabfrage während der Aufnahme.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub use crate::platform::{LoopbackStream, local_timestamp};
use crate::{
    metadata::{MetadataSource, Timeline},
    platform::{self, TitleSource},
    tr,
};

pub const CHANNELS: u16 = 2;
/// Streams einzelner Anwendungen haben kein Geräteformat, das System rechnet um.
pub const APP_SAMPLE_RATE: u32 = 48_000;

/// Alles, was zum Auswerten der Rohdatei nötig ist.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordingMeta {
    pub sample_rate: u32,
    pub channels: u16,
    /// Lokale Startzeit, für Fallback-Namen.
    pub started: String,
    pub timeline: Timeline,
}

impl RecordingMeta {
    /// `aufnahme.f32` gehört zu `aufnahme.f32.json`.
    pub fn path_for(raw: &Path) -> PathBuf {
        let mut name = raw.as_os_str().to_owned();
        name.push(".json");
        name.into()
    }

    pub fn load(raw: &Path) -> Result<Self> {
        let path = Self::path_for(raw);
        let text = std::fs::read_to_string(&path).with_context(|| {
            tr!(
                "Cannot read {}",
                "{} kann nicht gelesen werden",
                path.display()
            )
        })?;
        serde_json::from_str(&text)
            .with_context(|| tr!("{} is invalid", "{} ist ungültig", path.display()))
    }

    pub fn save(&self, raw: &Path) -> Result<()> {
        let path = Self::path_for(raw);
        std::fs::write(&path, serde_json::to_string_pretty(self)?).with_context(|| {
            tr!(
                "Cannot write {}",
                "{} kann nicht geschrieben werden",
                path.display()
            )
        })
    }
}

/// Wandelt aufgenommene Bytes (f32le) in Samples um.
pub fn decode(bytes: &[u8]) -> Vec<f32> {
    let (samples, _) = bytes.as_chunks();
    samples.iter().map(|b| f32::from_le_bytes(*b)).collect()
}

pub(crate) fn spawn_title_poller(
    interval: Duration,
    sr: u32,
    frames: &Arc<AtomicU64>,
    timeline: &Arc<Mutex<Timeline>>,
    finished: &Arc<AtomicBool>,
    selected: impl Fn() -> BTreeSet<String> + Send + 'static,
) {
    let (frames, timeline, finished) = (frames.clone(), timeline.clone(), finished.clone());
    thread::spawn(move || {
        // Ein Fehler hier zeigt sich gleich darauf beim Öffnen der Quelle.
        let _ = platform::init_thread();
        let source = match TitleSource::new(Box::new(selected)) {
            Ok(source) => source,
            Err(err) => {
                eprintln!(
                    "{}",
                    tr!(
                        "Titles are not available: {err:#}",
                        "Titelabfrage nicht verfügbar: {err:#}"
                    )
                );
                return;
            }
        };
        while !finished.load(Ordering::Relaxed) {
            let at_s = frames.load(Ordering::Relaxed) as f64 / f64::from(sr);
            // Außerhalb der Sperre abfragen, da der Aufruf blockieren kann.
            let playing = source.current();
            timeline
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .record_playing(at_s, playing);
            thread::sleep(interval);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meta_survives_a_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let raw = dir.path().join("a.f32");
        let mut meta = RecordingMeta {
            sample_rate: 48_000,
            channels: 2,
            started: local_timestamp(),
            timeline: Timeline::default(),
        };
        let track = crate::tagger::TrackInfo::from_title("A");
        meta.timeline.record(1.5, Some(track));
        meta.save(&raw).unwrap();
        assert_eq!(RecordingMeta::load(&raw).unwrap(), meta);
    }
}
