//! Fenster zum Scharfschalten, Beobachten und Einstellen.
#![windows_subsystem = "windows"]

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::{Result, anyhow};
use audio_splitter::{
    config::Config,
    engine::{Engine, Outcome, Phase, Status},
};
use eframe::egui::{
    self, Align, Button, CentralPanel, CollapsingHeader, Color32, Grid, IconData, Layout, RichText,
    ScrollArea, Sense, Slider, Stroke, Ui, ViewportBuilder, ViewportCommand, pos2, vec2,
};

const APP_NAME: &str = "Audio-Splitter";
const GRAY: Color32 = Color32::from_rgb(128, 128, 128);
/// Knopf zum Unscharfschalten. Rot bleibt der laufenden Aufnahme vorbehalten.
const DARK_GRAY: Color32 = Color32::from_rgb(90, 90, 90);
const AMBER: Color32 = Color32::from_rgb(230, 150, 20);
const RED: Color32 = Color32::from_rgb(220, 50, 50);
const GREEN: Color32 = Color32::from_rgb(50, 160, 90);
/// Unteres Ende der Pegelanzeige in dBFS.
const METER_MIN_DB: f64 = -80.0;

fn main() {
    if let Err(err) = start() {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title(APP_NAME)
            .set_description(format!("{err:#}"))
            .show();
    }
}

fn start() -> Result<()> {
    let config_path = config_path()?;
    let config = if config_path.exists() {
        Config::load(Some(&config_path))?
    } else {
        Config::default()
    };
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size([520.0, 640.0])
            .with_min_inner_size([440.0, 400.0])
            .with_icon(icon(GRAY)),
        ..Default::default()
    };
    let app = App::new(config, config_path);
    eframe::run_native(APP_NAME, options, Box::new(|_| Ok(Box::new(app))))
        .map_err(|err| anyhow!("Das Fenster kann nicht geöffnet werden: {err}"))
}

/// `config.toml` im aktuellen Ordner, sonst neben dem Programm.
fn config_path() -> Result<PathBuf> {
    let local = std::env::current_dir()?.join("config.toml");
    if local.exists() {
        return Ok(local);
    }
    Ok(std::env::current_exe()?.with_file_name("config.toml"))
}

struct App {
    engine: Engine,
    config: Config,
    config_path: PathBuf,
    /// Geänderte Einstellungen, die noch nicht in der Datei stehen.
    unsaved: bool,
    save_error: Option<String>,
    shown_phase: Phase,
    status: Status,
}

impl App {
    fn new(config: Config, config_path: PathBuf) -> Self {
        let base = config_path.parent().unwrap_or(Path::new("")).to_owned();
        Self {
            engine: Engine::new(config.clone(), base),
            config,
            config_path,
            unsaved: false,
            save_error: None,
            shown_phase: Phase::Off,
            status: Status::default(),
        }
    }

    fn save_config(&mut self) {
        self.unsaved = false;
        self.save_error = self
            .config
            .save(&self.config_path)
            .err()
            .map(|err| format!("{err:#}"));
    }

