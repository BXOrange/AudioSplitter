//! Nimmt 5 s per Loopback auf und zeigt, was ankommt.
//! Einmal mit und einmal ohne laufende Wiedergabe starten.

use std::{
    collections::VecDeque,
    thread,
    time::{Duration, Instant},
};

use audio_splitter::recorder::{CHANNELS, LoopbackStream};

fn main() -> anyhow::Result<()> {
    let stream = LoopbackStream::open()?;
    let mut bytes = VecDeque::new();
    let mut packets = 0;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        packets += stream.read_available(&mut bytes)?;
        thread::sleep(Duration::from_millis(10));
    }
    let bytes: Vec<u8> = bytes.into();
    let peak = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b).abs())
        .fold(0.0f32, f32::max);
    let frames = bytes.len() / 4 / CHANNELS as usize;
    println!("Format:  f32, {CHANNELS} Kanäle, {} Hz", stream.sample_rate);
    println!("Pakete:  {packets}");
    println!(
        "Dauer:   {:.2} s von 5 s",
        frames as f64 / stream.sample_rate as f64
    );
    println!("Spitze:  {:.1} dBFS", 20.0 * peak.log10());
    Ok(())
}
