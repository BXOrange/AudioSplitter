//! Platzhalter für laufende Anwendungen und ihre Tonausgabe.

use std::collections::BTreeSet;

use anyhow::{Result, bail};

use crate::apps::Process;

/// Einheitliche Schreibweise für den Vergleich.
pub fn normalize(name: &str) -> String {
    // TODO Schritt 5: voraussichtlich Bundle-IDs
    name.trim().to_lowercase()
}

/// Name für die Anzeige.
pub fn display_name(name: &str) -> &str {
    name
}

/// Alle laufenden Prozesse.
pub fn processes() -> Result<Vec<Process>> {
    // TODO Schritt 5
    bail!("Die Auswahl von Anwendungen ist unter macOS noch nicht umgesetzt")
}

/// Programme, die Ton ausgeben.
pub fn with_audio() -> Result<BTreeSet<String>> {
    // TODO Schritt 5
    bail!("Die Auswahl von Anwendungen ist unter macOS noch nicht umgesetzt")
}
