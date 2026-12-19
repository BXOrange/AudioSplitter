//! WASAPI-Loopback: nimmt auf, was das Standard-Ausgabegerät abspielt.

use std::collections::VecDeque;

use anyhow::{Context, Result};
use wasapi::{AudioCaptureClient, AudioClient, Direction, SampleType, StreamMode, WaveFormat};

use super::init_thread;
use crate::{
    recorder::{APP_SAMPLE_RATE, CHANNELS},
    tr,
};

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
        init_thread()?;
        // Render-Gerät plus Capture-Stream ergibt Loopback. Der Stream folgt
        // einem Wechsel des Standardgeräts.
        let client = AudioClient::new_default_device_client(Direction::Render).context(tr!(
            "No default output device found",
            "Kein Standard-Ausgabegerät gefunden"
        ))?;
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
            .context(tr!(
                "Cannot open the loopback stream",
                "Loopback-Stream kann nicht geöffnet werden"
            ))?;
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
        init_thread()?;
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
