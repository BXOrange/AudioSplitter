//! Plant Segmente zwischen den Lücken und kodiert sie mit ffmpeg zu MP3.

use std::{
    io::{self, ErrorKind, Read},
    path::Path,
    process::{Command, Stdio},
    thread,
};

use anyhow::{Context, Error, Result, anyhow, bail, ensure};

use crate::{
    platform::{self, FFMPEG_INSTALL},
    silence::Gap,
    tr,
};

/// Ausschnitt der Aufnahme in Sekunden.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Segment {
    pub start_s: f64,
    pub end_s: f64,
}

/// Bildet aus den Bereichen zwischen den Lücken Segmente. An jedem Rand bleibt
/// höchstens `keep_silence_s` Stille, nie mehr als bis zur Lückenmitte.
/// Für `min_segment_s` zählt nur der hörbare Teil.
pub fn plan_segments(
    gaps: &[Gap],
    total_s: f64,
    min_segment_s: f64,
    keep_silence_s: f64,
) -> Vec<Segment> {
    let keep = |gap: &Gap| keep_silence_s.min((gap.end_s - gap.start_s) / 2.0);
    let mut segments = Vec::new();
    for i in 0..=gaps.len() {
        let before = i.checked_sub(1).map(|i| &gaps[i]);
        let after = gaps.get(i);
        let start = before.map_or(0.0, |gap| gap.end_s);
        let end = after.map_or(total_s, |gap| gap.start_s);
        if end > start && end - start >= min_segment_s {
            segments.push(Segment {
                start_s: start - before.map_or(0.0, keep),
                end_s: end + after.map_or(0.0, keep),
            });
        }
    }
    segments
}

fn ffmpeg_command(ffmpeg: &str) -> Command {
    let mut command = Command::new(ffmpeg);
    platform::hide_console(&mut command);
    command
}

/// Prüft, ob ffmpeg startet, damit ein Fehler nicht erst nach der Aufnahme auffällt.
pub fn check_ffmpeg(ffmpeg: &str) -> Result<()> {
    let status = ffmpeg_command(ffmpeg)
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|err| spawn_error(ffmpeg, err))?;
    ensure!(
        status.success(),
        tr!(
            "{ffmpeg} -version failed ({status})",
            "{ffmpeg} -version ist fehlgeschlagen ({status})"
        )
    );
    Ok(())
}

fn spawn_error(ffmpeg: &str, err: io::Error) -> Error {
    match err.kind() {
        ErrorKind::NotFound => {
            anyhow!(tr!(
                "ffmpeg was not found ({ffmpeg}). To install: {FFMPEG_INSTALL}",
                "ffmpeg wurde nicht gefunden ({ffmpeg}). Installation: {FFMPEG_INSTALL}"
            ))
        }
        _ => anyhow!(err).context(tr!(
            "Cannot start ffmpeg",
            "ffmpeg kann nicht gestartet werden"
        )),
    }
}

/// Kodiert rohe f32le-Samples aus `pcm` als MP3 nach `output`.
pub fn encode_mp3(
    ffmpeg: &str,
    quality: u8,
    pcm: &mut impl Read,
    sr: u32,
    channels: u16,
    output: &Path,
) -> Result<()> {
    ensure!(
        !output.exists(),
        tr!(
            "{} already exists",
            "{} existiert bereits",
            output.display()
        )
    );
    let result = run_ffmpeg(ffmpeg, quality, pcm, sr, channels, output);
    if result.is_err() {
        // Keine halbfertige Datei zurücklassen.
        let _ = std::fs::remove_file(output);
    }
    result
}

