//! WASAPI-Loopback: nimmt auf, was das Standard-Ausgabegerät abspielt.

use std::{
    collections::VecDeque,
    fs::File,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use wasapi::{AudioCaptureClient, AudioClient, Direction, SampleType, StreamMode, WaveFormat};
use windows::Win32::System::SystemInformation::GetLocalTime;

use crate::metadata::{MetadataSource, SmtcSource, Timeline};

pub const CHANNELS: u16 = 2;
/// Puffer von 1 s, damit kurze Verzögerungen beim Schreiben nichts verlieren.
const BUFFER_HNS: i64 = 10_000_000;
const POLL_INTERVAL: Duration = Duration::from_millis(10);
/// So lange ohne Pakete gilt die Wiedergabe als angehalten.
const IDLE_AFTER: Duration = Duration::from_millis(200);
const PADDING_MARGIN: Duration = Duration::from_millis(100);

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
        let mut client = AudioClient::new_default_device_client(Direction::Render)
            .context("Kein Standard-Ausgabegerät gefunden")?;
        let sample_rate = client.get_mixformat()?.get_samplespersec();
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

impl LoopbackStream {
    /// Reicht die laufende Aufnahme an `sink` weiter, bis `stop` gesetzt wird.
    /// Bleiben Pakete aus, werden Nullen eingefügt. `frames` zählt mit.
    pub fn capture(
        &self,
        frames: &AtomicU64,
        stop: &AtomicBool,
        mut sink: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<()> {
        let bytes_per_frame = CHANNELS as usize * size_of::<f32>();
        let start = Instant::now();
        let mut last_packet = start;
        let mut written = 0u64;
        let mut buffer = VecDeque::new();
        while !stop.load(Ordering::Relaxed) {
            if self.read_available(&mut buffer)? > 0 {
                last_packet = Instant::now();
            } else if last_packet.elapsed() >= IDLE_AFTER {
                // Nur bei echtem Ausbleiben auffüllen. Eine leicht abweichende
                // Geräteuhr darf keine Nullen mitten in die Musik setzen.
                let missing = padding_frames(start.elapsed(), written, self.sample_rate);
                buffer.resize(missing as usize * bytes_per_frame, 0);
            }
            if !buffer.is_empty() {
                written += (buffer.len() / bytes_per_frame) as u64;
                sink(buffer.make_contiguous())?;
                buffer.clear();
                frames.store(written, Ordering::Relaxed);
            }
            thread::sleep(POLL_INTERVAL);
        }
        Ok(())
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

/// Anzahl Null-Frames, die bei ausbleibenden Paketen bis kurz vor die aktuelle
/// Zeit fehlen. Der Abstand lässt Raum für Pakete, die gleich noch eintreffen.
fn padding_frames(elapsed: Duration, written: u64, sr: u32) -> u64 {
    let target = elapsed.saturating_sub(PADDING_MARGIN).as_secs_f64() * f64::from(sr);
    (target as u64).saturating_sub(written)
}

/// Nimmt nach `raw` auf, bis `stop` gesetzt wird. `started` benennt Fallback-Titel.
pub fn record(
    raw: &Path,
    started: String,
    stop: &AtomicBool,
    smtc_poll: Duration,
) -> Result<RecordingMeta> {
    let stream = LoopbackStream::open()?;
    let sr = stream.sample_rate;
    let mut meta = RecordingMeta {
        sample_rate: sr,
        channels: CHANNELS,
        started,
        timeline: Timeline::default(),
    };
    // Schon jetzt speichern, damit die Rohdatei auch nach einem Absturz nutzbar ist.
    meta.save(raw)?;
    let file = File::create(raw)
        .with_context(|| format!("{} kann nicht angelegt werden", raw.display()))?;
    let mut file = BufWriter::new(file);

    let frames = Arc::new(AtomicU64::new(0));
    let timeline = Arc::new(Mutex::new(Timeline::default()));
    let finished = Arc::new(AtomicBool::new(false));
    spawn_smtc_poller(smtc_poll, sr, &frames, &timeline, &finished);

    let captured = stream.capture(&frames, stop, |bytes| {
        file.write_all(bytes)
            .context("Aufnahme kann nicht geschrieben werden")
    });
    finished.store(true, Ordering::Relaxed);
    file.flush()
        .context("Aufnahme kann nicht gespeichert werden")?;
    // Der Abfrage-Thread wird nicht abgewartet: SMTC kann bei einer hängenden
    // App blockieren, die bisherigen Titel liegen trotzdem vor.
    meta.timeline = timeline
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    meta.save(raw)?;
    if let Err(err) = captured {
        if frames.load(Ordering::Relaxed) == 0 {
            return Err(err);
        }
        eprintln!("Aufnahme vorzeitig beendet: {err:#}");
    }
    Ok(meta)
}

pub(crate) fn spawn_smtc_poller(
    interval: Duration,
    sr: u32,
    frames: &Arc<AtomicU64>,
    timeline: &Arc<Mutex<Timeline>>,
    finished: &Arc<AtomicBool>,
) {
    let (frames, timeline, finished) = (frames.clone(), timeline.clone(), finished.clone());
    thread::spawn(move || {
        // Ein Fehler hier zeigt sich gleich darauf beim Öffnen der Quelle.
        let _ = wasapi::initialize_mta();
        let source = match SmtcSource::new() {
            Ok(source) => source,
            Err(err) => {
                eprintln!("Titelabfrage nicht verfügbar: {err}");
                return;
            }
        };
        while !finished.load(Ordering::Relaxed) {
            let at_s = frames.load(Ordering::Relaxed) as f64 / f64::from(sr);
            // Außerhalb der Sperre abfragen, da der Aufruf blockieren kann.
            let track = source.current();
            timeline
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .record(at_s, track);
            thread::sleep(interval);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padding_fills_up_to_shortly_before_now() {
        let ms = Duration::from_millis;
        assert_eq!(padding_frames(ms(5_000), 48_000, 48_000), 187_200);
        assert_eq!(padding_frames(ms(50), 0, 48_000), 0);
        assert_eq!(padding_frames(ms(1_000), 48_000, 48_000), 0);
    }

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
