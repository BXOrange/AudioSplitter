//! Schneidet den laufenden Ton: wartet auf Schall und schließt jedes Stück ab,
//! sobald die Stille lang genug ist oder, je nach `split_mode`, der Titel wechselt.

use std::collections::VecDeque;

use anyhow::Result;

use crate::{
    config::{Config, SplitMode},
    silence::{db_to_power, mean_square, power_to_db},
    splitter::Segment,
    tagger::TrackInfo,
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
    /// `track.segment` kann kürzer sein als das Geschriebene: Der Rest ist
    /// Stille oder gehört schon zum nächsten Stück.
    fn finish(&mut self, track: Track, config: &Config) -> Result<()>;
}

/// Positionen in Frames ab Beginn des Streams.
struct Active {
    start: u64,
    loud_start: u64,
}

/// Gemessener Block, für die Suche nach der Schnittstelle.
struct Block {
    start: u64,
    end: u64,
    power: f64,
    /// Ende des letzten lauten Blocks bis einschließlich diesem.
    loud_end: u64,
}

impl Block {
    fn is_loud(&self) -> bool {
        self.loud_end == self.end
    }
}

/// Gemeldeter Titelwechsel, dessen Umgebung noch nicht vollständig vorliegt.
struct TitleChange {
    at: u64,
    title: TrackInfo,
}

pub struct LiveSplitter {
    channels: usize,
    sr: u32,
    block: Vec<f32>,
    /// Die letzten Samples vor der aktuellen Position, als Vorlauf.
    preroll: VecDeque<f32>,
    /// Die Blöcke zum Vorlauf, im Modus `Title`.
    blocks: VecDeque<Block>,
    position: u64,
    active: Option<Active>,
    /// Ende des letzten lauten Blocks.
    loud_end: u64,
    /// Letzter Schnitt bei einem Titelwechsel. Davor beginnt kein Stück mehr.
    cut: u64,
    /// Titel des laufenden Stücks.
    title: Option<TrackInfo>,
    /// Ob gerade ein Titel gemeldet wird.
    title_reported: bool,
    change: Option<TitleChange>,
    level_db: f64,
}

