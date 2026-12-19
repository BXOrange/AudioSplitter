//! WASAPI-Loopback: nimmt auf, was das Standard-Ausgabegerät abspielt.

use std::{
    collections::{BTreeSet, VecDeque},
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
use wasapi::{AudioCaptureClient, AudioClient, Direction, SampleType, StreamMode, WaveFormat};
use windows::Win32::System::SystemInformation::GetLocalTime;

use crate::metadata::{MetadataSource, SmtcSource, Timeline};

pub const CHANNELS: u16 = 2;
/// Streams einzelner Anwendungen haben kein Geräteformat, Windows rechnet um.
pub const APP_SAMPLE_RATE: u32 = 48_000;
/// Puffer von 1 s, damit kurze Verzögerungen beim Schreiben nichts verlieren.
const BUFFER_HNS: i64 = 10_000_000;

/// Laufender Loopback-Stream, f32 Stereo in der Samplerate des Geräts.
/// Darf nur in dem Thread benutzt werden, der ihn geöffnet hat.
pub struct LoopbackStream {
    client: AudioClient,
    capture: AudioCaptureClient,
    pub sample_rate: u32,
}

impl LoopbackStream {
    pub fn open() -> Result<Self> {
        wasapi::initialize_mta()
            .ok()
            .context("COM kann nicht initialisiert werden")?;
        // Render-Gerät plus Capture-Stream ergibt Loopback. Der Stream folgt
        // einem Wechsel des Standardgeräts.
        let client = AudioClient::new_default_device_client(Direction::Render)
            .context("Kein Standard-Ausgabegerät gefunden")?;
        let sample_rate = client.get_mixformat()?.get_samplespersec();
        Self::start(client, sample_rate)
    }

    fn start(mut client: AudioClient, sample_rate: u32) -> Result<Self> {
        let format = WaveFormat::new(
            32,
            32,
            SampleType::Float,
            sample_rate as usize,
            CHANNELS as usize,
            None,
        );
        let mode = StreamMode::PollingShared {
            autoconvert: true,
            buffer_duration_hns: BUFFER_HNS,
        };
        client
            .initialize_client(&format, Direction::Capture, mode, None)
            .context("Loopback-Stream kann nicht geöffnet werden")?;
        let capture = client.get_audiocaptureclient()?;
        client.start_stream()?;
        Ok(Self {
            client,
            capture,
            sample_rate,
        })
    }

    /// Hört nur den Prozess `pid` und seine Kindprozesse mit.
    pub fn open_app(pid: u32) -> Result<Self> {
        wasapi::initialize_mta()
            .ok()
            .context("COM kann nicht initialisiert werden")?;
        let client = AudioClient::new_application_loopback_client(pid, true)?;
        Self::start(client, APP_SAMPLE_RATE)
    }

    /// Hängt alle bereitstehenden Pakete an `out` an und liefert deren Anzahl.
    pub fn read_available(&self, out: &mut VecDeque<u8>) -> Result<usize> {
        let mut packets = 0;
        while self.capture.get_next_packet_size()?.unwrap_or(0) > 0 {
            self.capture.read_from_device_to_deque(out)?;
            packets += 1;
        }
        Ok(packets)
    }
}

impl Drop for LoopbackStream {
    fn drop(&mut self) {
        let _ = self.client.stop_stream();
    }
}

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
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("{} kann nicht gelesen werden", path.display()))?;
        serde_json::from_str(&text).with_context(|| format!("{} ist ungültig", path.display()))
    }

    pub fn save(&self, raw: &Path) -> Result<()> {
        let path = Self::path_for(raw);
        std::fs::write(&path, serde_json::to_string_pretty(self)?)
            .with_context(|| format!("{} kann nicht geschrieben werden", path.display()))
    }
}

/// Wandelt aufgenommene Bytes (f32le) in Samples um.
pub fn decode(bytes: &[u8]) -> Vec<f32> {
    let (samples, _) = bytes.as_chunks();
    samples.iter().map(|b| f32::from_le_bytes(*b)).collect()
}

/// Lokale Zeit, tauglich für Dateinamen: `2026-12-19 14-30-05`.
pub fn local_timestamp() -> String {
    let t = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}-{:02}-{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

pub(crate) fn spawn_smtc_poller(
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
        let _ = wasapi::initialize_mta();
        let source = match SmtcSource::new(Box::new(selected)) {
            Ok(source) => source,
            Err(err) => {
                eprintln!("Titelabfrage nicht verfügbar: {err}");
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
