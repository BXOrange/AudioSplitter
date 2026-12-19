//! Macht aus einer Rohaufnahme getaggte MP3-Dateien.

use std::{
    fs::File,
    io::{BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

use crate::{
    config::Config,
    metadata::assign_titles,
    recorder::RecordingMeta,
    silence::{Gap, GapFinder},
    splitter::{encode_mp3, plan_segments},
    tagger::{TrackInfo, unique_path, write_tags},
};

const SAMPLE_BYTES: usize = size_of::<f32>();

/// Schneidet, kodiert und taggt `raw`. Titel aus `manual` haben Vorrang vor SMTC.
/// Liefert die erzeugten Dateien.
pub fn process(
    raw: &Path,
    meta: &RecordingMeta,
    out: &Path,
    config: &Config,
    manual: &[TrackInfo],
) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(out)
        .with_context(|| format!("{} kann nicht angelegt werden", out.display()))?;
    let (gaps, total_s) = analyze(raw, meta, config)?;
    let segments = plan_segments(&gaps, total_s, config.min_segment_s, config.keep_silence_s);
    let titles = assign_titles(&segments, &meta.timeline);

    let mut file = File::open(raw)?;
    let mut outputs = Vec::new();
    for (i, (segment, title)) in segments.iter().zip(titles).enumerate() {
        let number = i as u32 + 1;
        let track = manual.get(i).cloned().or(title).unwrap_or_else(|| {
            TrackInfo::from_title(format!("Track {number:02} {}", meta.started))
        });
        let output = unique_path(out, &track.file_stem(), "mp3");

        let frame_bytes = meta.channels as u64 * SAMPLE_BYTES as u64;
        let offset = |s: f64| (s * f64::from(meta.sample_rate)).round() as u64 * frame_bytes;
        let start = offset(segment.start_s);
        file.seek(SeekFrom::Start(start))?;
        let mut pcm = (&mut file).take(offset(segment.end_s) - start);
        encode_mp3(
            &config.ffmpeg_path,
            config.mp3_quality,
            &mut pcm,
            meta.sample_rate,
            meta.channels,
            &output,
        )?;
        write_tags(&output, &track, number)?;
        outputs.push(output);
    }
    Ok(outputs)
}

/// Sucht Lücken blockweise, damit lange Aufnahmen nicht in den Speicher müssen.
fn analyze(raw: &Path, meta: &RecordingMeta, config: &Config) -> Result<(Vec<Gap>, f64)> {
    let file =
        File::open(raw).with_context(|| format!("{} kann nicht geöffnet werden", raw.display()))?;
    let mut reader = BufReader::new(file);
    let mut finder = GapFinder::new(
        meta.channels,
        meta.sample_rate,
        config.block_ms,
        config.threshold_db,
        config.min_gap_s,
    );
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        // Liest bis zum Limit oder Dateiende, also nie mitten im Sample endend.
        (&mut reader).take(1 << 18).read_to_end(&mut bytes)?;
        if bytes.is_empty() {
            return Ok(finder.finish());
        }
        let samples: Vec<f32> = bytes
            .as_chunks::<SAMPLE_BYTES>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        finder.push(&samples);
    }
}

/// Liest eine Titelliste: pro Zeile `Interpret - Titel` oder nur `Titel`.
pub fn parse_titles(text: &str) -> Vec<TrackInfo> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| match line.split_once(" - ") {
            Some((artist, title)) => TrackInfo {
                title: title.trim().into(),
                artist: Some(artist.trim().into()),
                album: None,
            },
            None => TrackInfo::from_title(line),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_title_list() {
        let titles = parse_titles("\u{feff}Band - Lied - Live\r\n\r\n  Solo-Titel \n");
        assert_eq!(titles.len(), 2);
        assert_eq!(titles[0].artist.as_deref(), Some("Band"));
        assert_eq!(titles[0].title, "Lied - Live");
        assert_eq!(titles[1], TrackInfo::from_title("Solo-Titel"));
    }
}
