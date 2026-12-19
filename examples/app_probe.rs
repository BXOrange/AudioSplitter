//! Hört eine einzelne Anwendung mit und zeigt je Sekunde, was ankommt.
//! Aufruf: cargo run --example app_probe -- <Programmname> <Sekunden>

use std::{
    collections::VecDeque,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use audio_splitter::{
    apps, platform,
    recorder::{CHANNELS, LoopbackStream, decode},
};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let name = apps::normalize(&args.next().context("Programmname fehlt")?);
    let seconds: u32 = args.next().context("Dauer fehlt")?.parse()?;
    platform::init_thread()?;
    println!("Mit Ton: {:?}", apps::with_audio()?);

    let running = apps::processes()?;
    let roots = apps::roots(&running, &[name.clone()].into());
    let pid = roots
        .first()
        .with_context(|| format!("{name} läuft nicht"))?
        .pid;
    let begin = Instant::now();
    let stream = LoopbackStream::open_app(pid)?;
    println!("{name} ({pid}) geöffnet in {:?}", begin.elapsed());
    for second in 1..=seconds {
        let mut bytes = VecDeque::new();
        let mut packets = 0;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(1) {
            packets += stream.read_available(&mut bytes)?;
            thread::sleep(Duration::from_millis(10));
        }
        let samples = decode(bytes.make_contiguous());
        let peak = samples.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
        let frames = samples.len() / CHANNELS as usize;
        println!(
            "{second:>2}: {packets:>3} Pakete, {frames:>5} Frames, Spitze {:.1} dBFS",
            20.0 * peak.log10()
        );
    }
    Ok(())
}
