//! Laufende Aufnahme: entweder alles vom Ausgabegerät oder nur gewählte
//! Anwendungen, die währenddessen starten und enden dürfen.

use std::{
    collections::{BTreeSet, VecDeque},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};

use crate::{
    apps,
    mixer::Mixer,
    recorder::{APP_SAMPLE_RATE, CHANNELS, LoopbackStream, decode},
};

const POLL_INTERVAL: Duration = Duration::from_millis(10);
/// Abstand, in dem nach gestarteten und beendeten Anwendungen gesucht wird.
const REFRESH_INTERVAL: Duration = Duration::from_millis(500);

struct Source {
    /// Prozessnummer, 0 für das ganze Ausgabegerät.
    pid: u32,
    name: String,
    stream: LoopbackStream,
}

pub struct Update<'a> {
    pub samples: &'a [f32],
    /// Gewählte Anwendungen, die gerade laufen. Leer, wenn alles aufgenommen wird.
    pub active: &'a BTreeSet<String>,
    pub error: Option<&'a str>,
}

pub struct Capture {
    /// Alles aufnehmen statt einzelner Anwendungen.
    everything: bool,
    sources: Vec<Source>,
    active: BTreeSet<String>,
    error: Option<String>,
    mixer: Mixer,
    pub sample_rate: u32,
}

impl Capture {
    /// Ohne gewählte Anwendungen wird alles aufgenommen. Der Aufruf und `run`
    /// müssen im selben Thread stattfinden.
    pub fn open(selected: &BTreeSet<String>) -> Result<Self> {
        wasapi::initialize_mta()
            .ok()
            .context("COM kann nicht initialisiert werden")?;
        let everything = selected.is_empty();
        let mut sources = Vec::new();
        let mut sample_rate = APP_SAMPLE_RATE;
        if everything {
            let stream = LoopbackStream::open()?;
            sample_rate = stream.sample_rate;
            sources.push(Source {
                pid: 0,
                name: String::new(),
                stream,
            });
        }
        let mut mixer = Mixer::new(CHANNELS, sample_rate);
        if everything {
            mixer.add(0, Duration::ZERO);
        }
        Ok(Self {
            everything,
            sources,
            active: BTreeSet::new(),
            error: None,
            mixer,
            sample_rate,
        })
    }

    /// Reicht die Aufnahme an `sink` weiter, bis `stop` gesetzt wird oder die
    /// Auswahl zwischen „alles“ und einzelnen Anwendungen wechselt; dann muss
    /// neu geöffnet werden. `frames` zählt mit.
    pub fn run(
        mut self,
        selected: impl Fn() -> BTreeSet<String>,
        frames: &AtomicU64,
        stop: &AtomicBool,
        mut sink: impl FnMut(Update) -> Result<()>,
    ) -> Result<()> {
        let start = Instant::now();
        let mut next_refresh = Duration::ZERO;
        let mut bytes = VecDeque::new();
        while !stop.load(Ordering::Relaxed) {
            let now = start.elapsed();
            if now >= next_refresh {
                next_refresh = now + REFRESH_INTERVAL;
                let selected = selected();
                if selected.is_empty() != self.everything {
                    return Ok(());
                }
                if !self.everything {
                    self.refresh(&selected, now)?;
                }
            }

            let mut failed = Vec::new();
            for source in &self.sources {
                bytes.clear();
                match source.stream.read_available(&mut bytes) {
                    Ok(_) => {}
                    Err(err) if self.everything => return Err(err),
                    // Wird beim nächsten Abgleich neu geöffnet, falls sie noch läuft.
                    Err(_) => failed.push(source.pid),
                }
                let samples = decode(bytes.make_contiguous());
                self.mixer.push(source.pid, &samples, now);
            }
            for pid in failed {
                self.close(pid);
            }

            let mixed = self.mixer.advance(now);
            if !mixed.is_empty() {
                sink(Update {
                    samples: &mixed,
                    active: &self.active,
                    error: self.error.as_deref(),
                })?;
                frames.store(self.mixer.position(), Ordering::Relaxed);
            }
            thread::sleep(POLL_INTERVAL);
        }
        Ok(())
    }

    /// Gleicht die offenen Streams mit den laufenden Anwendungen ab. Windows
    /// meldet nicht, wenn eine Anwendung endet, ihr Stream wird nur stumm.
    fn refresh(&mut self, selected: &BTreeSet<String>, now: Duration) -> Result<()> {
        let processes = apps::processes()?;
        let wanted = apps::roots(&processes, selected);
        let gone: Vec<u32> = self
            .sources
            .iter()
            .filter(|source| !wanted.iter().any(|process| process.pid == source.pid))
            .map(|source| source.pid)
            .collect();
        for pid in gone {
            self.close(pid);
        }

        self.error = None;
        for process in wanted {
            if self.sources.iter().any(|source| source.pid == process.pid) {
                continue;
            }
            match LoopbackStream::open_app(process.pid) {
                Ok(stream) => {
                    self.mixer.add(process.pid, now);
                    self.sources.push(Source {
                        pid: process.pid,
                        name: process.name.clone(),
                        stream,
                    });
                }
                Err(err) => {
                    self.error = Some(format!(
                        "{} kann nicht mitgehört werden: {err:#}",
                        process.name
                    ));
                }
            }
        }
        self.active = self.sources.iter().map(|s| s.name.clone()).collect();
        Ok(())
    }

    fn close(&mut self, pid: u32) {
        self.sources.retain(|source| source.pid != pid);
        self.mixer.remove(pid);
    }
}
