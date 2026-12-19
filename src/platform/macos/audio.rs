//! Platzhalter für die Aufnahme über Core Audio Process Taps.

use std::collections::VecDeque;

use anyhow::{Result, bail};

/// Laufender Mitschnitt, f32 Stereo. Darf nur in dem Thread benutzt werden, der
/// ihn geöffnet hat.
pub struct LoopbackStream {
    pub sample_rate: u32,
}

impl LoopbackStream {
    /// Hört alles mit, was der Rechner ausgibt.
    pub fn open() -> Result<Self> {
        // TODO Schritt 3
        bail!("Die Aufnahme ist unter macOS noch nicht umgesetzt")
    }

    /// Hört nur die Anwendung mit dem Prozess `pid` mit.
    pub fn open_app(_pid: u32) -> Result<Self> {
        // TODO Schritt 5
        bail!("Die Aufnahme einzelner Anwendungen ist unter macOS noch nicht umgesetzt")
    }

    /// Hängt alle bereitstehenden Pakete an `out` an und liefert deren Anzahl.
    pub fn read_available(&self, _out: &mut VecDeque<u8>) -> Result<usize> {
        // TODO Schritt 3
        bail!("Die Aufnahme ist unter macOS noch nicht umgesetzt")
    }
}
