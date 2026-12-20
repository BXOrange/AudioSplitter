//! Hintergrundbetrieb für Fenster und Headless: hört im aktiven Zustand mit und speichert
//! jedes Stück, sobald es zu Ende ist.

use std::{
    collections::BTreeSet,
    fs::File,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use anyhow::{Context, Result};

use crate::{
    capture::Capture,
    config::Config,
    cover::Cover,
    live::{LiveSplitter, Track, TrackSink},
    metadata::{Timeline, TitleAssigner},
    pipeline::{export, fallback_track},
    recorder::{CHANNELS, RecordingMeta, local_timestamp, spawn_title_poller},
    splitter::{Segment, check_ffmpeg},
    tagger::{Tags, TrackInfo, unique_path},
    tr,
};

/// Wartezeit, bevor ein ausgefallenes Audiogerät erneut geöffnet wird.
const RETRY_AFTER: Duration = Duration::from_secs(2);
const HISTORY_LEN: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Off,
    /// Aktiv, aber noch kein Ton.
    Waiting,
    Recording,
}

#[derive(Debug, Clone)]
pub enum Outcome {
    Saved(PathBuf),
    /// Kürzer als `min_segment_s`.
    TooShort,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub seconds: f64,
    pub outcome: Outcome,
}

#[derive(Debug, Clone, Default)]
pub struct Status {
    pub phase: Phase,
    pub level_db: Option<f64>,
    /// Dauer des laufenden Stücks.
    pub track_s: f64,
    pub title: Option<TrackInfo>,
    pub cover: Option<Arc<Cover>>,
    /// Gewählte Anwendungen, die gerade laufen.
    pub active_apps: BTreeSet<String>,
    /// Stücke, die gerade kodiert werden.
    pub encoding: usize,
    /// Neueste zuletzt.
    pub history: Vec<HistoryEntry>,
    /// Alle bisher abgeschlossenen Stücke, auch die aus `history` verdrängten.
    pub completed: usize,
    pub error: Option<String>,
}

impl Status {
    fn add(&mut self, seconds: f64, outcome: Outcome) {
        self.completed += 1;
        self.history.push(HistoryEntry { seconds, outcome });
        let excess = self.history.len().saturating_sub(HISTORY_LEN);
        self.history.drain(..excess);
    }
}

struct Shared {
    status: Mutex<Status>,
    config: Mutex<Config>,
    /// Bezugsordner für ein relatives `out_dir`.
    base: PathBuf,
    /// Titel in Reihenfolge der Stücke, mit Vorrang vor SMTC.
    manual: Vec<TrackInfo>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn config(&self) -> Config {
        lock(&self.config).clone()
    }

    fn out_dir(&self, config: &Config) -> PathBuf {
        self.base.join(&config.out_dir)
    }
}