    fn status_card(&mut self, ui: &mut Ui) {
        let stopping = self.engine.is_stopping();
        let (color, headline) = match self.status.phase {
            Phase::Off => (GRAY, "Aus".to_owned()),
            _ if stopping => (GRAY, "Wird beendet ...".to_owned()),
            Phase::Waiting => (AMBER, "Scharf: wartet auf Ton".to_owned()),
            Phase::Recording => (RED, format!("Nimmt auf: {}", clock(self.status.track_s))),
        };
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
            ui.painter().circle_filled(rect.center(), 9.0, color);
            ui.label(RichText::new(headline).size(22.0).strong());
        });
        let detail = match (&self.status.title, self.status.phase) {
            (_, Phase::Off) => {
                "Scharf schalten, dann beginnt die Aufnahme mit dem ersten Ton.".into()
            }
            (Some(track), _) => match &track.artist {
                Some(artist) => format!("{artist} - {}", track.title),
                None => track.title.clone(),
            },
            (None, _) => "Kein Titel von Windows gemeldet".to_owned(),
        };
        ui.add(egui::Label::new(detail).truncate());
        ui.add_space(6.0);
        self.meter(ui);
        ui.add_space(8.0);

        let armed = self.engine.is_running();
        let (text, fill) = if armed {
            ("Unscharf schalten", DARK_GRAY)
        } else {
            ("Scharf schalten", GREEN)
        };
        let button = Button::new(
            RichText::new(text)
                .size(18.0)
                .strong()
                .color(Color32::WHITE),
        )
        .fill(fill)
        .min_size(vec2(ui.available_width(), 42.0));
        let response = ui
            .vertical_centered(|ui| ui.add_enabled(!stopping, button))
            .inner;
        if response.clicked() {
            if armed {
                self.engine.disarm();
            } else {
                self.engine.arm();
            }
        }
        for error in self.status.error.iter().chain(&self.save_error) {
            ui.add_space(4.0);
            ui.colored_label(RED, error);
        }
    }

    /// Pegelbalken mit Markierung der Stille-Schwelle.
    fn meter(&self, ui: &mut Ui) {
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), 14.0), Sense::hover());
        let fraction = |db: f64| ((db - METER_MIN_DB) / -METER_MIN_DB).clamp(0.0, 1.0) as f32;
        let painter = ui.painter();
        painter.rect_filled(rect, 3.0, ui.visuals().extreme_bg_color);
        if let Some(db) = self.status.level_db {
            let mut bar = rect;
            bar.set_width(rect.width() * fraction(db));
            let loud = db >= self.config.threshold_db;
            painter.rect_filled(bar, 3.0, if loud { GREEN } else { GRAY });
        }
        let x = rect.left() + rect.width() * fraction(self.config.threshold_db);
        painter.line_segment(
            [pos2(x, rect.top() - 2.0), pos2(x, rect.bottom() + 2.0)],
            Stroke::new(2.0, AMBER),
        );
        let level = match self.status.level_db {
            Some(db) if db.is_finite() => format!("{db:.0} dBFS"),
            Some(_) => "kein Signal".into(),
            None => "aus".into(),
        };
        response.on_hover_text(format!(
            "Pegel: {level}\nStrich: Schwelle, darunter gilt der Ton als Stille"
        ));
    }

    fn folder_row(&mut self, ui: &mut Ui) {
        let folder = self.engine.out_dir();
        ui.horizontal(|ui| {
            ui.label("Zielordner:");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Öffnen").clicked() {
                    // Der Explorer zeigt einen fehlenden Ordner sonst nicht an.
                    let _ = std::fs::create_dir_all(&folder);
                    let _ = std::process::Command::new("explorer").arg(&folder).spawn();
                }
                if ui.button("Ändern ...").clicked()
                    && let Some(picked) =
                        rfd::FileDialog::new().set_directory(&folder).pick_folder()
                {
                    self.config.out_dir = picked.to_string_lossy().into_owned();
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(folder.display().to_string()).truncate());
                });
            });
        });
    }

    fn settings(&mut self, ui: &mut Ui) {
        let config = &mut self.config;
        Grid::new("settings")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                let mut row = |label: &str, hint: &str, slider: Slider<'_>| {
                    ui.label(label).on_hover_text(hint);
                    ui.add(slider).on_hover_text(hint);
                    ui.end_row();
                };
                row(
                    "Stille unter",
                    "Leiseres gilt als Stille. Bei Rauschen in den Pausen erhöhen.",
                    Slider::new(&mut config.threshold_db, -80.0..=-10.0)
                        .step_by(1.0)
                        .suffix(" dBFS"),
                );
                row(
                    "Schnitt nach Stille von",
                    "Erhöhen, wenn Stücke mittendrin getrennt werden.",
                    Slider::new(&mut config.min_gap_s, 0.5..=15.0)
                        .step_by(0.1)
                        .suffix(" s"),
                );
                row(
                    "Mindestlänge",
                    "Kürzere Stücke, etwa Systemklänge, werden verworfen.",
                    Slider::new(&mut config.min_segment_s, 0.0..=120.0)
                        .step_by(1.0)
                        .suffix(" s"),
                );
                row(
                    "Stille am Rand",
                    "So viel Stille bleibt höchstens vor und nach dem Stück.",
                    Slider::new(&mut config.keep_silence_s, 0.0..=3.0)
                        .step_by(0.1)
                        .suffix(" s"),
                );
                row(
                    "MP3-Qualität",
                    "0 = beste Qualität, 9 = kleinste Datei.",
                    Slider::new(&mut config.mp3_quality, 0..=9),
                );
                ui.label("ffmpeg")
                    .on_hover_text("Name im PATH oder voller Pfad.");
                ui.text_edit_singleline(&mut config.ffmpeg_path);
                ui.end_row();
            });
        if ui.button("Standardwerte").clicked() {
            *config = Config {
                out_dir: config.out_dir.clone(),
                ffmpeg_path: config.ffmpeg_path.clone(),
                ..Config::default()
            };
        }
    }

    fn history(&self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.strong("Stücke seit Programmstart");
            if self.status.encoding > 0 {
                ui.spinner();
                ui.label("wird gespeichert");
            }
        });
        if self.status.history.is_empty() {
            ui.weak("Noch keine.");
        }
        for entry in self.status.history.iter().rev() {
            ui.horizontal(|ui| {
                ui.monospace(clock(entry.seconds));
                match &entry.outcome {
                    Outcome::Saved(path) => {
                        let name = path.file_stem().unwrap_or_default().to_string_lossy();
                        ui.add(egui::Label::new(name).truncate())
                            .on_hover_text(path.display().to_string());
                    }
                    Outcome::TooShort => {
                        ui.weak("Zu kurz, verworfen");
                    }
                    Outcome::Failed(err) => {
                        ui.add(egui::Label::new(RichText::new(err).color(RED)).wrap());
                    }
                }
            });
        }
    }
}

