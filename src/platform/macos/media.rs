//! Platzhalter für Titel und Cover der laufenden Wiedergabe.

use anyhow::{Result, bail};

use crate::{
    metadata::{MetadataSource, NowPlaying},
    platform::Selection,
};

pub struct TitleSource;

impl TitleSource {
    pub fn new(_selected: Selection) -> Result<Self> {
        // TODO Schritt 4
        bail!("unter macOS noch nicht umgesetzt")
    }
}

impl MetadataSource for TitleSource {
    fn current(&self) -> Option<NowPlaying> {
        // TODO Schritt 4
        None
    }
}
