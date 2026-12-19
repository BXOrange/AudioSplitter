//! Titel und Cover aus der Windows-Mediensteuerung (SMTC).

use std::{
    cell::RefCell,
    collections::BTreeSet,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use anyhow::Result;
use windows::{
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as SessionManager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
    },
    Storage::Streams::{Buffer, DataReader, IRandomAccessStreamReference, InputStreamOptions},
    core::HSTRING,
};
use windows_future::AsyncStatus;

use crate::{
    apps::{self, Process},
    cover::Cover,
    metadata::{MetadataSource, NowPlaying},
    platform::Selection,
    tagger::TrackInfo,
};

/// Ein hängendes Bild darf die Titelabfrage nicht aufhalten.
const COVER_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_COVER_BYTES: u64 = 10_000_000;

pub struct TitleSource {
    manager: SessionManager,
    /// Anwendungen, die aufgenommen werden. Leer heißt: alle.
    selected: Selection,
    /// Zuletzt gelesene Bilddaten und das daraus erzeugte Cover.
    last_cover: RefCell<(Vec<u8>, Option<Arc<Cover>>)>,
}

impl TitleSource {
    /// Der aufrufende Thread muss COM initialisiert haben.
    pub fn new(selected: Selection) -> Result<Self> {
        let manager = SessionManager::RequestAsync()?.join()?;
        Ok(Self {
            manager,
            selected,
            last_cover: RefCell::default(),
        })
    }

    fn cover(&self, thumbnail: &IRandomAccessStreamReference) -> Option<Arc<Cover>> {
        let data = read_stream(thumbnail)?;
        let mut last = self.last_cover.borrow_mut();
        if last.0 != data {
            *last = (data.clone(), Cover::new(data).map(Arc::new));
        }
        last.1.clone()
    }

    /// Laufende Wiedergabe, die zu den gewählten Anwendungen passt.
    fn session(&self) -> Option<Session> {
        let selected = (self.selected)();
        if selected.is_empty() {
            return self.manager.GetCurrentSession().ok().filter(is_playing);
        }
        let running = apps::processes().ok()?;
        let mut unknown = None;
        for session in self.manager.GetSessions().ok()? {
            if !is_playing(&session) {
                continue;
            }
            let Ok(id) = session.SourceAppUserModelId() else {
                continue;
            };
            match owner(&id.to_string_lossy(), &selected, &running) {
                Owner::Selected => return Some(session),
                Owner::Unknown => unknown = unknown.or(Some(session)),
                Owner::Other => {}
            }
        }
        unknown
    }
}

fn read_stream(reference: &IRandomAccessStreamReference) -> Option<Vec<u8>> {
    let deadline = Instant::now() + COVER_TIMEOUT;
    let opening = reference.OpenReadAsync().ok()?;
    wait(deadline, || opening.Status())?;
    let stream = opening.GetResults().ok()?;
    let size = stream.Size().ok().filter(|&size| size <= MAX_COVER_BYTES)? as u32;
    let mut data = Vec::new();
    // Ein Aufruf darf weniger liefern als angefordert.
    while data.len() < size as usize {
        let missing = size - data.len() as u32;
        let buffer = Buffer::Create(missing).ok()?;
        let reading = stream
            .ReadAsync(&buffer, missing, InputStreamOptions::None)
            .ok()?;
        wait(deadline, || reading.Status())?;
        let buffer = reading.GetResults().ok()?;
        let mut chunk = vec![0; buffer.Length().ok()? as usize];
        if chunk.is_empty() {
            return None;
        }
        DataReader::FromBuffer(&buffer)
            .ok()?
            .ReadBytes(&mut chunk)
            .ok()?;
        data.extend(chunk);
    }
    Some(data)
}

/// Wartet auf das Ende eines Windows-Aufrufs, höchstens bis `deadline`.
fn wait(deadline: Instant, status: impl Fn() -> windows::core::Result<AsyncStatus>) -> Option<()> {
    loop {
        match status().ok()? {
            AsyncStatus::Completed => return Some(()),
            AsyncStatus::Started if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(5));
            }
            _ => return None,
        }
    }
}

/// Eine pausierte App meldet ihren Titel weiter, er gehört aber nicht zur Aufnahme.
fn is_playing(session: &Session) -> bool {
    let status = session
        .GetPlaybackInfo()
        .and_then(|info| info.PlaybackStatus());
    status == Ok(PlaybackStatus::Playing)
}

#[derive(Debug, PartialEq)]
enum Owner {
    Selected,
    /// Gehört zu einer laufenden, nicht gewählten Anwendung.
    Other,
    /// Die Kennung verrät das Programm nicht, etwa bei Firefox.
    Unknown,
}

/// Ordnet die Kennung einer Wiedergabe einem Programm zu. Üblich sind
/// `Spotify.exe`, `Chrome`, `Paket_abc!Spotify` oder ein Pfad zur Programmdatei.
fn owner(id: &str, selected: &BTreeSet<String>, running: &[Process]) -> Owner {
    let name = id.rsplit(['!', '\\']).next().unwrap_or(id);
    let short = name.split('.').next().unwrap_or(name);
    let names = [apps::normalize(name), apps::normalize(short)];
    if names.iter().any(|name| selected.contains(name)) {
        Owner::Selected
    } else if running.iter().any(|process| names.contains(&process.name)) {
        Owner::Other
    } else {
        Owner::Unknown
    }
}

impl MetadataSource for TitleSource {
    fn current(&self) -> Option<NowPlaying> {
        let session = self.session()?;
        let properties = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
        let text = |value: windows::core::Result<HSTRING>| {
            let value = value.ok()?.to_string_lossy().trim().to_owned();
            (!value.is_empty()).then_some(value)
        };
        let track = TrackInfo {
            title: text(properties.Title())?,
            artist: text(properties.Artist()),
            album: text(properties.AlbumTitle()),
        };
        let thumbnail = properties.Thumbnail().ok();
        Some(NowPlaying {
            track,
            cover: thumbnail.and_then(|thumbnail| self.cover(&thumbnail)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_is_matched_to_the_program() {
        let selected = ["spotify.exe".to_owned(), "msedge.exe".to_owned()].into();
        let running = ["spotify.exe", "msedge.exe", "chrome.exe"].map(|name| Process {
            pid: 1,
            parent: 0,
            name: name.into(),
        });
        let owner = |id| owner(id, &selected, &running);
        assert_eq!(owner("Spotify.exe"), Owner::Selected);
        assert_eq!(
            owner("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"),
            Owner::Selected
        );
        assert_eq!(owner(r"C:\Programme\Spotify\Spotify.exe"), Owner::Selected);
        assert_eq!(owner("MSEdge"), Owner::Selected);
        assert_eq!(owner("Chrome"), Owner::Other);
        assert_eq!(owner("Chrome._crx_abc"), Owner::Other);
        assert_eq!(owner("308046B0AF4A39CB"), Owner::Unknown);
    }
}
