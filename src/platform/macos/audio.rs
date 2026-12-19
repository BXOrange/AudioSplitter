//! Platzhalter für die Aufnahme über Core Audio Process Taps.

use std::collections::VecDeque;

use anyhow::{Result, bail};

use crate::tr;

/// Laufender Mitschnitt, f32 Stereo. Darf nur in dem Thread benutzt werden, der
/// ihn geöffnet hat.
pub struct LoopbackStream {
    pub sample_rate: u32,
}

impl LoopbackStream {
    /// Hört alles mit, was der Rechner ausgibt.
    pub fn open() -> Result<Self> {
        // TODO step 3
        bail!(tr!(
            "Recording is not implemented on macOS yet",
            "Die Aufnahme ist unter macOS noch nicht umgesetzt"
        ))
    }

    /// Hört nur die Anwendung mit dem Prozess `pid` mit.
    pub fn open_app(_pid: u32) -> Result<Self> {
        // TODO step 5
        bail!(tr!(
            "Recording single applications is not implemented on macOS yet",
            "Die Aufnahme einzelner Anwendungen ist unter macOS noch nicht umgesetzt"
        ))
    }

    /// Hängt alle bereitstehenden Pakete an `out` an und liefert deren Anzahl.
    pub fn read_available(&self, _out: &mut VecDeque<u8>) -> Result<usize> {
        // TODO step 3
        bail!(tr!(
            "Recording is not implemented on macOS yet",
            "Die Aufnahme ist unter macOS noch nicht umgesetzt"
        ))
    }
}
