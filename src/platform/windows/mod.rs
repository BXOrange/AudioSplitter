//! Windows: WASAPI, Mediensteuerung (SMTC) und Win32.

mod audio;
mod media;
mod processes;

use std::{io, os::windows::process::CommandExt, path::Path, process::Command};

use anyhow::{Context, Result};
use windows::Win32::System::{
    Console::{AllocConsole, FreeConsole},
    SystemInformation::GetLocalTime,
};

pub use self::{
    audio::LoopbackStream,
    media::TitleSource,
    processes::{display_name, normalize, processes, with_audio},
};

use crate::tr;

/// Befehl, den die Fehlermeldung bei fehlendem ffmpeg nennt.
pub const FFMPEG_INSTALL: &str = "winget install Gyan.FFmpeg";

/// Initialisiert COM. Nötig in jedem Thread, der Ton, Titel oder Anwendungen abfragt.
pub fn init_thread() -> Result<()> {
    wasapi::initialize_mta().ok().context(tr!(
        "Cannot initialize COM",
        "COM kann nicht initialisiert werden"
    ))
}

/// Lokale Zeit, tauglich für Dateinamen: `2026-12-19 14-30-05`.
pub fn local_timestamp() -> String {
    let t = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}-{:02}-{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

/// Verhindert, dass aus der GUI heraus ein Konsolenfenster aufblitzt.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn hide_console(command: &mut Command) {
    command.creation_flags(CREATE_NO_WINDOW);
}

pub fn open_folder(folder: &Path) -> io::Result<()> {
    Command::new("explorer").arg(folder).spawn().map(drop)
}

/// Öffnet eine Konsole, falls keine da ist, etwa beim Start über eine
/// Verknüpfung. Sonst liefe die Aufnahme unsichtbar und ohne Strg+C.
pub fn ensure_console() {
    // Schlägt fehl, wenn schon eine Konsole vorhanden ist. Dann ist nichts zu tun.
    let _ = unsafe { AllocConsole() };
}

/// Löst das Programm vom Terminal, damit ein Strg+C dort nicht das Fenster
/// mitten in der Aufnahme beendet. Vor Windows 11 24H2 schließt das auch die
/// beim Doppelklick geöffnete Konsole.
pub fn detach_console() {
    // Ohne Konsole schlägt der Aufruf fehl. Dann ist nichts zu tun.
    let _ = unsafe { FreeConsole() };
}
