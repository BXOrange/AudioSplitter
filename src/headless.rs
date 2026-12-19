//! Betrieb ohne Fenster: sofort scharf, Meldungen auf der Konsole.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use anyhow::{Result, bail};
use audio_splitter::engine::{Engine, HistoryEntry, Outcome, Phase, Status, clock};
use windows::Win32::System::Console::AllocConsole;

const REFRESH: Duration = Duration::from_millis(100);

/// Öffnet eine Konsole, falls keine da ist, etwa beim Start über eine
/// Verknüpfung. Sonst liefe die Aufnahme unsichtbar und ohne Strg+C.
pub fn ensure_console() {
    // Schlägt fehl, wenn schon eine Konsole vorhanden ist. Dann ist nichts zu tun.
    let _ = unsafe { AllocConsole() };
}

pub fn run(mut engine: Engine) -> Result<()> {
    let stop = Arc::new(AtomicBool::new(false));
    let handler_stop = stop.clone();
    ctrlc::set_handler(move || {
        // Das zweite Strg+C bricht sofort ab, die Rohdatei bleibt erhalten.
        if handler_stop.swap(true, Ordering::Relaxed) {
            std::process::exit(130);
        }
    })?;

    println!("Zielordner: {}", engine.out_dir().display());
    println!("Strg+C beendet. Ein laufendes Stück wird noch gespeichert.");
    engine.arm();
    let mut shown = Status::default();
    while engine.is_running() && !stop.load(Ordering::Relaxed) {
        report(&mut shown, engine.status());
        thread::sleep(REFRESH);
    }
    let stopped = stop.load(Ordering::Relaxed);
    if stopped {
        println!("Wird beendet ...");
    }
    engine.shutdown();
    let status = engine.status();
    if !stopped && let Some(error) = status.error {
        bail!(error);
    }
    report(&mut shown, status);
    Ok(())
}

/// Meldet, was sich seit dem letzten Aufruf geändert hat.
fn report(shown: &mut Status, status: Status) {
    if status.error != shown.error
        && let Some(error) = &status.error
    {
        eprintln!("Fehler: {error}");
    }
    let new = status.completed - shown.completed;
    for entry in &status.history[status.history.len().saturating_sub(new)..] {
        println!("{}", describe(entry));
    }
    if status.phase != shown.phase {
        match status.phase {
            Phase::Off => {}
            Phase::Waiting => println!("Wartet auf Ton."),
            Phase::Recording => println!("Nimmt auf."),
        }
    }
    *shown = status;
}

fn describe(entry: &HistoryEntry) -> String {
    let time = clock(entry.seconds);
    match &entry.outcome {
        Outcome::Saved(path) => format!("Gespeichert ({time}): {}", path.display()),
        Outcome::TooShort => format!("Zu kurz, verworfen ({time})."),
        Outcome::Failed(err) => format!("Nicht gespeichert ({time}): {err}"),
    }
}