impl eframe::App for App {
    /// Läuft auch bei minimiertem Fenster, damit die Taskleiste den Zustand zeigt.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.status = self.engine.status();
        if self.engine.is_running() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if self.status.phase != self.shown_phase {
            self.shown_phase = self.status.phase;
            let (color, title) = match self.shown_phase {
                Phase::Off => (GRAY, APP_NAME.to_owned()),
                Phase::Waiting => (AMBER, format!("Scharf - {APP_NAME}")),
                Phase::Recording => (RED, format!("Nimmt auf - {APP_NAME}")),
            };
            ctx.send_viewport_cmd(ViewportCommand::Title(title));
            ctx.send_viewport_cmd(ViewportCommand::Icon(Some(Arc::new(icon(color)))));
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let before = self.config.clone();
        CentralPanel::default().show(ui, |ui| {
            self.status_card(ui);
            ui.add_space(8.0);
            self.folder_row(ui);
            ui.separator();
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                CollapsingHeader::new("Einstellungen")
                    .default_open(true)
                    .show(ui, |ui| self.settings(ui));
                ui.add_space(8.0);
                self.history(ui);
            });
        });
        if self.config != before {
            self.engine.set_config(self.config.clone());
            self.unsaved = true;
        }
        // Beim Ziehen eines Reglers erst nach dem Loslassen speichern.
        if self.unsaved && !ui.input(|input| input.pointer.any_down()) {
            self.save_config();
        }
    }

    fn on_exit(&mut self) {
        if self.unsaved {
            self.save_config();
        }
        // Ein laufendes Stück noch zu Ende speichern.
        self.engine.shutdown();
    }
}

fn clock(seconds: f64) -> String {
    let total = seconds as u64;
    format!("{}:{:02}", total / 60, total % 60)
}

/// Ausgefüllter Kreis als Fenster- und Taskleistensymbol.
fn icon(color: Color32) -> IconData {
    const SIZE: u32 = 64;
    let center = (SIZE as f32 - 1.0) / 2.0;
    let mut rgba = Vec::new();
    for y in 0..SIZE {
        for x in 0..SIZE {
            let distance = (x as f32 - center).hypot(y as f32 - center);
            let alpha = ((28.0 - distance).clamp(0.0, 1.0) * 255.0) as u8;
            rgba.extend([color.r(), color.g(), color.b(), alpha]);
        }
    }
    IconData {
        rgba,
        width: SIZE,
        height: SIZE,
    }
}
