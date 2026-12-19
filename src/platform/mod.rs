//! Alles, was vom Betriebssystem abhängt. Jede Plattform stellt dieselben
//! Namen bereit, der übrige Code kennt keine Unterschiede:
//!
//! - Ton: `LoopbackStream`, `init_thread`
//! - Titel und Cover: `TitleSource`
//! - Anwendungen: `processes`, `with_audio`, `normalize`, `display_name`
//! - Sonstiges: `local_timestamp`, `hide_console`, `open_folder`,
//!   `ensure_console`, `detach_console`, `FFMPEG_INSTALL`

use std::collections::BTreeSet;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
pub use self::macos::*;
#[cfg(windows)]
pub use self::windows::*;

#[cfg(not(any(windows, target_os = "macos")))]
compile_error!("Unterstützt werden nur Windows und macOS.");

/// Liefert die Anwendungen, die gerade aufgenommen werden. Leer heißt: alle.
pub type Selection = Box<dyn Fn() -> BTreeSet<String> + Send>;
