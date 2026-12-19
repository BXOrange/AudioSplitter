//! Stille-Erkennung über den RMS-Pegel fester Blöcke.

/// Stille Stelle in Sekunden ab Aufnahmebeginn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gap {
    pub start_s: f64,
    pub end_s: f64,
}

/// Mittleres Quadrat der Samples, also RMS ohne Wurzel.
pub fn mean_square(samples: &[f32]) -> f64 {
    let sum: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    sum / samples.len().max(1) as f64
}

pub fn db_to_power(db: f64) -> f64 {
    10f64.powf(db / 10.0)
}

pub fn power_to_db(power: f64) -> f64 {
    10.0 * power.log10()
}

/// Findet Lücken in fortlaufend übergebenen Samples (interleaved).
pub struct GapFinder {
    samples_per_block: usize,
    samples_per_second: f64,
    /// Schwelle als mittleres Quadrat, erspart Wurzel und Logarithmus.
    threshold_power: f64,
    min_gap_s: f64,
    sum: f64,
    in_block: usize,
    /// Samples in abgeschlossenen Blöcken.
    position: u64,
    silent_since: Option<u64>,
    gaps: Vec<Gap>,
}

impl GapFinder {
    pub fn new(channels: u16, sr: u32, block_ms: u32, threshold_db: f64, min_gap_s: f64) -> Self {
        let frames = (sr as usize * block_ms as usize / 1000).max(1);
        Self {
            samples_per_block: frames * channels as usize,
            samples_per_second: sr as f64 * channels as f64,
            threshold_power: db_to_power(threshold_db),
            min_gap_s,
            sum: 0.0,
            in_block: 0,
            position: 0,
            silent_since: None,
            gaps: Vec::new(),
        }
    }

    pub fn push(&mut self, samples: &[f32]) {
        for &sample in samples {
            self.sum += f64::from(sample) * f64::from(sample);
            self.in_block += 1;
            if self.in_block == self.samples_per_block {
                self.close_block();
            }
        }
    }

    /// Schließt die Analyse ab und liefert die Lücken sowie die Gesamtdauer.
    pub fn finish(mut self) -> (Vec<Gap>, f64) {
        if self.in_block > 0 {
            self.close_block();
        }
        self.close_gap();
        let total_s = self.position as f64 / self.samples_per_second;
        (self.gaps, total_s)
    }

    fn close_block(&mut self) {
        if self.sum / (self.in_block as f64) < self.threshold_power {
            self.silent_since.get_or_insert(self.position);
        } else {
            self.close_gap();
        }
        self.position += self.in_block as u64;
        self.in_block = 0;
        self.sum = 0.0;
    }

    fn close_gap(&mut self) {
        if let Some(start) = self.silent_since.take() {
            let gap = Gap {
                start_s: start as f64 / self.samples_per_second,
                end_s: self.position as f64 / self.samples_per_second,
            };
            if gap.end_s - gap.start_s >= self.min_gap_s {
                self.gaps.push(gap);
            }
        }
    }
}

/// Findet Lücken in einer vollständig vorliegenden Aufnahme.
pub fn find_gaps(
    samples: &[f32],
    channels: u16,
    sr: u32,
    threshold_db: f64,
    min_gap_s: f64,
) -> Vec<Gap> {
    let mut finder = GapFinder::new(channels, sr, 50, threshold_db, min_gap_s);
    finder.push(samples);
    finder.finish().0
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 48_000;

    /// Baut ein Stereosignal aus Abschnitten `(Dauer, Amplitude)`.
    fn signal(parts: &[(f64, f32)]) -> Vec<f32> {
        let mut out = Vec::new();
        for &(seconds, amplitude) in parts {
            for n in 0..(seconds * SR as f64) as usize {
                let phase = n as f32 * 440.0 * std::f32::consts::TAU / SR as f32;
                out.extend([amplitude * phase.sin(); 2]);
            }
        }
        out
    }

    fn gaps(samples: &[f32]) -> Vec<Gap> {
        find_gaps(samples, 2, SR, -45.0, 2.0)
    }

    #[test]
    fn finds_one_gap_between_tones() {
        let found = gaps(&signal(&[(5.0, 0.5), (3.0, 0.0), (5.0, 0.5)]));
        assert_eq!(found.len(), 1);
        assert!((found[0].start_s - 5.0).abs() <= 0.05, "{found:?}");
        assert!((found[0].end_s - 8.0).abs() <= 0.05, "{found:?}");
    }

    #[test]
    fn ignores_short_pause() {
        assert!(gaps(&signal(&[(3.0, 0.5), (0.5, 0.0), (3.0, 0.5)])).is_empty());
    }

    #[test]
    fn threshold_separates_quiet_music_from_noise() {
        // Sinus mit Amplitude A hat RMS = A / sqrt(2), also 3 dB weniger.
        let at = |db: f32| 10f32.powf((db + 3.01) / 20.0);
        assert!(gaps(&signal(&[(3.0, at(-40.0))])).is_empty());
        assert_eq!(gaps(&signal(&[(3.0, at(-50.0))])).len(), 1);
    }

    #[test]
    fn handles_silence_only_and_empty_input() {
        let found = gaps(&signal(&[(4.0, 0.0)]));
        assert_eq!(
            found,
            [Gap {
                start_s: 0.0,
                end_s: 4.0
            }]
        );
        assert!(gaps(&[]).is_empty());
    }

    #[test]
    fn finds_gaps_at_both_ends() {
        let found = gaps(&signal(&[(3.0, 0.0), (4.0, 0.5), (3.0, 0.0)]));
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].start_s, 0.0);
        assert_eq!(found[1].end_s, 10.0);
    }

    #[test]
    fn chunk_size_does_not_matter() {
        let samples = signal(&[(1.0, 0.5), (2.5, 0.0), (1.013, 0.5)]);
        let run = |size: usize| {
            let mut finder = GapFinder::new(2, SR, 50, -45.0, 2.0);
            samples.chunks(size).for_each(|chunk| finder.push(chunk));
            finder.finish()
        };
        let whole = run(samples.len());
        assert_eq!(whole.0.len(), 1);
        assert_eq!(run(7), whole);
        assert_eq!(run(4801), whole);
    }
}
