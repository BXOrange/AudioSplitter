use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result};
use audio_splitter::{
    config::Config,
    pipeline::{parse_titles, process},
    recorder::{self, RecordingMeta},
    splitter::check_ffmpeg,
    tagger::{TrackInfo, unique_path},
};
use clap::{Args, Parser, Subcommand};

/// Nimmt die Systemausgabe auf, schneidet an Stille und speichert getaggte MP3s.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Aufnehmen bis Strg+C, danach schneiden und taggen
    Record {
        /// Zielordner [Standard: out_dir aus der Konfiguration]
        #[arg(long)]
        out: Option<PathBuf>,
        /// Rohaufnahme nach der Verarbeitung behalten
        #[arg(long)]
        keep_raw: bool,
        #[command(flatten)]
        options: Options,
    },
    /// Eine vorhandene Rohaufnahme (.f32) erneut verarbeiten
    Process {
        raw: PathBuf,
        /// Zielordner [Standard: Ordner der Rohaufnahme]
        #[arg(long)]
        out: Option<PathBuf>,
        #[command(flatten)]
        options: Options,
    },
}

#[derive(Args)]
struct Options {
    /// Textdatei mit einem Titel pro Zeile: "Interpret - Titel" oder "Titel"
    #[arg(long, value_name = "DATEI")]
    manual_titles: Option<PathBuf>,
    /// Konfigurationsdatei [Standard: config.toml im aktuellen Ordner]
    #[arg(long, value_name = "DATEI")]
    config: Option<PathBuf>,
}

impl Options {
    /// Lädt alles vorab, damit Fehler vor der Aufnahme auffallen.
    fn load(&self) -> Result<(Config, Vec<TrackInfo>)> {
        let config = Config::load(self.config.as_deref())?;
        check_ffmpeg(&config.ffmpeg_path)?;
        let titles = match &self.manual_titles {
            Some(path) => parse_titles(
                &std::fs::read_to_string(path)
                    .with_context(|| format!("{} kann nicht gelesen werden", path.display()))?,
            ),
            None => Vec::new(),
        };
        Ok((config, titles))
    }
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Record {
            out,
            keep_raw,
            options,
        } => {
            let (config, titles) = options.load()?;
            let out = out.unwrap_or_else(|| PathBuf::from(&config.out_dir));
            record(&out, keep_raw, &config, &titles)
        }
        Command::Process { raw, out, options } => {
            let (config, titles) = options.load()?;
            let meta = RecordingMeta::load(&raw)?;
            let out = out.unwrap_or_else(|| raw.parent().unwrap_or(Path::new("")).to_owned());
            report(&process(&raw, &meta, &out, &config, &titles)?);
            Ok(())
        }
    }
}

fn record(out: &Path, keep_raw: bool, config: &Config, titles: &[TrackInfo]) -> Result<()> {
    std::fs::create_dir_all(out)
        .with_context(|| format!("{} kann nicht angelegt werden", out.display()))?;
    let stop = Arc::new(AtomicBool::new(false));
    let handler_stop = stop.clone();
    ctrlc::set_handler(move || {
        // Das zweite Strg+C bricht die Verarbeitung ab, die Rohdatei bleibt erhalten.
        if handler_stop.swap(true, Ordering::Relaxed) {
            std::process::exit(130);
        }
    })?;

    let started = recorder::local_timestamp();
    let raw = unique_path(out, &format!("aufnahme {started}"), "f32");
    println!("Aufnahme läuft, Strg+C beendet sie.");
    let poll = Duration::from_millis(config.smtc_poll_ms);
    let meta = recorder::record(&raw, started, &stop, poll)?;

    println!("Verarbeitung läuft ...");
    let kept = || format!("Die Rohaufnahme bleibt erhalten: {}", raw.display());
    let outputs = process(&raw, &meta, out, config, titles).with_context(kept)?;
    report(&outputs);
    if keep_raw || outputs.is_empty() {
        println!("{}", kept());
    } else {
        std::fs::remove_file(&raw)?;
        std::fs::remove_file(RecordingMeta::path_for(&raw))?;
    }
    Ok(())
}

fn report(outputs: &[PathBuf]) {
    if outputs.is_empty() {
        println!("Kein Segment gefunden, das lang genug ist (siehe min_segment_s).");
    }
    for path in outputs {
        println!("{}", path.display());
    }
}
