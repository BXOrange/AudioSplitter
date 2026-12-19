//! Schneidet den laufenden Ton: wartet auf Schall und schließt jedes Stück ab,
//! sobald die Stille lang genug ist.

use std::collections::VecDeque;

use anyhow::Result;

use crate::{
    config::Config,
    silence::{db_to_power, mean_square, power_to_db},
    splitter::Segment,
};

/// Fertiges Stück. Zeiten in Sekunden ab Beginn des Streams.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Track {
    /// Gespeicherter Ausschnitt einschließlich Stille am Rand.
    pub segment: Segment,
    /// Dauer ohne Stille am Rand.
    pub audible_s: f64,
}

/// Nimmt die Samples eines Stücks entgegen.
pub trait TrackSink {
    fn start(&mut self, config: &Config) -> Result<()>;
    fn write(&mut self, samples: &[f32]) -> Result<()>;
    /// `track.segment` kann kürzer sein als das Geschriebene: Der Rest ist Stille.
    fn finish(&mut self, track: Track, config: &Config) -> Result<()>;
}

/// Positionen in Frames ab Beginn des Streams.
struct Active {
    start: u64,
    loud_start: u64,
    loud_end: u64,
}

pub struct LiveSplitter {
    channels: usize,
    sr: u32,
    block: Vec<f32>,
    /// Die letzten Samples vor der aktuellen Position, als Vorlauf.
    preroll: VecDeque<f32>,
    position: u64,
    active: Option<Active>,
    level_db: f64,
}

impl LiveSplitter {
    pub fn new(channels: u16, sr: u32) -> Self {
        Self {
            channels: channels.into(),
            sr,
            block: Vec::new(),
            preroll: VecDeque::new(),
            position: 0,
            active: None,
            level_db: f64::NEG_INFINITY,
        }
    }

    /// Pegel des letzten Blocks in dBFS.
    pub fn level_db(&self) -> f64 {
        self.level_db
    }

    /// Bisherige Dauer des laufenden Stücks.
    pub fn track_s(&self) -> Option<f64> {
        let active = self.active.as_ref()?;
        Some(self.seconds(self.position - active.start))
    }

    /// Verarbeitet neue Samples. `config` darf sich zwischen Aufrufen ändern.
    pub fn push(
        &mut self,
        mut samples: &[f32],
        config: &Config,
        sink: &mut impl TrackSink,
    ) -> Result<()> {
        let frames = (self.sr as usize * config.block_ms as usize / 1000).max(1);
        let block_len = frames * self.channels;
        while !samples.is_empty() {
            let missing = block_len.saturating_sub(self.block.len());
            let (head, rest) = samples.split_at(missing.min(samples.len()));
            self.block.extend_from_slice(head);
            samples = rest;
            if self.block.len() >= block_len {
                let block = std::mem::take(&mut self.block);
                self.process_block(&block, config, sink)?;
                self.block = block;
                self.block.clear();
            }
        }
        Ok(())
    }

    /// Schließt ein laufendes Stück ab, etwa beim Unscharfschalten.
    pub fn finish(&mut self, config: &Config, sink: &mut impl TrackSink) -> Result<()> {
        match self.active.take() {
            Some(active) => sink.finish(self.track(&active, config), config),
            None => Ok(()),
        }
    }

    fn process_block(
        &mut self,
        block: &[f32],
        config: &Config,
        sink: &mut impl TrackSink,
    ) -> Result<()> {
        let power = mean_square(block);
        self.level_db = power_to_db(power);
        let loud = power >= db_to_power(config.threshold_db);
        let block_start = self.position;
        self.position += (block.len() / self.channels) as u64;

        if loud && self.active.is_none() {
            sink.start(config)?;
            self.active = Some(Active {
                start: block_start - (self.preroll.len() / self.channels) as u64,
                loud_start: block_start,
                loud_end: self.position,
            });
            sink.write(self.preroll.make_contiguous())?;
        }
        if let Some(active) = &mut self.active {
            sink.write(block)?;
            if loud {
                active.loud_end = self.position;
            }
            let silent = self.position - active.loud_end;
            if silent as f64 >= config.min_gap_s * f64::from(self.sr) {
                self.finish(config, sink)?;
            }
        }

        self.preroll.extend(block);
        let keep = self.keep_frames(config) as usize * self.channels;
        let excess = self.preroll.len().saturating_sub(keep);
        self.preroll.drain(..excess);
        Ok(())
    }

    fn track(&self, active: &Active, config: &Config) -> Track {
        let end = (active.loud_end + self.keep_frames(config)).min(self.position);
        Track {
            segment: Segment {
                start_s: self.seconds(active.start),
                end_s: self.seconds(end),
            },
            audible_s: self.seconds(active.loud_end - active.loud_start),
        }
    }

