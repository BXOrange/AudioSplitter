//! Titel aus der Windows-Mediensteuerung (SMTC) und ihre Zuordnung zu Segmenten.

use std::{
    cell::RefCell,
    collections::BTreeSet,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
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
    splitter::Segment,
    tagger::TrackInfo,
};

/// Ein hängendes Bild darf die Titelabfrage nicht aufhalten.
const COVER_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_COVER_BYTES: u64 = 10_000_000;

/// Was gerade läuft.
#[derive(Debug, Clone, PartialEq)]
pub struct NowPlaying {
    pub track: TrackInfo,
    pub cover: Option<Arc<Cover>>,
}

pub trait MetadataSource {
    /// Titel der laufenden Wiedergabe. Fehler und fehlende Sessions ergeben `None`.
    fn current(&self) -> Option<NowPlaying>;
}

type Selection = Box<dyn Fn() -> BTreeSet<String> + Send>;

pub struct SmtcSource {
    manager: SessionManager,
    /// Anwendungen, die aufgenommen werden. Leer heißt: alle.
    selected: Selection,
    /// Zuletzt gelesene Bilddaten und das daraus erzeugte Cover.
    last_cover: RefCell<(Vec<u8>, Option<Arc<Cover>>)>,
}

impl SmtcSource {
    /// Der aufrufende Thread muss COM initialisiert haben.
    pub fn new(selected: Selection) -> windows::core::Result<Self> {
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

impl MetadataSource for SmtcSource {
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Entry {
    at_s: f64,
    track: Option<TrackInfo>,
    /// Bilder liegen nur im Speicher.
    #[serde(skip)]
    cover: Option<Arc<Cover>>,
}

/// Titelwechsel mit ihrer Position in der Aufnahme.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Timeline(Vec<Entry>);

impl Timeline {
    /// Fragt die Quelle ab und vermerkt den Titel, falls er sich geändert hat.
    pub fn poll(&mut self, at_s: f64, source: &impl MetadataSource) {
        self.record_playing(at_s, source.current());
    }

    pub fn record_playing(&mut self, at_s: f64, playing: Option<NowPlaying>) {
        let (track, cover) = match playing {
            Some(playing) => (Some(playing.track), playing.cover),
            None => (None, None),
        };
        let entry = Entry { at_s, track, cover };
        let changed = |last: &Entry| last.track != entry.track || last.cover != entry.cover;
        if self.0.last().is_none_or(changed) {
            self.0.push(entry);
        }
    }

    pub fn record(&mut self, at_s: f64, track: Option<TrackInfo>) {
        self.record_playing(at_s, track.map(|track| NowPlaying { track, cover: None }));
    }

    /// Zuletzt gemeldeter Titel, sofern noch etwas läuft.
    pub fn latest(&self) -> Option<&TrackInfo> {
        self.0.last()?.track.as_ref()
    }

    /// Bild, das gerade gemeldet wird.
    pub fn latest_cover(&self) -> Option<&Arc<Cover>> {
        self.0.last()?.cover.as_ref()
    }

    /// Verwirft alles, was vor `at_s` endete, samt Bildern.
    pub fn forget_before(&mut self, at_s: f64) {
        let started = self.0.iter().take_while(|entry| entry.at_s <= at_s).count();
        self.0.drain(..started.saturating_sub(1));
    }

    /// Einträge mit der Dauer ihrer Überlappung mit dem Segment.
    fn overlapping(&self, segment: &Segment) -> impl Iterator<Item = (&Entry, f64)> {
        self.0.iter().enumerate().filter_map(move |(i, entry)| {
            let until = self.0.get(i + 1).map_or(f64::INFINITY, |next| next.at_s);
            let overlap = until.min(segment.end_s) - entry.at_s.max(segment.start_s);
            (overlap > 0.0).then_some((entry, overlap))
        })
    }

    /// Erstes Bild, das im Segment zu `track` gemeldet wurde. Viele Apps zeigen
    /// nach einem Titelwechsel kurz noch das Bild des vorherigen Stücks, deshalb
    /// zählt `previous` nur, wenn kein anderes kam.
    fn cover(
        &self,
        segment: &Segment,
        track: &TrackInfo,
        previous: Option<&Arc<Cover>>,
    ) -> Option<Arc<Cover>> {
        let covers = || {
            self.overlapping(segment)
                .filter(|(entry, _)| entry.track.as_ref() == Some(track))
                .filter_map(|(entry, _)| entry.cover.as_ref())
        };
        covers()
            .find(|&cover| Some(cover) != previous)
            .or_else(|| covers().next())
            .cloned()
    }

    /// Titel mit der längsten Überlappung im Segment.
    fn dominant(&self, segment: &Segment) -> Option<&TrackInfo> {
        let mut totals: Vec<(&TrackInfo, f64)> = Vec::new();
        for (entry, overlap) in self.overlapping(segment) {
            let Some(track) = &entry.track else {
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
    previous: Option<NowPlaying>,
}

impl TitleAssigner {
    /// `None` heißt: Fallback-Namen verwenden, weil kein Titel bekannt ist oder
    /// er sich seit dem letzten Segment nicht geändert hat (dann stammt er
    /// vermutlich nicht von diesem Stück).
    pub fn next(&mut self, segment: &Segment, timeline: &Timeline) -> Option<NowPlaying> {
        let track = timeline.dominant(segment)?;
        let previous = self.previous.as_ref();
        if previous.is_some_and(|previous| previous.track == *track) {
            return None;
        }
        let previous_cover = previous.and_then(|previous| previous.cover.as_ref());
        self.previous = Some(NowPlaying {
            track: track.clone(),
            cover: timeline.cover(segment, track, previous_cover),
        });
        self.previous.clone()
    }
}

/// Ordnet jedem Segment einen Titel zu, siehe [`TitleAssigner::next`].
pub fn assign_titles(segments: &[Segment], timeline: &Timeline) -> Vec<Option<TrackInfo>> {
    let mut titles = TitleAssigner::default();
    segments
        .iter()
        .map(|segment| Some(titles.next(segment, timeline)?.track))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::cover::tests::cover;

    /// Liefert bei jeder Abfrage den nächsten Titel, danach keinen mehr.
    struct FakeSource {
        titles: Vec<Option<&'static str>>,
        next: Cell<usize>,
    }

    impl MetadataSource for FakeSource {
        fn current(&self) -> Option<NowPlaying> {
            let i = self.next.replace(self.next.get() + 1);
            let title = self.titles.get(i).copied().flatten()?;
            Some(NowPlaying {
                track: TrackInfo::from_title(title),
                cover: None,
            })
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

    const RED: [u8; 3] = [200, 0, 0];
    const GREEN: [u8; 3] = [0, 200, 0];
    const BLUE: [u8; 3] = [0, 0, 200];

    /// Zeitleiste aus `(Zeit, Titel, Bildfarbe)`.
    fn with_covers(entries: &[(f64, &str, Option<[u8; 3]>)]) -> Timeline {
        let mut timeline = Timeline::default();
        for &(at_s, title, color) in entries {
            let playing = NowPlaying {
                track: TrackInfo::from_title(title),
                cover: color.map(|color| Arc::new(cover(color))),
            };
            timeline.record_playing(at_s, Some(playing));
        }
        timeline
    }

    /// Cover für zwei Segmente, 0 bis 20 s und 23 bis 43 s.
    fn covers(entries: &[(f64, &str, Option<[u8; 3]>)]) -> [Option<Cover>; 2] {
        let timeline = with_covers(entries);
        let mut titles = TitleAssigner::default();
        [0.0, 23.0].map(|start_s| {
            let segment = Segment {
                start_s,
                end_s: start_s + 20.0,
            };
            let playing = titles.next(&segment, &timeline)?;
            playing.cover.map(Arc::unwrap_or_clone)
        })
    }

    #[test]
    fn first_cover_of_a_segment_wins() {
        let found = covers(&[
            (0.0, "A", None),
            (1.0, "A", Some(RED)),
            (9.0, "A", Some(BLUE)),
            (22.0, "B", Some(GREEN)),
            (30.0, "B", Some(RED)),
        ]);
        assert_eq!(found, [Some(cover(RED)), Some(cover(GREEN))]);
    }

    #[test]
    fn leftover_cover_of_the_previous_track_is_skipped() {
        let found = covers(&[
            (0.0, "A", Some(RED)),
            (23.0, "B", Some(RED)),
            (24.0, "B", Some(GREEN)),
        ]);
        assert_eq!(found, [Some(cover(RED)), Some(cover(GREEN))]);
    }

    #[test]
    fn tracks_of_one_album_share_their_cover() {
        let found = covers(&[(0.0, "A", Some(RED)), (23.0, "B", Some(RED))]);
        assert_eq!(found, [Some(cover(RED)), Some(cover(RED))]);
    }

    #[test]
    fn covers_of_other_titles_are_ignored() {
        let found = covers(&[(0.0, "Werbung", Some(BLUE)), (3.0, "A", Some(RED))]);
        assert_eq!(found, [Some(cover(RED)), None]);
    }

    #[test]
    fn finished_entries_are_forgotten() {
        let mut timeline = with_covers(&[
            (0.0, "A", Some(RED)),
            (9.0, "A", Some(BLUE)),
            (22.0, "B", Some(GREEN)),
        ]);
        timeline.forget_before(20.0);
        // Was bei 20 s noch läuft, bleibt.
        assert_eq!(timeline.0.len(), 2);
        assert_eq!(timeline.0[0].at_s, 9.0);
        timeline.forget_before(0.0);
        assert_eq!(timeline.0.len(), 2);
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
