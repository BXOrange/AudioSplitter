//! Synthetische Rohaufnahme bis zur getaggten MP3. Braucht ffmpeg und ffprobe.

use std::{
    io::{BufWriter, Write},
    path::Path,
    process::Command,
};

use audio_splitter::{
    config::Config,
    metadata::Timeline,
    pipeline::{parse_titles, process},
    recorder::RecordingMeta,
    tagger::TrackInfo,
};
use id3::{Tag, TagLike};

const SR: u32 = 48_000;

/// Dreimal 20 s Ton mit je 3 s Stille dazwischen, Stereo.
fn write_recording(path: &Path) {
    let mut file = BufWriter::new(std::fs::File::create(path).unwrap());
    for n in 0..66 * SR {
        let audible = n % (23 * SR) < 20 * SR;
        let sample = if audible {
            (n as f32 * 0.05).sin() * 0.5
        } else {
            0.0
        };
        for _ in 0..2 {
            file.write_all(&sample.to_le_bytes()).unwrap();
        }
    }
    file.flush().unwrap();
}

fn duration_s(path: &Path) -> f64 {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .unwrap();
    String::from_utf8(output.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

#[test]
fn recording_becomes_three_tagged_files() {
    let dir = tempfile::tempdir().unwrap();
    let raw = dir.path().join("a.f32");
    write_recording(&raw);

    let track = |title: &str| {
        Some(TrackInfo {
            title: title.into(),
            artist: Some("Test".into()),
            album: None,
        })
    };
    let mut timeline = Timeline::default();
    timeline.record(0.5, track("Eins"));
    timeline.record(24.0, track("Zwei"));
    let meta = RecordingMeta {
        sample_rate: SR,
        channels: 2,
        started: "2026-01-02 03-04-05".into(),
        timeline,
    };

    // Ohne manuelle Titel: zweimal SMTC, einmal Fallback.
    let out = dir.path().join("smtc");
    let files = process(&raw, &meta, &out, &Config::default(), &[]).unwrap();
    let names: Vec<_> = files
        .iter()
        .map(|f| f.file_name().unwrap().to_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "Test - Eins.mp3",
            "Test - Zwei.mp3",
            "Track 03 2026-01-02 03-04-05.mp3"
        ]
    );
    for (i, file) in files.iter().enumerate() {
        let duration = duration_s(file);
        assert!((20.4..=21.2).contains(&duration), "{duration} s");
        assert_eq!(
            Tag::read_from_path(file).unwrap().track(),
            Some(i as u32 + 1)
        );
    }

    // Manuelle Titel haben Vorrang, fehlende Zeilen fallen auf SMTC zurück.
    let out = dir.path().join("manuell");
    let manual = parse_titles("Band - Lied");
    let files = process(&raw, &meta, &out, &Config::default(), &manual).unwrap();
    assert!(files[0].ends_with("Band - Lied.mp3"));
    assert!(files[1].ends_with("Test - Zwei.mp3"));
    assert_eq!(
        Tag::read_from_path(&files[0]).unwrap().artist(),
        Some("Band")
    );
}
