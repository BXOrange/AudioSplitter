//! Ein Programm, zwei Betriebsarten: mit Fenster oder mit `--headless` ohne.

mod gui;
mod headless;
mod icon;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use audio_splitter::{
    apps::normalize_all,
    config::Config,
    engine::Engine,
    pipeline::{parse_titles, process},
    platform,
    recorder::RecordingMeta,
    splitter::check_ffmpeg,
};
use clap::{Args, Parser, Subcommand};

/// Nimmt die Systemausgabe auf, schneidet an Stille und speichert getaggte MP3s.
///
/// Ohne Angaben öffnet sich das Fenster.
#[derive(Parser)]
#[command(version, args_conflicts_with_subcommands = true)]
struct Cli {
    /// Ohne Fenster starten, sofort aktiv, bis Strg+C
    #[arg(long)]
    headless: bool,
    /// Zielordner [Standard: out_dir aus der Konfiguration]
    #[arg(long, value_name = "ORDNER", requires = "headless")]
    out: Option<PathBuf>,
    /// Nur diese Anwendung aufnehmen, z. B. spotify. Mehrfach möglich [Standard: apps aus der Konfiguration]
    #[arg(long = "app", value_name = "PROGRAMM", requires = "headless")]
    apps: Vec<String>,
    #[command(flatten)]
    options: Options,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Eine übrig gebliebene Rohaufnahme (.f32) schneiden und taggen
    Process {
        raw: PathBuf,
        /// Zielordner [Standard: Ordner der Rohaufnahme]
        #[arg(long, value_name = "ORDNER")]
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
    /// Konfiguration [Standard: config.toml im aktuellen Ordner, sonst neben dem Programm]
    #[arg(long, value_name = "DATEI")]
    config: Option<PathBuf>,
}

impl Options {
    fn titles(&self) -> Result<Vec<audio_splitter::tagger::TrackInfo>> {
        let Some(path) = &self.manual_titles else {
            return Ok(Vec::new());
        };
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("{} kann nicht gelesen werden", path.display()))?;
        Ok(parse_titles(&text))
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Some(Command::Process { raw, out, options }) => process_raw(&raw, out, &options),
        None if cli.headless => {
            platform::ensure_console();
            let (mut config, path) = Config::locate(cli.options.config.as_deref())?;
            if let Some(out) = cli.out {
                // Angaben auf der Kommandozeile gelten ab dem aktuellen Ordner.
                config.out_dir = std::path::absolute(out)?.to_string_lossy().into_owned();
            }
            if !cli.apps.is_empty() {
                config.apps = normalize_all(&cli.apps);
            }
            headless::run(Engine::new(config, &path, cli.options.titles()?))
        }
        None => {
            platform::detach_console();
            gui::show_error(gui::run(&cli.options));
            Ok(())
        }
    }
}

fn process_raw(raw: &Path, out: Option<PathBuf>, options: &Options) -> Result<()> {
    let (config, _) = Config::locate(options.config.as_deref())?;
    check_ffmpeg(&config.ffmpeg_path)?;
    let meta = RecordingMeta::load(raw)?;
    let out = out.unwrap_or_else(|| raw.parent().unwrap_or(Path::new("")).to_owned());
    let outputs = process(raw, &meta, &out, &config, &options.titles()?)?;
    if outputs.is_empty() {
        println!("Kein Segment gefunden, das lang genug ist (siehe min_segment_s).");
    }
    for path in outputs {
        println!("{}", path.display());
    }
    Ok(())
}