fn run_ffmpeg(
    ffmpeg: &str,
    quality: u8,
    pcm: &mut impl Read,
    sr: u32,
    channels: u16,
    output: &Path,
) -> Result<()> {
    let mut child = ffmpeg_command(ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "f32le"])
        .args(["-ar", &sr.to_string(), "-ac", &channels.to_string()])
        .args(["-i", "pipe:0", "-codec:a", "libmp3lame"])
        .args(["-q:a", &quality.to_string(), "-f", "mp3"])
        .arg(output)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| spawn_error(ffmpeg, err))?;

    let mut stdin = child
        .stdin
        .take()
        .context(tr!("ffmpeg has no stdin", "ffmpeg ohne stdin"))?;
    let mut stderr = child
        .stderr
        .take()
        .context(tr!("ffmpeg has no stderr", "ffmpeg ohne stderr"))?;
    // Parallel lesen, sonst blockiert ffmpeg bei vielen Meldungen.
    let messages = thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stderr.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).trim().to_owned()
    });
    let copied = io::copy(pcm, &mut stdin);
    drop(stdin);
    let status = child.wait()?;
    let messages = messages.join().unwrap_or_default();
    // Der ffmpeg-Fehler erklärt mehr als die daraus folgende geschlossene Pipe.
    if !status.success() {
        bail!(tr!(
            "ffmpeg failed ({status}): {messages}",
            "ffmpeg ist fehlgeschlagen ({status}): {messages}"
        ));
    }
    copied.context(tr!(
        "Cannot pass the recording to ffmpeg",
        "Aufnahme kann nicht an ffmpeg übergeben werden"
    ))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::silence::find_gaps;

    fn gap(start_s: f64, end_s: f64) -> Gap {
        Gap { start_s, end_s }
    }

    fn segment(start_s: f64, end_s: f64) -> Segment {
        Segment { start_s, end_s }
    }

    #[test]
    fn trims_long_silence_at_edges() {
        let planned = plan_segments(&[gap(0.0, 30.0), gap(50.0, 53.0)], 73.0, 10.0, 0.5);
        assert_eq!(planned, [segment(29.5, 50.5), segment(52.5, 73.0)]);
    }

    #[test]
    fn never_keeps_more_than_half_the_gap() {
        let planned = plan_segments(&[gap(20.0, 22.0)], 42.0, 10.0, 5.0);
        assert_eq!(planned, [segment(0.0, 21.0), segment(21.0, 42.0)]);
    }

    #[test]
    fn drops_short_segments_by_audible_length() {
        let planned = plan_segments(&[gap(9.8, 12.8)], 32.8, 10.0, 0.5);
        assert_eq!(planned.len(), 1);
        assert!((planned[0].start_s - 12.3).abs() < 1e-9);
    }

    #[test]
    fn silence_only_and_empty_yield_nothing() {
        assert!(plan_segments(&[gap(0.0, 5.0)], 5.0, 0.0, 0.5).is_empty());
        assert!(plan_segments(&[], 0.0, 0.0, 0.5).is_empty());
        assert_eq!(plan_segments(&[], 12.0, 10.0, 0.5), [segment(0.0, 12.0)]);
    }

    #[test]
    fn ten_seconds_with_one_gap_become_two_files() {
        let sr = 8_000;
        let samples: Vec<f32> = (0..10 * sr)
            .map(|n| {
                let silent = (4 * sr..7 * sr).contains(&n);
                if silent {
                    0.0
                } else {
                    (n as f32 * 0.3).sin() * 0.5
                }
            })
            .collect();
        let gaps = find_gaps(&samples, 1, sr, -45.0, 2.0);
        let segments = plan_segments(&gaps, 10.0, 1.0, 0.5);
        assert_eq!(segments.len(), 2);

        let dir = tempfile::tempdir().unwrap();
        for (i, segment) in segments.iter().enumerate() {
            let at = |s: f64| (s * sr as f64) as usize;
            let bytes: Vec<u8> = samples[at(segment.start_s)..at(segment.end_s)]
                .iter()
                .flat_map(|s| s.to_le_bytes())
                .collect();
            let output = dir.path().join(format!("{i}.mp3"));
            encode_mp3("ffmpeg", 2, &mut bytes.as_slice(), sr, 1, &output).unwrap();
            assert!(output.metadata().unwrap().len() > 1_000);
        }
        assert_eq!(dir.path().read_dir().unwrap().count(), 2);
    }

    #[test]
    fn missing_ffmpeg_names_the_install_command() {
        let err = check_ffmpeg("gibt-es-nicht").unwrap_err();
        assert!(err.to_string().contains(FFMPEG_INSTALL));
    }

    #[test]
    fn existing_file_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("a.mp3");
        std::fs::write(&output, "alt").unwrap();
        assert!(encode_mp3("ffmpeg", 2, &mut io::empty(), 48_000, 2, &output).is_err());
        assert_eq!(std::fs::read(&output).unwrap(), b"alt");
    }
}
