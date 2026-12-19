//! Führt mehrere gleichzeitig laufende Streams zu einem zusammen und füllt
//! Pausen ohne Pakete mit Nullen.

use std::{collections::VecDeque, time::Duration};

/// So lange ohne Pakete gilt die Wiedergabe als angehalten.
const IDLE_AFTER: Duration = Duration::from_millis(200);
const PADDING_MARGIN: Duration = Duration::from_millis(100);

struct Lane {
    id: u32,
    /// Noch nicht ausgegebene Samples ab der gemeinsamen Position.
    pending: VecDeque<f32>,
    last_packet: Duration,
}

/// Alle Zeiten zählen ab Beginn der Aufnahme.
pub struct Mixer {
    channels: usize,
    sr: u32,
    /// Bereits ausgegebene Frames.
    position: u64,
    lanes: Vec<Lane>,
}

impl Mixer {
    pub fn new(channels: u16, sr: u32) -> Self {
        Self {
            channels: channels.into(),
            sr,
            position: 0,
            lanes: Vec::new(),
        }
    }

    pub fn position(&self) -> u64 {
        self.position
    }

    /// Nimmt einen Stream auf, der erst ab jetzt Samples liefert.
    pub fn add(&mut self, id: u32, now: Duration) {
        let missing = padding_frames(now, self.position, self.sr) as usize;
        self.lanes.push(Lane {
            id,
            pending: vec![0.0; missing * self.channels].into(),
            last_packet: now,
        });
    }

    pub fn remove(&mut self, id: u32) {
        self.lanes.retain(|lane| lane.id != id);
    }

    pub fn push(&mut self, id: u32, samples: &[f32], now: Duration) {
        if samples.is_empty() {
            return;
        }
        if let Some(lane) = self.lanes.iter_mut().find(|lane| lane.id == id) {
            lane.pending.extend(samples);
            lane.last_packet = now;
        }
    }

    /// Liefert die Summe aller Streams, soweit sie für alle vorliegt.
    pub fn advance(&mut self, now: Duration) -> Vec<f32> {
        for lane in &mut self.lanes {
            // Nur bei echtem Ausbleiben auffüllen. Eine leicht abweichende
            // Geräteuhr darf keine Nullen mitten in die Musik setzen.
            if now.saturating_sub(lane.last_packet) >= IDLE_AFTER {
                let end = self.position + (lane.pending.len() / self.channels) as u64;
                let missing = padding_frames(now, end, self.sr) as usize * self.channels;
                lane.pending.resize(lane.pending.len() + missing, 0.0);
            }
        }
        let available = self.lanes.iter().map(|lane| lane.pending.len()).min();
        let len = available.unwrap_or_else(|| {
            padding_frames(now, self.position, self.sr) as usize * self.channels
        });
        let mut mixed = vec![0.0; len];
        for lane in &mut self.lanes {
            for (sum, sample) in mixed.iter_mut().zip(lane.pending.drain(..len)) {
                *sum += sample;
            }
        }
        self.position += (len / self.channels) as u64;
        mixed
    }
}

/// Anzahl Frames, die ab `position` bis kurz vor die aktuelle Zeit fehlen. Der
/// Abstand lässt Raum für Pakete, die gleich noch eintreffen.
fn padding_frames(now: Duration, position: u64, sr: u32) -> u64 {
    let target = now.saturating_sub(PADDING_MARGIN).as_secs_f64() * f64::from(sr);
    (target as u64).saturating_sub(position)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 1_000;

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn single_stream_passes_through() {
        let mut mixer = Mixer::new(2, SR);
        mixer.add(0, ms(0));
        mixer.push(0, &[0.1, 0.2, 0.3, 0.4], ms(10));
        assert_eq!(mixer.advance(ms(10)), [0.1, 0.2, 0.3, 0.4]);
        assert_eq!(mixer.position(), 2);
        assert!(mixer.advance(ms(20)).is_empty());
    }

    #[test]
    fn missing_packets_become_silence() {
        let mut mixer = Mixer::new(1, SR);
        mixer.add(0, ms(0));
        mixer.push(0, &[0.5; 100], ms(100));
        assert_eq!(mixer.advance(ms(100)).len(), 100);
        // Kurze Verzögerung: noch nichts einfügen.
        assert!(mixer.advance(ms(290)).is_empty());
        assert_eq!(mixer.advance(ms(1_000)), [0.0; 800]);
    }

    #[test]
    fn streams_are_summed_once_both_are_available() {
        let mut mixer = Mixer::new(1, SR);
        mixer.add(1, ms(0));
        mixer.add(2, ms(0));
        mixer.push(1, &[0.25; 30], ms(30));
        mixer.push(2, &[0.5; 20], ms(30));
        assert_eq!(mixer.advance(ms(30)), [0.75; 20]);
        mixer.push(2, &[0.5; 10], ms(40));
        assert_eq!(mixer.advance(ms(40)), [0.75; 10]);
    }

    #[test]
    fn silent_stream_does_not_block_the_others() {
        let mut mixer = Mixer::new(1, SR);
        mixer.add(1, ms(0));
        mixer.add(2, ms(0));
        mixer.push(1, &[0.25; 1_000], ms(1_000));
        assert_eq!(mixer.advance(ms(1_000)), [0.25; 900]);
    }

    #[test]
    fn streams_may_come_and_go() {
        let mut mixer = Mixer::new(1, SR);
        assert_eq!(mixer.advance(ms(1_000)), [0.0; 900]);
        mixer.add(1, ms(2_000));
        mixer.push(1, &[0.5; 10], ms(2_000));
        let mixed = mixer.advance(ms(2_000));
        assert_eq!(mixed.len(), 1_010);
        assert_eq!(mixed[1_000..], [0.5; 10]);
        mixer.remove(1);
        assert_eq!(mixer.advance(ms(3_000)), [0.0; 990]);
        assert_eq!(mixer.position(), 2_900);
    }
}
