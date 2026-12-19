//! Platzhalter für Titel und Cover der laufenden Wiedergabe.

use anyhow::{Result, bail};

use crate::{
    metadata::{MetadataSource, NowPlaying},
    platform::Selection,
    tr,
};

pub struct TitleSource;

impl TitleSource {
    pub fn new(_selected: Selection) -> Result<Self> {
        // TODO step 4
        bail!(tr!(
            "not implemented on macOS yet",
            "unter macOS noch nicht umgesetzt"
        ))
    }
}

impl MetadataSource for TitleSource {
    fn current(&self) -> Option<NowPlaying> {
        // TODO step 4
        None
    }
}
