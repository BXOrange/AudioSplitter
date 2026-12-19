//! macOS: Platzhalter. Das Programm baut, kann aber noch nicht aufnehmen.
//! Ton und Anwendungen melden einen Fehler, den die Oberfläche anzeigt, Titel
//! nur auf der Konsole.
//!
//! # TODO
//!
//! Voraussetzung ist ein Mac mit macOS 14.2 oder neuer (Process Taps).
//!
//! ## 1. Grundlage prüfen
//! - [ ] Auf einem Mac bauen und linken, `cargo test` und clippy ausführen.
//!   Bisher ist nur `cargo clippy --target aarch64-apple-darwin` geprüft.
//! - [ ] Fenster, Ordnerauswahl und `--headless` samt Strg+C ausprobieren.
//! - [ ] `process` mit einer unter Windows aufgenommenen Rohdatei testen.
//!
//! ## 2. Machbarkeit klären (vor allem anderen)
//! - [ ] Probe für den Tap: `examples/loopback_probe.rs` zum Laufen bringen.
//! - [ ] Probe für die Titel: `mediaremote-adapter` auf der aktuellen
//!   macOS-Version testen. Danach entscheiden: Adapter, AppleScript für
//!   einzelne Apps oder nur Fallback-Namen.
//!
//! ## 3. Gesamten Ton aufnehmen (`audio.rs`)
//! - [ ] Process Tap für alle Prozesse anlegen, in ein Aggregate Device
//!   einbinden und per IOProc lesen (`objc2-core-audio`).
//! - [ ] Callback und `read_available` über einen Ringpuffer verbinden. Im
//!   Callback weder sperren noch Speicher anfordern.
//! - [ ] Format auf f32 Stereo bringen, Samplerate des Taps übernehmen.
//! - [ ] Wechsel des Ausgabegeräts als Fehler melden; `engine` öffnet neu.
//! - [ ] Tap, Aggregate Device und IOProc in `Drop` freigeben.
//! - [ ] Fehlende Berechtigung erkennen und verständlich melden. Ohne sie
//!   kommt vermutlich nur Stille an.
//! - [ ] Messen: Was kommt bei Stille und ohne laufende Wiedergabe an? Stimmt
//!   der Pegel auch bei Geräten mit mehreren Stereo-Ausgängen?
//!
//! ## 4. Titel und Cover (`media.rs`)
//! - [ ] `TitleSource` nach der Entscheidung aus Schritt 2 umsetzen.
//! - [ ] Angehaltene Wiedergabe ignorieren, Auswahl der Anwendungen beachten.
//! - [ ] Ein hängender Aufruf darf die Abfrage nicht blockieren (Zeitlimit).
//! - [ ] Texte anpassen, die Windows nennen: Kommentar zu `embed_cover` in
//!   `config.toml` und `Config::to_toml`.
//!
//! ## 5. Anwendungen wählen (`processes.rs`)
//! - [ ] Bezeichnung festlegen, voraussichtlich die Bundle-ID. `normalize`,
//!   `display_name` und das Beispiel in `config.toml` danach richten.
//! - [ ] `processes` und `with_audio` über die Prozessobjekte von Core Audio.
//! - [ ] Hilfsprozesse der App zuordnen. Safari gibt Ton über einen
//!   WebKit-Prozess aus, der nicht unter Safari hängt; `apps::roots` reicht
//!   dafür nicht. Ein Tap umfasst auch keine Kindprozesse.
//! - [ ] `LoopbackStream::open_app` mit allen Prozessen der App öffnen.
//!
//! ## 6. Ausliefern
//! - [ ] App-Bundle mit `Info.plist` (`NSAudioCaptureUsageDescription`,
//!   `LSMinimumSystemVersion` 14.2) und `.icns` aus `src/icon.rs`.
//! - [ ] `config.toml` und `out_dir` außerhalb des Bundles ablegen, etwa unter
//!   `~/Library/Application Support` und `~/Music` (`Config::locate`).
//! - [ ] ffmpeg auch unter `/opt/homebrew/bin` und `/usr/local/bin` suchen. Aus
//!   dem Finder gestartete Programme kennen den PATH der Shell nicht.
//! - [ ] Signieren, zum Weitergeben auch notarisieren.
//! - [ ] README um Installation und Berechtigung unter macOS ergänzen.

mod audio;
mod media;
mod processes;

use std::{io, path::Path, process::Command};

use anyhow::Result;

pub use self::{
    audio::LoopbackStream,
    media::TitleSource,
    processes::{display_name, normalize, processes, with_audio},
};

/// Befehl, den die Fehlermeldung bei fehlendem ffmpeg nennt.
pub const FFMPEG_INSTALL: &str = "brew install ffmpeg";

/// Core Audio braucht keine Vorbereitung pro Thread.
pub fn init_thread() -> Result<()> {
    Ok(())
}

/// Lokale Zeit, tauglich für Dateinamen: `2026-12-19 14-30-05`.
pub fn local_timestamp() -> String {
    // SAFETY: `tm` besteht aus Zahlen und einem Zeiger, für beides ist null
    // gültig. Die Zeiger gelten für die Dauer der Aufrufe.
    let t = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut t: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut t);
        t
    };
    format!(
        "{:04}-{:02}-{:02} {:02}-{:02}-{:02}",
        t.tm_year + 1900,
        t.tm_mon + 1,
        t.tm_mday,
        t.tm_hour,
        t.tm_min,
        t.tm_sec
    )
}

/// Unter macOS öffnen Kindprozesse kein Fenster.
pub fn hide_console(_command: &mut Command) {}

pub fn open_folder(folder: &Path) -> io::Result<()> {
    Command::new("open").arg(folder).status().map(drop)
}

/// Nur unter Windows nötig.
pub fn ensure_console() {}

/// Nur unter Windows nötig.
pub fn detach_console() {}
