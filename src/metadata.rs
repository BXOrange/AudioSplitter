//! Titel aus der Windows-Mediensteuerung (SMTC) und ihre Zuordnung zu Segmenten.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use windows::{
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as SessionManager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
    },
    core::HSTRING,
};

use crate::{
    apps::{self, Process},
    splitter::Segment,
    tagger::TrackInfo,
};

pub trait MetadataSource {
    /// Titel der laufenden Wiedergabe. Fehler und fehlende Sessions ergeben `None`.
    fn current(&self) -> Option<TrackInfo>;
}

type Selection = Box<dyn Fn() -> BTreeSet<String> + Send>;

pub struct SmtcSource {
    manager: SessionManager,
    /// Anwendungen, die aufgenommen werden. Leer heißt: alle.
    selected: Selection,
}

impl SmtcSource {
    /// Der aufrufende Thread muss COM initialisiert haben.
    pub fn new(selected: Selection) -> windows::core::Result<Self> {
        let manager = SessionManager::RequestAsync()?.join()?;
        Ok(Self { manager, selected })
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

impl MetadataSource for SmtcSource {
    fn current(&self) -> Option<TrackInfo> {
        let session = self.session()?;
        let properties = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
        let text = |value: windows::core::Result<HSTRING>| {
            let value = value.ok()?.to_string_lossy().trim().to_owned();
            (!value.is_empty()).then_some(value)
        };
        Some(TrackInfo {
            title: text(properties.Title())?,
            artist: text(properties.Artist()),
            album: text(properties.AlbumTitle()),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Entry {
    at_s: f64,
    track: Option<TrackInfo>,
}

/// Titelwechsel mit ihrer Position in der Aufnahme.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Timeline(Vec<Entry>);

impl Timeline {
    /// Fragt die Quelle ab und vermerkt den Titel, falls er sich geändert hat.
    pub fn poll(&mut self, at_s: f64, source: &impl MetadataSource) {
        self.record(at_s, source.current());
    }

    pub fn record(&mut self, at_s: f64, track: Option<TrackInfo>) {
        if self.0.last().is_none_or(|last| last.track != track) {
            self.0.push(Entry { at_s, track });
        }
    }

    /// Zuletzt gemeldeter Titel, sofern noch etwas läuft.
    pub fn latest(&self) -> Option<&TrackInfo> {
        self.0.last()?.track.as_ref()
    }

    /// Titel mit der längsten Überlappung im Segment.
    fn dominant(&self, segment: &Segment) -> Option<&TrackInfo> {
        let mut totals: Vec<(&TrackInfo, f64)> = Vec::new();
        for (i, entry) in self.0.iter().enumerate() {
            let until = self.0.get(i + 1).map_or(f64::INFINITY, |next| next.at_s);
            let overlap = until.min(segment.end_s) - entry.at_s.max(segment.start_s);
            let Some(track) = entry.track.as_ref().filter(|_| overlap > 0.0) else {
                continue;
            };
            match totals.iter_mut().find(|(known, _)| *known == track) {
                Some((_, total)) => *total += overlap,
                None => totals.push((track, overlap)),
            }
        }
        totals
            .into_iter()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(track, _)| track)
    }
}

/// Vergibt Titel an aufeinanderfolgende Segmente.
#[derive(Default)]
pub struct TitleAssigner {
    previous: Option<TrackInfo>,
}

impl TitleAssigner {
    /// `None` heißt: Fallback-Namen verwenden, weil kein Titel bekannt ist oder
    /// er sich seit dem letzten Segment nicht geändert hat (dann stammt er
    /// vermutlich nicht von diesem Stück).
    pub fn next(&mut self, segment: &Segment, timeline: &Timeline) -> Option<TrackInfo> {
        let track = timeline.dominant(segment)?;
        if self.previous.as_ref() == Some(track) {
            return None;
        }
        self.previous = Some(track.clone());
        self.previous.clone()
    }
}

/// Ordnet jedem Segment einen Titel zu, siehe [`TitleAssigner::next`].
pub fn assign_titles(segments: &[Segment], timeline: &Timeline) -> Vec<Option<TrackInfo>> {
    let mut titles = TitleAssigner::default();
    segments
        .iter()
        .map(|segment| titles.next(segment, timeline))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// Liefert bei jeder Abfrage den nächsten Titel, danach keinen mehr.
    struct FakeSource {
        titles: Vec<Option<&'static str>>,
        next: Cell<usize>,
    }

    impl MetadataSource for FakeSource {
        fn current(&self) -> Option<TrackInfo> {
            let i = self.next.replace(self.next.get() + 1);
            self.titles
                .get(i)
                .copied()
                .flatten()
                .map(TrackInfo::from_title)
        }
    }

    /// Fragt die Titel zu den angegebenen Zeiten ab und ordnet sie drei
    /// Segmenten zu je 20 s mit 3 s Abstand zu.
    fn assigned(polls: &[(f64, Option<&'static str>)]) -> Vec<Option<String>> {
        let source = FakeSource {
            titles: polls.iter().map(|poll| poll.1).collect(),
            next: Cell::new(0),
        };
        let mut timeline = Timeline::default();
        for &(at_s, _) in polls {
            timeline.poll(at_s, &source);
        }
        let segments = [0.0, 23.0, 46.0].map(|start_s| Segment {
            start_s,
            end_s: start_s + 20.0,
        });
        assign_titles(&segments, &timeline)
            .into_iter()
            .map(|track| track.map(|track| track.title))
            .collect()
    }

    fn titles(expected: [Option<&str>; 3]) -> Vec<Option<String>> {
        expected.map(|title| title.map(String::from)).to_vec()
    }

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

    #[test]
    fn follows_title_changes() {
        let found = assigned(&[(0.0, Some("A")), (22.0, Some("B")), (45.0, Some("C"))]);
        assert_eq!(found, titles([Some("A"), Some("B"), Some("C")]));
    }

    #[test]
    fn tolerates_late_titles() {
        let found = assigned(&[(2.0, Some("A")), (27.0, Some("B")), (50.0, Some("C"))]);
        assert_eq!(found, titles([Some("A"), Some("B"), Some("C")]));
    }

    #[test]
    fn no_session_means_fallback() {
        assert_eq!(assigned(&[]), titles([None; 3]));
        assert_eq!(assigned(&[(0.0, None)]), titles([None; 3]));
    }

    #[test]
    fn unchanged_title_is_not_reused() {
        let found = assigned(&[(0.0, Some("A")), (46.0, Some("B"))]);
        assert_eq!(found, titles([Some("A"), None, Some("B")]));
    }

    #[test]
    fn overlaps_of_the_same_title_add_up() {
        let found = assigned(&[
            (0.0, Some("A")),
            (6.0, Some("Werbung")),
            (14.0, Some("A")),
            (21.0, None),
        ]);
        assert_eq!(found, titles([Some("A"), None, None]));
    }

    #[test]
    fn only_changes_are_stored() {
        let mut timeline = Timeline::default();
        for at_s in [0.0, 0.5, 1.0] {
            timeline.record(at_s, Some(TrackInfo::from_title("A")));
        }
        assert_eq!(timeline.0.len(), 1);
    }
}
