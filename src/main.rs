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
    i18n::{self, Language, pick},
    pipeline::{parse_titles, process},
    platform,
    recorder::RecordingMeta,
    splitter::check_ffmpeg,
    tr,
};
use clap::{Args, Parser, Subcommand};

#[derive(Parser)]
#[command(
    version,
    args_conflicts_with_subcommands = true,
    about = tr!(
        "Records the system output, splits it at silence or title changes and saves tagged MP3s. Opens the window if no arguments are given",
        "Nimmt die Systemausgabe auf, schneidet an Stille oder bei Titelwechsel und speichert getaggte MP3s. Ohne Angaben öffnet sich das Fenster"
    )
)]
struct Cli {
    #[arg(long, help = tr!(
        "Run without a window, active immediately, until Ctrl+C",
        "Ohne Fenster starten, sofort aktiv, bis Strg+C"
    ))]
    headless: bool,
    #[arg(long, value_name = pick("FOLDER", "ORDNER"), requires = "headless", help = tr!(
        "Output folder [default: out_dir from the configuration]",
        "Zielordner [Standard: out_dir aus der Konfiguration]"
    ))]
    out: Option<PathBuf>,
    #[arg(long = "app", value_name = pick("PROGRAM", "PROGRAMM"), requires = "headless", help = tr!(
        "Record only this application, e.g. spotify. May be repeated [default: apps from the configuration]",
        "Nur diese Anwendung aufnehmen, z. B. spotify. Mehrfach möglich [Standard: apps aus der Konfiguration]"
    ))]
    apps: Vec<String>,
    #[command(flatten)]
    options: Options,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    #[command(about = tr!(
        "Split and tag a leftover raw recording (.f32)",
        "Eine übrig gebliebene Rohaufnahme (.f32) schneiden und taggen"
    ))]
    Process {
        raw: PathBuf,
        #[arg(long, value_name = pick("FOLDER", "ORDNER"), help = tr!(
            "Output folder [default: folder of the raw recording]",
            "Zielordner [Standard: Ordner der Rohaufnahme]"
        ))]
        out: Option<PathBuf>,
        #[command(flatten)]
        options: Options,
    },
}

#[derive(Args)]
struct Options {
    #[arg(long, value_name = pick("FILE", "DATEI"), help = tr!(
        "Text file with one title per line: \"Artist - Title\" or \"Title\"",
        "Textdatei mit einem Titel pro Zeile: \"Interpret - Titel\" oder \"Titel\""
    ))]
    manual_titles: Option<PathBuf>,
    #[arg(long, value_name = pick("FILE", "DATEI"), help = tr!(
        "Configuration [default: config.toml in the current folder, otherwise next to the program]",
        "Konfiguration [Standard: config.toml im aktuellen Ordner, sonst neben dem Programm]"
    ))]
    config: Option<PathBuf>,
}

impl Options {
    fn titles(&self) -> Result<Vec<audio_splitter::tagger::TrackInfo>> {
        let Some(path) = &self.manual_titles else {
            return Ok(Vec::new());
        };
        let text = std::fs::read_to_string(path).with_context(|| {
            tr!(
                "Cannot read {}",
                "{} kann nicht gelesen werden",
                path.display()
            )
        })?;
        Ok(parse_titles(&text))
    }
}

/// Lädt die Konfiguration und stellt die darin gewählte Sprache ein.
fn load_config(options: &Options) -> Result<(Config, PathBuf)> {
    let (config, path) = Config::locate(options.config.as_deref())?;
    i18n::apply(config.language);
    Ok((config, path))
}

fn main() -> Result<()> {
    // Schon die Hilfe soll in der richtigen Sprache erscheinen. Fehler in der
    // Konfiguration werden erst beim eigentlichen Laden gemeldet.
    i18n::apply(Config::locate(None).map_or(Language::Auto, |(config, _)| config.language));
    let cli = Cli::parse();
    match cli.command {
        Some(Command::Process { raw, out, options }) => process_raw(&raw, out, &options),
        None if cli.headless => {
            platform::ensure_console();
            let (mut config, path) = load_config(&cli.options)?;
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
    let (config, _) = load_config(options)?;
    check_ffmpeg(&config.ffmpeg_path)?;
    let meta = RecordingMeta::load(raw)?;
    let out = out.unwrap_or_else(|| raw.parent().unwrap_or(Path::new("")).to_owned());
    let outputs = process(raw, &meta, &out, &config, &options.titles()?)?;
    if outputs.is_empty() {
        println!(
            "{}",
            tr!(
                "No segment is long enough (see min_segment_s).",
                "Kein Segment gefunden, das lang genug ist (siehe min_segment_s)."
            )
        );
    }
    for path in outputs {
        println!("{}", path.display());
    }
    Ok(())
}
