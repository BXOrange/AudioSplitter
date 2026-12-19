//! WASAPI-Loopback: liest mit, was das Standard-Ausgabegerät abspielt.

use std::collections::VecDeque;

use anyhow::{Context, Result};
use wasapi::{AudioCaptureClient, AudioClient, Direction, SampleType, StreamMode, WaveFormat};

pub const CHANNELS: u16 = 2;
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

impl Drop for LoopbackStream {
    fn drop(&mut self) {
        let _ = self.client.stop_stream();
    }
}
