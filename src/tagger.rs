//! Schreibt ID3-Tags und bildet gültige Dateinamen.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use id3::{
    Tag, TagLike, Version,
    frame::{Picture, PictureType},
};
use serde::{Deserialize, Serialize};

use crate::{cover::Cover, tr};

const MAX_STEM_CHARS: usize = 150;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackInfo {
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
}

impl TrackInfo {
    pub fn from_title(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            artist: None,
            album: None,
        }
    }

    /// Dateiname ohne Endung: `Interpret - Titel` oder nur `Titel`.
    pub fn file_stem(&self) -> String {
        match &self.artist {
            Some(artist) => sanitize(&format!("{artist} - {}", self.title)),
            None => sanitize(&self.title),
        }
    }
}

/// Alles, was in die Tags einer MP3 kommt.
pub struct Tags<'a> {
    pub track: &'a TrackInfo,
    pub number: u32,
    pub cover: Option<&'a Cover>,
}

pub fn write_tags(path: &Path, tags: &Tags) -> Result<()> {
    let track = tags.track;
    let mut tag = Tag::new();
    tag.set_title(&track.title);
    tag.set_track(tags.number);
    if let Some(artist) = &track.artist {
        tag.set_artist(artist);
    }
    if let Some(album) = &track.album {
        tag.set_album(album);
    }
    if let Some(cover) = tags.cover {
        tag.add_frame(Picture {
            mime_type: cover.mime.into(),
            picture_type: PictureType::CoverFront,
            description: String::new(),
            data: cover.data.clone(),
        });
    }
    // ID3v2.3 wird auch vom Windows-Explorer zuverlässig gelesen.
    tag.write_to_path(path, Version::Id3v23).with_context(|| {
        tr!(
            "Cannot write the tags of {}",
            "Tags für {} können nicht geschrieben werden",
            path.display()
        )
    })
}

/// Macht aus beliebigem Text einen unter Windows gültigen Dateinamen.
fn sanitize(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .take(MAX_STEM_CHARS)
        .collect();
    let cleaned = cleaned.trim().trim_end_matches(['.', ' ']);
    let device = cleaned.split('.').next().unwrap_or("").trim_end();
    if cleaned.is_empty() || is_reserved(device) {
        format!("_{cleaned}")
    } else {
        cleaned.to_owned()
    }
}

fn is_reserved(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    if matches!(name.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    ["COM", "LPT"]
        .iter()
        .filter_map(|prefix| name.strip_prefix(prefix))
        .any(|rest| matches!(rest.as_bytes(), [b'1'..=b'9']))
}

/// Liefert einen noch freien Pfad, bei Bedarf mit angehängtem ` (2)`.
pub fn unique_path(dir: &Path, stem: &str, extension: &str) -> PathBuf {
    let mut path = dir.join(format!("{stem}.{extension}"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{stem} ({n}).{extension}"));
        n += 1;
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::splitter::encode_mp3;

    #[test]
    fn tags_survive_a_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp3");
        let silence = [0u8; 32_000];
        encode_mp3("ffmpeg", 2, &mut silence.as_slice(), 8_000, 1, &path).unwrap();
        let track = TrackInfo {
            title: "Grüße – 夜".into(),
            artist: Some("Künstler".into()),
            album: Some("Album".into()),
        };
        let cover = crate::cover::tests::cover([200, 0, 0]);
        let tags = Tags {
            track: &track,
            number: 7,
            cover: Some(&cover),
        };
        write_tags(&path, &tags).unwrap();

        let tag = Tag::read_from_path(&path).unwrap();
        assert_eq!(tag.title(), Some("Grüße – 夜"));
        assert_eq!(tag.artist(), Some("Künstler"));
        assert_eq!(tag.album(), Some("Album"));
        assert_eq!(tag.track(), Some(7));
        let picture = tag.pictures().next().unwrap();
        assert_eq!(picture.picture_type, PictureType::CoverFront);
        assert_eq!(picture.mime_type, "image/png");
        assert_eq!(picture.data, cover.data);
    }

    #[test]
    fn file_names_are_valid_on_windows() {
        assert_eq!(sanitize("AC/DC: Was? "), "AC_DC_ Was_");
        assert_eq!(sanitize("Ende..."), "Ende");
        assert_eq!(sanitize("nul"), "_nul");
        assert_eq!(sanitize("com1.live"), "_com1.live");
        assert_eq!(sanitize("Commander"), "Commander");
        assert_eq!(sanitize("..."), "_");
        assert_eq!(sanitize(&"ä".repeat(400)).chars().count(), MAX_STEM_CHARS);
    }

    #[test]
    fn stem_contains_artist_if_known() {
        let mut track = TrackInfo::from_title("Titel");
        assert_eq!(track.file_stem(), "Titel");
        track.artist = Some("Interpret".into());
        assert_eq!(track.file_stem(), "Interpret - Titel");
    }

    #[test]
    fn existing_names_get_a_number() {
        let dir = tempfile::tempdir().unwrap();
        for expected in ["a.mp3", "a (2).mp3", "a (3).mp3"] {
            let path = unique_path(dir.path(), "a", "mp3");
            assert_eq!(path, dir.path().join(expected));
            std::fs::write(path, "").unwrap();
        }
    }
}
