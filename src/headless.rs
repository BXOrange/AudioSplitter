//! Betrieb ohne Fenster: sofort aktiv, Meldungen auf der Konsole.

use std::{
    collections::BTreeSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use anyhow::{Result, bail};
use audio_splitter::{
    apps::display_name,
    engine::{Engine, HistoryEntry, Outcome, Phase, Status, clock},
    tr,
};

const REFRESH: Duration = Duration::from_millis(100);

pub fn run(mut engine: Engine) -> Result<()> {
    let stop = Arc::new(AtomicBool::new(false));
    let handler_stop = stop.clone();
    ctrlc::set_handler(move || {
        // Das zweite Strg+C bricht sofort ab, die Rohdatei bleibt erhalten.
        if handler_stop.swap(true, Ordering::Relaxed) {
            std::process::exit(130);
        }
    })?;

    println!(
        "{}",
        tr!(
            "Output folder: {}",
            "Zielordner: {}",
            engine.out_dir().display()
        )
    );
    let apps = engine.config().apps;
    if !apps.is_empty() {
        println!(
            "{}",
            tr!(
                "Only these applications: {}",
                "Nur diese Anwendungen: {}",
                names(&apps)
            )
        );
    }
    println!(
        "{}",
        tr!(
            "Press Ctrl+C to quit. A track in progress is still saved.",
            "Strg+C beendet. Ein laufendes Stück wird noch gespeichert."
        )
    );
    engine.arm();
    let mut shown = Status::default();
    while engine.is_running() && !stop.load(Ordering::Relaxed) {
        report(&mut shown, engine.status());
        thread::sleep(REFRESH);
    }
    let stopped = stop.load(Ordering::Relaxed);
    if stopped {
        println!("{}", tr!("Stopping ...", "Wird beendet ..."));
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
        eprintln!("{}", tr!("Error: {error}", "Fehler: {error}"));
    }
    let new = status.completed - shown.completed;
    for entry in &status.history[status.history.len().saturating_sub(new)..] {
        println!("{}", describe(entry));
    }
    if status.active_apps != shown.active_apps && status.phase != Phase::Off {
        match names(&status.active_apps) {
            none if none.is_empty() => println!(
                "{}",
                tr!(
                    "None of the selected applications is running.",
                    "Keine der gewählten Anwendungen läuft."
                )
            ),
            names => println!("{}", tr!("Listening to: {names}", "Hört mit: {names}")),
        }
    }
    if status.phase != shown.phase {
        match status.phase {
            Phase::Off => {}
            Phase::Waiting => println!("{}", tr!("Waiting for sound.", "Wartet auf Ton.")),
            Phase::Recording => println!("{}", tr!("Recording.", "Nimmt auf.")),
        }
    }
    *shown = status;
}

fn names(apps: &BTreeSet<String>) -> String {
    let names: Vec<_> = apps.iter().map(|app| display_name(app)).collect();
    names.join(", ")
}

fn describe(entry: &HistoryEntry) -> String {
    let time = clock(entry.seconds);
    match &entry.outcome {
        Outcome::Saved(path) => tr!(
            "Saved ({time}): {}",
            "Gespeichert ({time}): {}",
            path.display()
        ),
        Outcome::TooShort => tr!(
            "Too short, discarded ({time}).",
            "Zu kurz, verworfen ({time})."
        ),
        Outcome::Failed(err) => tr!(
            "Not saved ({time}): {err}",
            "Nicht gespeichert ({time}): {err}"
        ),
    }
}