impl LiveSplitter {
    pub fn new(channels: u16, sr: u32) -> Self {
        Self {
            channels: channels.into(),
            sr,
            block: Vec::new(),
            preroll: VecDeque::new(),
            blocks: VecDeque::new(),
            position: 0,
            active: None,
            loud_end: 0,
            cut: 0,
            title: None,
            title_reported: false,
            change: None,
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

    /// Nimmt den gerade gemeldeten Titel entgegen, aufzurufen vor jedem `push`.
    pub fn observe_title(&mut self, title: Option<&TrackInfo>, config: &Config) {
        self.title_reported = title.is_some();
        if self.active.is_none() {
            self.title = title.cloned();
            self.change = None;
            return;
        }
        // Zwischen zwei Stücken melden viele Apps kurz nichts.
        let Some(title) = title else {
            return;
        };
        match &mut self.title {
            Some(known) if is_same_track(known, title) => {
                if known.artist.is_none() {
                    known.artist.clone_from(&title.artist);
                }
                self.change = None;
            }
            Some(_) if config.split_mode == SplitMode::Title => match &mut self.change {
                // Mehrere Wechsel kurz nacheinander sind ein Übergang.
                Some(change) => change.title.clone_from(title),
                None => {
                    self.change = Some(TitleChange {
                        at: self.position,
                        title: title.clone(),
                    });
                }
            },
            _ => {
                self.title = Some(title.clone());
                self.change = None;
            }
        }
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

    /// Schließt ein laufendes Stück ab, etwa beim Inaktivschalten.
    pub fn finish(&mut self, config: &Config, sink: &mut impl TrackSink) -> Result<()> {
        if let Some(change) = self.change.take() {
            self.split_at_title(change, config, sink)?;
        }
        self.close(config, sink)
    }

    fn close(&mut self, config: &Config, sink: &mut impl TrackSink) -> Result<()> {
        match self.active.take() {
            Some(active) => sink.finish(
                self.track(&active, self.loud_end, self.position, config),
                config,
            ),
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

        if loud {
            self.loud_end = self.position;
        }
        self.preroll.extend(block);
        self.blocks.push_back(Block {
            start: block_start,
            end: self.position,
            power,
            loud_end: self.loud_end,
        });

        if self.active.is_some() {
            sink.write(block)?;
        } else if loud {
            self.begin(block_start, config, sink)?;
        }

        let by_title = config.split_mode == SplitMode::Title;
        if !by_title {
            self.change = None;
        }
        let search = self.frames(config.title_search_s);
        if let Some(change) = self
            .change
            .take_if(|change| self.position >= change.at + search)
        {
            self.split_at_title(change, config, sink)?;
        }
        // Solange ein Titel läuft, ist Stille im Modus `Title` nur eine leise Stelle.
        let silence_splits = !by_title || (!self.title_reported && self.change.is_none());
        let silent = self.position - self.loud_end;
        if silence_splits && silent as f64 >= config.min_gap_s * f64::from(self.sr) {
            self.close(config, sink)?;
        }

        let mut retained = self.keep_frames(config);
        if by_title {
            // Ein Block Reserve, weil Wechsel nicht auf Blockgrenzen fallen müssen.
            retained = retained.max(2 * search + (self.position - block_start));
        }
        let excess = self
            .preroll
            .len()
            .saturating_sub(retained as usize * self.channels);
        self.preroll.drain(..excess);
        let oldest = self.position.saturating_sub(retained);
        while self.blocks.front().is_some_and(|block| block.end < oldest) {
            self.blocks.pop_front();
        }
        Ok(())
    }

    /// Beginnt ein Stück mit dem gespeicherten Ton ab kurz vor `loud_start`.
    fn begin(&mut self, loud_start: u64, config: &Config, sink: &mut impl TrackSink) -> Result<()> {
        let available = self.position - (self.preroll.len() / self.channels) as u64;
        let start = loud_start
            .saturating_sub(self.keep_frames(config))
            .max(self.cut)
            .max(available);
        sink.start(config)?;
        self.active = Some(Active { start, loud_start });
        let skipped = (start - available) as usize * self.channels;
        sink.write(&self.preroll.make_contiguous()[skipped..])
    }

    /// Der Titel wird etwas versetzt zum Ton gemeldet. Geschnitten wird deshalb an
    /// der leisesten Stelle rund um den Wechsel.
    fn split_at_title(
        &mut self,
        change: TitleChange,
        config: &Config,
        sink: &mut impl TrackSink,
    ) -> Result<()> {
        self.title = Some(change.title);
        let Some(active) = &self.active else {
            return Ok(());
        };
        let search = self.frames(config.title_search_s);
        let quietest = self
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| block.start.abs_diff(change.at) <= search)
            .min_by(|(_, a), (_, b)| {
                let distance = |block: &Block| block.start.abs_diff(change.at);
                a.power
                    .total_cmp(&b.power)
                    .then(distance(a).cmp(&distance(b)))
            });
        let Some((index, block)) = quietest else {
            return Ok(());
        };
        let cut = block.start;
        let loud_end = index
            .checked_sub(1)
            .map_or(0, |before| self.blocks[before].loud_end);
        if loud_end <= active.loud_start {
            // Vor der Schnittstelle war nichts zu hören: Das Stück hat gerade erst
            // begonnen, sein Titel kam nur später.
            return Ok(());
        }
        let next = self
            .blocks
            .range(index..)
            .find(|block| block.is_loud())
            .map(|block| block.start);
        let track = self.track(active, loud_end, cut, config);
        self.active = None;
        self.cut = cut;
        sink.finish(track, config)?;
        match next {
            Some(loud_start) => self.begin(loud_start, config, sink),
            None => Ok(()),
        }
    }

    /// Stück, dessen Ton bei `loud_end` endet und das höchstens bis `limit` reicht.
    fn track(&self, active: &Active, loud_end: u64, limit: u64, config: &Config) -> Track {
        let end = (loud_end + self.keep_frames(config)).min(limit);
        Track {
            segment: Segment {
                start_s: self.seconds(active.start),
                end_s: self.seconds(end),
            },
            audible_s: self.seconds(loud_end - active.loud_start),
        }
    }

    /// Stille am Rand, höchstens die halbe Lücke, damit sich Stücke nicht überlappen.
    fn keep_frames(&self, config: &Config) -> u64 {
        self.frames(config.keep_silence_s.min(config.min_gap_s / 2.0))
    }

    fn frames(&self, seconds: f64) -> u64 {
        (seconds * f64::from(self.sr)) as u64
    }

    fn seconds(&self, frames: u64) -> f64 {
        frames as f64 / f64::from(self.sr)
    }
}

/// Manche Apps reichen Interpret und Album nach, das ist kein neues Stück.
fn is_same_track(known: &TrackInfo, new: &TrackInfo) -> bool {
    known.title == new.title
        && (known.artist == new.artist || known.artist.is_none() || new.artist.is_none())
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

    fn by_title() -> Config {
        Config {
            split_mode: SplitMode::Title,
            ..Config::default()
        }
    }

    /// Speist `samples` ein. `titles` sind `(Zeit, Titel)`, jeder gilt bis zum nächsten.
    fn run_titles(
        samples: &[f32],
        titles: &[(f64, Option<&str>)],
        config: &Config,
    ) -> (Recorded, LiveSplitter) {
        const CHUNK: usize = 77;
        let mut sink = Recorded::default();
        let mut splitter = LiveSplitter::new(1, SR);
        for (i, chunk) in samples.chunks(CHUNK).enumerate() {
            let now = (i * CHUNK) as f64 / f64::from(SR);
            let title = titles.iter().rev().find(|(at_s, _)| *at_s <= now);
            let title = title.and_then(|(_, title)| title.map(TrackInfo::from_title));
            splitter.observe_title(title.as_ref(), config);
            splitter.push(chunk, config, &mut sink).unwrap();
        }
        (sink, splitter)
    }

    #[test]
    fn title_change_splits_at_the_quietest_point() {
        // Der Wechsel bei 6 s wird je nach App zu spät oder zu früh gemeldet.
        for reported in [5.0, 6.0, 7.5] {
            let samples = signal(&[(6.0, 0.5), (0.2, 0.1), (6.0, 0.5)]);
            let titles = [(0.0, Some("A")), (reported, Some("B"))];
            let (mut sink, mut splitter) = run_titles(&samples, &titles, &by_title());
            splitter.finish(&by_title(), &mut sink).unwrap();
            assert_eq!(sink.tracks.len(), 2, "{reported}");
            let [a, b] = [sink.tracks[0].segment, sink.tracks[1].segment];
            assert!((6.0..=6.2).contains(&a.end_s), "{}", a.end_s);
            assert_eq!(a.end_s, b.start_s);
            assert_near(b.end_s, 12.2);
            // Das zweite Stück enthält den schon geschriebenen Ton ab dem Schnitt.
            let start = (b.start_s * f64::from(SR)).round() as usize;
            let written = &sink.samples[1];
            assert_eq!(written[..], samples[start..start + written.len()]);
        }
    }

    #[test]
    fn title_change_in_a_pause_trims_both_edges() {
        let samples = signal(&[(5.0, 0.5), (1.6, 0.0), (5.0, 0.5)]);
        let titles = [(0.0, Some("A")), (5.8, Some("B"))];
        let (mut sink, mut splitter) = run_titles(&samples, &titles, &by_title());
        splitter.finish(&by_title(), &mut sink).unwrap();
        assert_eq!(sink.tracks.len(), 2);
        assert_near(sink.tracks[0].segment.end_s, 5.5);
        assert_near(sink.tracks[0].audible_s, 5.0);
        assert_near(sink.tracks[1].segment.start_s, 6.1);
        assert_near(sink.tracks[1].audible_s, 5.0);
    }

    #[test]
    fn next_title_waits_for_sound() {
        let samples = signal(&[(5.0, 0.5), (8.0, 0.0), (5.0, 0.5)]);
        let titles = [(0.0, Some("A")), (6.0, Some("B"))];
        let (sink, splitter) = run_titles(&samples, &titles, &by_title());
        assert_eq!(sink.tracks.len(), 1);
        assert_near(sink.tracks[0].segment.end_s, 5.5);
        assert_near(splitter.track_s().unwrap(), 5.5);
    }

    #[test]
    fn silence_within_a_title_does_not_split() {
        let samples = signal(&[(3.0, 0.5), (5.0, 0.0), (3.0, 0.5)]);
        let (sink, splitter) = run_titles(&samples, &[(0.0, Some("A"))], &by_title());
        assert!(sink.tracks.is_empty());
        assert_near(splitter.track_s().unwrap(), 11.0);
    }

    #[test]
    fn silence_splits_while_no_title_is_reported() {
        let samples = signal(&[(3.0, 0.5), (5.0, 0.0), (3.0, 0.5)]);
        for titles in [&[][..], &[(0.0, Some("A")), (3.5, None), (8.0, Some("A"))]] {
            let (sink, _) = run_titles(&samples, titles, &by_title());
            assert_eq!(sink.tracks.len(), 1);
            assert_near(sink.tracks[0].segment.end_s, 3.5);
        }
    }

    #[test]
    fn late_title_does_not_split_its_own_track() {
        // Zuerst wird noch der alte oder gar kein Titel gemeldet.
        let samples = signal(&[(3.0, 0.0), (8.0, 0.5)]);
        for (old, at_s) in [(Some("A"), 4.0), (None, 7.0)] {
            let titles = [(0.0, old), (at_s, Some("B"))];
            let (sink, splitter) = run_titles(&samples, &titles, &by_title());
            assert!(sink.tracks.is_empty());
            assert_near(splitter.track_s().unwrap(), 8.5);
        }
    }

    #[test]
    fn brief_title_changes_are_ignored() {
        let samples = signal(&[(12.0, 0.5)]);
        let titles = [(0.0, Some("A")), (5.0, Some("B")), (6.0, Some("A"))];
        let (sink, _) = run_titles(&samples, &titles, &by_title());
        assert!(sink.tracks.is_empty());
    }

    #[test]
    fn finish_still_applies_a_pending_title_change() {
        let samples = signal(&[(6.0, 0.5), (0.2, 0.1), (1.0, 0.5)]);
        let titles = [(0.0, Some("A")), (6.3, Some("B"))];
        let (mut sink, mut splitter) = run_titles(&samples, &titles, &by_title());
        assert!(sink.tracks.is_empty());
        splitter.finish(&by_title(), &mut sink).unwrap();
        assert_eq!(sink.tracks.len(), 2);
    }

    #[test]
    fn title_changes_are_ignored_when_splitting_at_silence() {
        let samples = signal(&[(12.0, 0.5)]);
        let titles = [(0.0, Some("A")), (6.0, Some("B"))];
        let (sink, _) = run_titles(&samples, &titles, &Config::default());
        assert!(sink.tracks.is_empty());
    }

    #[test]
    fn details_added_later_are_the_same_track() {
        let with_artist = |artist: &str| TrackInfo {
            artist: Some(artist.into()),
            ..TrackInfo::from_title("A")
        };
        assert!(is_same_track(
            &TrackInfo::from_title("A"),
            &with_artist("X")
        ));
        assert!(!is_same_track(&with_artist("X"), &with_artist("Y")));
    }
}