    /// Stille am Rand, höchstens die halbe Lücke, damit sich Stücke nicht überlappen.
    fn keep_frames(&self, config: &Config) -> u64 {
        (config.keep_silence_s.min(config.min_gap_s / 2.0) * f64::from(self.sr)) as u64
    }

    fn seconds(&self, frames: u64) -> f64 {
        frames as f64 / f64::from(self.sr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 8_000;

    #[derive(Default)]
    struct Recorded {
        samples: Vec<Vec<f32>>,
        tracks: Vec<Track>,
    }

    impl TrackSink for Recorded {
        fn start(&mut self, _: &Config) -> Result<()> {
            self.samples.push(Vec::new());
            Ok(())
        }
        fn write(&mut self, samples: &[f32]) -> Result<()> {
            self.samples.last_mut().unwrap().extend(samples);
            Ok(())
        }
        fn finish(&mut self, track: Track, _: &Config) -> Result<()> {
            self.tracks.push(track);
            Ok(())
        }
    }

    /// Abschnitte `(Dauer, Amplitude)` als Mono-Rechtecksignal.
    fn signal(parts: &[(f64, f32)]) -> Vec<f32> {
        parts
            .iter()
            .flat_map(|&(s, amplitude)| {
                (0..(s * f64::from(SR)) as usize)
                    .map(move |n| if n % 20 < 10 { amplitude } else { -amplitude })
            })
            .collect()
    }

    fn run(samples: &[f32], chunk: usize) -> (Recorded, LiveSplitter) {
        let mut sink = Recorded::default();
        let mut splitter = LiveSplitter::new(1, SR);
        for chunk in samples.chunks(chunk) {
            splitter.push(chunk, &Config::default(), &mut sink).unwrap();
        }
        (sink, splitter)
    }

    fn assert_near(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() <= 0.051,
            "{actual} statt {expected}"
        );
    }

    #[test]
    fn silence_writes_nothing() {
        let (sink, splitter) = run(&signal(&[(30.0, 0.0)]), 777);
        assert!(sink.samples.is_empty());
        assert_eq!(splitter.track_s(), None);
        assert!(splitter.preroll.len() <= SR as usize / 2);
    }

    #[test]
    fn each_gap_completes_a_track_with_preroll() {
        let samples = signal(&[(5.0, 0.0), (4.0, 0.5), (3.0, 0.0), (6.0, 0.5), (3.0, 0.0)]);
        let (sink, splitter) = run(&samples, 333);
        assert_eq!(sink.tracks.len(), 2);
        assert_near(sink.tracks[0].segment.start_s, 4.5);
        assert_near(sink.tracks[0].segment.end_s, 9.5);
        assert_near(sink.tracks[0].audible_s, 4.0);
        assert_near(sink.tracks[1].segment.start_s, 11.5);
        assert_near(sink.tracks[1].segment.end_s, 18.5);
        assert_eq!(splitter.track_s(), None);
    }

    #[test]
    fn written_samples_match_the_segment() {
        let samples = signal(&[(5.0, 0.0), (4.0, 0.5), (3.0, 0.0)]);
        let (sink, _) = run(&samples, 1_000);
        let start = (sink.tracks[0].segment.start_s * f64::from(SR)).round() as usize;
        let written = &sink.samples[0];
        assert_eq!(written[..], samples[start..start + written.len()]);
    }

    #[test]
    fn short_pause_does_not_split() {
        let (sink, splitter) = run(&signal(&[(3.0, 0.5), (1.0, 0.0), (3.0, 0.5)]), 400);
        assert!(sink.tracks.is_empty());
        assert_near(splitter.track_s().unwrap(), 7.0);
    }

    #[test]
    fn finish_closes_a_running_track() {
        let (mut sink, mut splitter) = run(&signal(&[(3.0, 0.5)]), 400);
        splitter.finish(&Config::default(), &mut sink).unwrap();
        assert_eq!(sink.tracks.len(), 1);
        assert_near(sink.tracks[0].segment.end_s, 3.0);
        splitter.finish(&Config::default(), &mut sink).unwrap();
        assert_eq!(sink.tracks.len(), 1);
    }

    #[test]
    fn settings_may_change_while_running() {
        let mut sink = Recorded::default();
        let mut splitter = LiveSplitter::new(1, SR);
        let mut config = Config::default();
        splitter
            .push(&signal(&[(1.01, 0.5)]), &config, &mut sink)
            .unwrap();
        config.block_ms = 10;
        config.min_gap_s = 0.5;
        splitter
            .push(&signal(&[(0.6, 0.0)]), &config, &mut sink)
            .unwrap();
        assert_eq!(sink.tracks.len(), 1);
    }
}