pub struct Engine {
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Engine {
    /// Ein relatives `out_dir` bezieht sich auf den Ordner von `config_path`.
    pub fn new(config: Config, config_path: &Path, manual: Vec<TrackInfo>) -> Self {
        let base = config_path.parent().unwrap_or(Path::new("")).to_owned();
        Self {
            shared: Arc::new(Shared {
                status: Mutex::default(),
                config: Mutex::new(config),
                base,
                manual,
            }),
            stop: Arc::default(),
            thread: None,
        }
    }

    pub fn status(&self) -> Status {
        lock(&self.shared.status).clone()
    }

    pub fn config(&self) -> Config {
        self.shared.config()
    }

    pub fn out_dir(&self) -> PathBuf {
        self.shared.out_dir(&self.shared.config())
    }

    /// Übernimmt neue Einstellungen, auch während der Aufnahme.
    pub fn set_config(&self, config: Config) {
        *lock(&self.shared.config) = config;
    }

    pub fn is_running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// Inaktiv geschaltet, speichert aber noch das letzte Stück.
    pub fn is_stopping(&self) -> bool {
        self.is_running() && self.stop.load(Ordering::Relaxed)
    }

    pub fn arm(&mut self) {
        if self.is_running() {
            return;
        }
        {
            let mut status = lock(&self.shared.status);
            status.error = None;
            status.phase = Phase::Waiting;
        }
        self.stop = Arc::default();
        let (shared, stop) = (self.shared.clone(), self.stop.clone());
        self.thread = Some(thread::spawn(move || {
            if let Err(err) = run(&shared, &stop) {
                lock(&shared.status).error = Some(format!("{err:#}"));
            }
            let mut status = lock(&shared.status);
            status.phase = Phase::Off;
            status.level_db = None;
            status.title = None;
            status.cover = None;
            status.active_apps.clear();
        }));
    }

    /// Beendet das Mithören. Ein laufendes Stück wird noch gespeichert.
    pub fn disarm(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// Wie `disarm`, wartet aber, bis alles gespeichert ist.
    pub fn shutdown(&mut self) {
        self.disarm();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(shared: &Arc<Shared>, stop: &AtomicBool) -> Result<()> {
    check_ffmpeg(&shared.config().ffmpeg_path)?;
    // Kodieren darf das Mithören nicht aufhalten.
    let (jobs, queue) = mpsc::channel::<Job>();
    let encoder_shared = shared.clone();
    let encoder = thread::spawn(move || {
        for job in queue {
            job.run(&encoder_shared);
        }
    });

    let mut writer = TrackWriter::new(shared.clone(), jobs);
    while !stop.load(Ordering::Relaxed) {
        if let Err(err) = listen(shared, stop, &mut writer) {
            {
                let mut status = lock(&shared.status);
                status.error = Some(format!("{err:#}"));
                status.phase = Phase::Waiting;
                status.level_db = None;
            }
            for _ in 0..RETRY_AFTER.as_millis() / 100 {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
    drop(writer);
    let _ = encoder.join();
    Ok(())
}

/// Hört mit, bis `stop` gesetzt wird, das Gerät ausfällt oder neu geöffnet werden muss.
fn listen(shared: &Arc<Shared>, stop: &AtomicBool, writer: &mut TrackWriter) -> Result<()> {
    let capture = Capture::open(&shared.config().apps)?;
    let sr = capture.sample_rate;
    lock(&shared.status).error = None;

    let frames = Arc::new(AtomicU64::new(0));
    let finished = Arc::new(AtomicBool::new(false));
    let timeline = Arc::default();
    let poll = Duration::from_millis(shared.config().smtc_poll_ms);
    let poller_shared = shared.clone();
    spawn_title_poller(poll, sr, &frames, &timeline, &finished, move || {
        poller_shared.config().apps
    });
    writer.sample_rate = sr;
    writer.timeline = timeline.clone();

    let mut splitter = LiveSplitter::new(CHANNELS, sr);
    let selected = || shared.config().apps;
    let captured = capture.run(selected, &frames, stop, |update| {
        let config = shared.config();
        let title = lock(&timeline).latest().cloned();
        splitter.observe_title(title.as_ref(), &config);
        splitter.push(update.samples, &config, writer)?;
        let (title, cover) = {
            let timeline = lock(&timeline);
            (timeline.latest().cloned(), timeline.latest_cover().cloned())
        };
        let mut status = lock(&shared.status);
        status.level_db = Some(splitter.level_db());
        status.title = title;
        status.cover = cover;
        status.error = update.error.map(String::from);
        status.active_apps.clone_from(update.active);
        status.track_s = splitter.track_s().unwrap_or(0.0);
        status.phase = match splitter.track_s() {
            Some(_) => Phase::Recording,
            None => Phase::Waiting,
        };
        Ok(())
    });
    finished.store(true, Ordering::Relaxed);
    let closed = splitter.finish(&shared.config(), writer);
    captured.and(closed)
}

struct OpenTrack {
    raw: PathBuf,
    file: BufWriter<File>,
    meta: RecordingMeta,
}

/// Schreibt jedes Stück in eine Rohdatei und reicht es zum Kodieren weiter.
struct TrackWriter {
    shared: Arc<Shared>,
    jobs: mpsc::Sender<Job>,
    sample_rate: u32,
    timeline: Arc<Mutex<Timeline>>,
    titles: TitleAssigner,
    number: u32,
    open: Option<OpenTrack>,
}

impl TrackWriter {
    fn new(shared: Arc<Shared>, jobs: mpsc::Sender<Job>) -> Self {
        Self {
            shared,
            jobs,
            sample_rate: 0,
            timeline: Arc::default(),
            titles: TitleAssigner::default(),
            number: 0,
            open: None,
        }
    }
}

impl TrackSink for TrackWriter {
    fn start(&mut self, config: &Config) -> Result<()> {
        let out = self.shared.out_dir(config);
        std::fs::create_dir_all(&out).with_context(|| {
            tr!(
                "Cannot create {}",
                "{} kann nicht angelegt werden",
                out.display()
            )
        })?;
        let meta = RecordingMeta {
            sample_rate: self.sample_rate,
            channels: CHANNELS,
            started: local_timestamp(),
            timeline: Timeline::default(),
        };
        let raw = unique_path(&out, &format!("aufnahme {}", meta.started), "f32");
        let file = File::create(&raw).with_context(|| {
            tr!(
                "Cannot create {}",
                "{} kann nicht angelegt werden",
                raw.display()
            )
        })?;
        // Schon jetzt speichern, damit die Rohdatei auch nach einem Absturz nutzbar ist.
        meta.save(&raw)?;
        self.open = Some(OpenTrack {
            raw,
            file: BufWriter::new(file),
            meta,
        });
        Ok(())
    }

    fn write(&mut self, samples: &[f32]) -> Result<()> {
        let open = self
            .open
            .as_mut()
            .context(tr!("No track is open", "Kein Stück geöffnet"))?;
        for sample in samples {
            open.file.write_all(&sample.to_le_bytes()).context(tr!(
                "Cannot write the recording",
                "Aufnahme kann nicht geschrieben werden"
            ))?;
        }
        Ok(())
    }

    fn finish(&mut self, track: Track, config: &Config) -> Result<()> {
        let OpenTrack {
            raw,
            file,
            mut meta,
        } = self
            .open
            .take()
            .context(tr!("No track is open", "Kein Stück geöffnet"))?;
        let file = file
            .into_inner()
            .map_err(|err| err.into_error())
            .context(tr!(
                "Cannot save the recording",
                "Aufnahme kann nicht gespeichert werden"
            ))?;
        // Was schon zum nächsten Stück gehört, soll auch `process` nicht finden.
        let seconds = track.segment.end_s - track.segment.start_s;
        let frames = (seconds * f64::from(meta.sample_rate)).round() as u64;
        let frame_bytes = u64::from(meta.channels) * size_of::<f32>() as u64;
        file.set_len(frames * frame_bytes).context(tr!(
            "Cannot save the recording",
            "Aufnahme kann nicht gespeichert werden"
        ))?;
        drop(file);

        if track.audible_s < config.min_segment_s {
            lock(&self.timeline).forget_before(track.segment.end_s);
            remove_raw(&raw)?;
            lock(&self.shared.status).add(track.audible_s, Outcome::TooShort);
            return Ok(());
        }

        self.number += 1;
        let reported = {
            let mut timeline = lock(&self.timeline);
            let reported = self.titles.next(&track.segment, &timeline);
            // Die übrigen Bilder dieses Stücks werden nicht mehr gebraucht.
            timeline.forget_before(track.segment.end_s);
            reported
        };
        let (reported, cover) = match reported {
            Some(playing) => (Some(playing.track), playing.cover),
            None => (None, None),
        };
        let manual = self.shared.manual.get(self.number as usize - 1).cloned();
        let title = manual.or(reported);
        if title.is_some() {
            // Damit `process` den Titel kennt, falls das Kodieren scheitert.
            meta.timeline.record(0.0, title.clone());
            meta.save(&raw)?;
        }
        let job = Job {
            track: title.unwrap_or_else(|| fallback_track(self.number, &meta.started)),
            cover: cover.filter(|_| config.embed_cover),
            number: self.number,
            seconds,
            raw,
            meta,
            config: config.clone(),
        };
        lock(&self.shared.status).encoding += 1;
        self.jobs.send(job).ok().context(tr!(
            "The encoder is no longer running",
            "Kodierung läuft nicht mehr"
        ))
    }
}

struct Job {
    raw: PathBuf,
    meta: RecordingMeta,
    track: TrackInfo,
    cover: Option<Arc<Cover>>,
    number: u32,
    seconds: f64,
    config: Config,
}

impl Job {
    fn run(self, shared: &Shared) {
        let outcome = match self.encode() {
            Ok(path) => Outcome::Saved(path),
            Err(err) => Outcome::Failed(tr!(
                "{err:#}. The raw recording is kept: {}",
                "{err:#}. Die Rohaufnahme bleibt erhalten: {}",
                self.raw.display()
            )),
        };
        let mut status = lock(&shared.status);
        status.encoding -= 1;
        status.add(self.seconds, outcome);
    }

    fn encode(&self) -> Result<PathBuf> {
        let segment = Segment {
            start_s: 0.0,
            end_s: self.seconds,
        };
        let out = self.raw.parent().unwrap_or(Path::new(""));
        let tags = Tags {
            track: &self.track,
            number: self.number,
            cover: self.cover.as_deref(),
        };
        let path = export(
            &mut File::open(&self.raw)?,
            &self.meta,
            &segment,
            &tags,
            out,
            &self.config,
        )?;
        remove_raw(&self.raw)?;
        Ok(path)
    }
}

/// Dauer als `m:ss`.
pub fn clock(seconds: f64) -> String {
    let total = seconds as u64;
    format!("{}:{:02}", total / 60, total % 60)
}

fn remove_raw(raw: &Path) -> Result<()> {
    std::fs::remove_file(raw)
        .and_then(|()| std::fs::remove_file(RecordingMeta::path_for(raw)))
        .with_context(|| {
            tr!(
                "Cannot delete {}",
                "{} kann nicht gelöscht werden",
                raw.display()
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SplitMode;

    const SR: u32 = 8_000;

    /// Speist Abschnitte `(Dauer, Amplitude)` ein und wartet auf das Kodieren.
    fn run(
        config: Config,
        base: &Path,
        parts: &[(u32, f32)],
        timeline: Timeline,
        manual: Vec<TrackInfo>,
    ) -> Status {
        let shared = Engine::new(config.clone(), &base.join("config.toml"), manual).shared;
        let (jobs, queue) = mpsc::channel::<Job>();
        let mut writer = TrackWriter::new(shared.clone(), jobs);
        writer.sample_rate = SR;
        writer.timeline = Arc::new(Mutex::new(timeline));
        let mut splitter = LiveSplitter::new(CHANNELS, SR);
        for &(seconds, amplitude) in parts {
            let samples: Vec<f32> = (0..seconds * SR * u32::from(CHANNELS))
                .map(|n| (n as f32 * 0.1).sin() * amplitude)
                .collect();
            splitter.push(&samples, &config, &mut writer).unwrap();
        }
        splitter.finish(&config, &mut writer).unwrap();
        drop(writer);
        queue.iter().for_each(|job| job.run(&shared));
        lock(&shared.status).clone()
    }

    const PARTS: &[(u32, f32)] = &[(3, 0.0), (4, 0.5), (3, 0.0), (1, 0.5), (3, 0.0), (5, 0.5)];

    #[test]
    fn saves_each_track_and_discards_short_ones() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            min_segment_s: 2.0,
            ..Config::default()
        };
        let mut timeline = Timeline::default();
        timeline.record(0.0, Some(TrackInfo::from_title("Eins")));
        let status = run(config, dir.path(), PARTS, timeline, vec![]);

        assert_eq!(status.encoding, 0);
        assert_eq!(status.completed, 3);
        let names: Vec<_> = status
            .history
            .iter()
            .filter_map(|entry| match &entry.outcome {
                Outcome::Saved(path) => path.file_name()?.to_str(),
                _ => None,
            })
            .collect();
        assert_eq!(names.len(), 2, "{:?}", status.history);
        assert_eq!(names[0], "Eins.mp3");
        // Unveränderter Titel: zweites Stück bekommt den Fallback.
        assert!(names[1].starts_with("Track 02 "), "{names:?}");
        assert!(
            status
                .history
                .iter()
                .any(|e| matches!(e.outcome, Outcome::TooShort))
        );
        // Nur die beiden MP3s bleiben übrig.
        assert_eq!(dir.path().join("aufnahmen").read_dir().unwrap().count(), 2);
    }

    #[test]
    fn manual_titles_come_first() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            min_segment_s: 2.0,
            ..Config::default()
        };
        let mut timeline = Timeline::default();
        timeline.record(0.0, Some(TrackInfo::from_title("SMTC 1")));
        timeline.record(8.0, Some(TrackInfo::from_title("SMTC 2")));
        let manual = vec![TrackInfo::from_title("Eigener")];
        run(config, dir.path(), PARTS, timeline, manual);
        let out = dir.path().join("aufnahmen");
        assert!(out.join("Eigener.mp3").exists());
        assert!(out.join("SMTC 2.mp3").exists());
    }

    #[test]
    fn title_changes_name_seamless_tracks() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            split_mode: SplitMode::Title,
            min_segment_s: 2.0,
            ..Config::default()
        };
        let shared = Engine::new(config.clone(), &dir.path().join("config.toml"), vec![]).shared;
        let (jobs, queue) = mpsc::channel::<Job>();
        let mut writer = TrackWriter::new(shared.clone(), jobs);
        writer.sample_rate = SR;
        let mut splitter = LiveSplitter::new(CHANNELS, SR);
        for (at_s, title) in [(0.0, "Eins"), (6.0, "Zwei"), (12.0, "Drei")] {
            let title = TrackInfo::from_title(title);
            lock(&writer.timeline).record(at_s, Some(title.clone()));
            splitter.observe_title(Some(&title), &config);
            let samples: Vec<f32> = (0..6 * SR * u32::from(CHANNELS))
                .map(|n| (n as f32 * 0.1).sin() * 0.5)
                .collect();
            splitter.push(&samples, &config, &mut writer).unwrap();
        }
        splitter.finish(&config, &mut writer).unwrap();
        drop(writer);
        queue.iter().for_each(|job| job.run(&shared));
        let out = dir.path().join("aufnahmen");
        for name in ["Eins.mp3", "Zwei.mp3", "Drei.mp3"] {
            assert!(out.join(name).exists(), "{name}");
        }
        assert_eq!(out.read_dir().unwrap().count(), 3);
    }

    #[test]
    fn failed_encoding_keeps_the_raw_recording() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            min_segment_s: 2.0,
            ffmpeg_path: "gibt-es-nicht".into(),
            ..Config::default()
        };
        let status = run(config, dir.path(), &PARTS[..2], Timeline::default(), vec![]);
        assert!(matches!(status.history[0].outcome, Outcome::Failed(_)));
        assert_eq!(dir.path().join("aufnahmen").read_dir().unwrap().count(), 2);
    }
}
