//! Fenster zum Aktivschalten, Beobachten und Einstellen.

use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow};
use audio_splitter::{
    apps::{self, Overview, display_name},
    config::{Config, MAX_TITLE_SEARCH_S, SplitMode},
    cover::Cover,
    engine::{Engine, Outcome, Phase, Status, clock},
    i18n::{self, Language},
    platform::open_folder,
    tagger::TrackInfo,
    tr,
};
use eframe::egui::{
    self, Align, Button, CentralPanel, CollapsingHeader, Color32, ColorImage, ComboBox, Grid,
    IconData, Layout, Rect, RichText, ScrollArea, Sense, Slider, Stroke, TextureHandle,
    TextureOptions, Ui, ViewportBuilder, ViewportCommand,
    containers::{
        PopupCloseBehavior,
        menu::{MenuButton, MenuConfig},
    },
    pos2, vec2,
};

use crate::Options;

const APP_NAME: &str = "Audio-Splitter";
const GRAY: Color32 = Color32::from_rgb(128, 128, 128);
/// Knopf zum Inaktivschalten. Rot bleibt der laufenden Aufnahme vorbehalten.
const DARK_GRAY: Color32 = Color32::from_rgb(90, 90, 90);
const AMBER: Color32 = Color32::from_rgb(230, 150, 20);
const RED: Color32 = Color32::from_rgb(220, 50, 50);
const GREEN: Color32 = Color32::from_rgb(50, 160, 90);
/// Unteres Ende der Pegelanzeige in dBFS.
const METER_MIN_DB: f64 = -80.0;
/// Kantenlänge des Covers neben dem Titel.
const COVER_SIZE: f32 = 48.0;
/// Abstand, in dem das offene Anwendungsmenü aktualisiert wird.
const MENU_REFRESH: Duration = Duration::from_secs(2);

pub fn show_error(result: Result<()>) {
    if let Err(err) = result {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title(APP_NAME)
            .set_description(format!("{err:#}"))
            .show();
    }
}

pub fn run(arguments: &Options) -> Result<()> {
    let (config, config_path) = crate::load_config(arguments)?;
    let titles = arguments.titles()?;
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size([520.0, 640.0])
            .with_min_inner_size([440.0, 400.0])
            .with_icon(icon(GRAY)),
        ..Default::default()
    };
    let app = App::new(config, config_path, titles);
    eframe::run_native(APP_NAME, options, Box::new(|_| Ok(Box::new(app)))).map_err(|err| {
        anyhow!(tr!(
            "Cannot open the window: {err}",
            "Das Fenster kann nicht geöffnet werden: {err}"
        ))
    })
}

struct App {
    engine: Engine,
    config: Config,
    config_path: PathBuf,
    /// Geänderte Einstellungen, die noch nicht in der Datei stehen.
    unsaved: bool,
    save_error: Option<String>,
    shown_title: String,
    status: Status,
    /// Angezeigtes Cover und seine Textur, falls es lesbar ist.
    cover: Option<(Arc<Cover>, Option<TextureHandle>)>,
    overview: Overview,
    overview_error: Option<String>,
    overview_at: Option<Instant>,
}

impl App {
    fn new(config: Config, config_path: PathBuf, titles: Vec<TrackInfo>) -> Self {
        Self {
            engine: Engine::new(config.clone(), &config_path, titles),
            config,
            config_path,
            unsaved: false,
            save_error: None,
            shown_title: APP_NAME.to_owned(),
            status: Status::default(),
            cover: None,
            overview: Overview::default(),
            overview_error: None,
            overview_at: None,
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
            Phase::Off => (GRAY, tr!("Off", "Aus")),
            _ if stopping => (GRAY, tr!("Stopping ...", "Wird beendet ...")),
            Phase::Waiting => (
                AMBER,
                tr!("Active: waiting for sound", "Aktiv: wartet auf Ton"),
            ),
            Phase::Recording => (
                RED,
                tr!("Recording: {}", "Nimmt auf: {}", clock(self.status.track_s)),
            ),
        };
        self.show_cover(ui);
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
            ui.painter().circle_filled(rect.center(), 9.0, color);
            ui.label(RichText::new(headline).size(22.0).strong());
        });
        let detail = match (&self.status.title, self.status.phase) {
            (_, Phase::Off) => {
                tr!(
                    "Activate to start recording with the first sound.",
                    "Aktiv schalten, dann beginnt die Aufnahme mit dem ersten Ton."
                )
            }
            (Some(track), _) => match &track.artist {
                Some(artist) => format!("{artist} - {}", track.title),
                None => track.title.clone(),
            },
            (None, _) if !self.config.apps.is_empty() && self.status.active_apps.is_empty() => {
                tr!(
                    "None of the selected applications is running.",
                    "Keine der gewählten Anwendungen läuft."
                )
            }
            (None, _) => tr!("No title reported", "Kein Titel gemeldet"),
        };
        ui.scope(|ui| {
            if self.cover.is_some() {
                ui.set_max_width(ui.available_width() - COVER_SIZE - 8.0);
            }
            ui.add(egui::Label::new(detail).truncate());
        });
        ui.add_space(6.0);
        self.meter(ui);
        ui.add_space(8.0);

        let armed = self.engine.is_running();
        let (text, fill) = if armed {
            (tr!("Deactivate", "Inaktiv schalten"), DARK_GRAY)
        } else {
            (tr!("Activate", "Aktiv schalten"), GREEN)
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

    /// Zeigt das aktuelle Cover oben rechts, ohne den Text zu verschieben.
    fn show_cover(&mut self, ui: &mut Ui) {
        let shown = self.cover.as_ref().map(|(cover, _)| cover);
        if shown != self.status.cover.as_ref() {
            self.cover = self.status.cover.clone().map(|cover| {
                // Doppelt aufgelöst, damit es auch bei Skalierung scharf ist.
                let texture = cover.preview(COVER_SIZE as u32 * 2).map(|(size, pixels)| {
                    let image = ColorImage::from_rgba_unmultiplied(size, &pixels);
                    ui.ctx()
                        .load_texture("cover", image, TextureOptions::LINEAR)
                });
                (cover, texture)
            });
        }
        if let Some((_, Some(texture))) = &self.cover {
            let area = ui.available_rect_before_wrap();
            let corner = pos2(area.right() - COVER_SIZE, area.top());
            let square = Rect::from_min_size(corner, vec2(COVER_SIZE, COVER_SIZE));
            // Breitbilder behalten ihr Seitenverhältnis.
            let size =
                texture.resolution_vec2() * (COVER_SIZE / texture.resolution_vec2().max_elem());
            let rect = Rect::from_center_size(square.center(), size);
            egui::Image::from_texture(texture).paint_at(ui, rect);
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
            Some(_) => tr!("no signal", "kein Signal"),
            None => tr!("off", "aus"),
        };
        response.on_hover_text(tr!(
            "Level: {level}\nLine: threshold, anything below counts as silence",
            "Pegel: {level}\nStrich: Schwelle, darunter gilt der Ton als Stille"
        ));
    }

    /// Menü mit Checkboxen. Ohne Auswahl wird alles aufgenommen.
    fn apps_menu(&mut self, ui: &mut Ui) {
        let text = tr!(
            "Applications: {} ...",
            "Anwendungen: {} ...",
            summary(&self.config.apps)
        );
        let menu = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        MenuButton::new(text).config(menu).ui(ui, |ui| {
            ui.set_min_width(260.0);
            self.refresh_overview();
            ui.ctx().request_repaint_after(MENU_REFRESH);

            let selected = &mut self.config.apps;
            let mut all = selected.is_empty();
            if ui
                .checkbox(&mut all, tr!("All applications", "Alle Anwendungen"))
                .clicked()
            {
                selected.clear();
            }
            ui.separator();
            let listed: BTreeSet<String> =
                self.overview.with_audio.union(selected).cloned().collect();
            ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                for app in &listed {
                    let mut checked = selected.contains(app);
                    let mut label = display_name(app).to_owned();
                    if !self.overview.running.contains(app) {
                        label += &tr!(" (not running)", " (läuft nicht)");
                    }
                    if ui.checkbox(&mut checked, label).changed() {
                        if checked {
                            selected.insert(app.clone());
                        } else {
                            selected.remove(app);
                        }
                    }
                }
            });
            if let Some(error) = &self.overview_error {
                ui.colored_label(RED, error);
            }
            ui.weak(tr!(
                "An application appears here once it has played sound.",
                "Eine Anwendung erscheint hier, sobald sie Ton ausgegeben hat."
            ));
        });
    }

    fn refresh_overview(&mut self) {
        if self
            .overview_at
            .is_some_and(|at| at.elapsed() < MENU_REFRESH)
        {
            return;
        }
        self.overview_at = Some(Instant::now());
        match apps::overview() {
            Ok(overview) => {
                self.overview = overview;
                self.overview_error = None;
            }
            Err(err) => self.overview_error = Some(format!("{err:#}")),
        }
    }

    fn folder_row(&mut self, ui: &mut Ui) {
        let folder = self.engine.out_dir();
        ui.horizontal(|ui| {
            ui.label(tr!("Output folder:", "Zielordner:"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(tr!("Open", "Öffnen")).clicked() {
                    // Ein fehlender Ordner lässt sich sonst nicht anzeigen.
                    let _ = std::fs::create_dir_all(&folder);
                    let _ = open_folder(&folder);
                }
                if ui.button(tr!("Change ...", "Ändern ...")).clicked()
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
                let hint = tr!(
                    "Title change also separates tracks that blend into each other. The application has to report titles; without one, silence splits.",
                    "Titelwechsel trennt auch Stücke, die ineinander übergehen. Die Anwendung muss dafür Titel melden, ohne Titel trennt Stille."
                );
                ui.label(tr!("Split at", "Trennen bei"))
                    .on_hover_text(hint.as_str());
                ui.horizontal(|ui| {
                    let mode = &mut config.split_mode;
                    ui.radio_value(mode, SplitMode::Silence, tr!("Silence", "Stille"))
                        .on_hover_text(hint.as_str());
                    ui.radio_value(mode, SplitMode::Title, tr!("Title change", "Titelwechsel"))
                        .on_hover_text(hint.as_str());
                });
                ui.end_row();
                let mut row = |label: &str, hint: &str, slider: Slider<'_>| {
                    ui.label(label).on_hover_text(hint);
                    ui.add(slider).on_hover_text(hint);
                    ui.end_row();
                };
                row(
                    &tr!("Silence below", "Stille unter"),
                    &tr!(
                        "Anything quieter counts as silence. Increase it if pauses contain noise.",
                        "Leiseres gilt als Stille. Bei Rauschen in den Pausen erhöhen."
                    ),
                    Slider::new(&mut config.threshold_db, -80.0..=-10.0)
                        .step_by(1.0)
                        .suffix(" dBFS"),
                );
                row(
                    &tr!("Split after silence of", "Schnitt nach Stille von"),
                    &tr!(
                        "Increase it if tracks are split in the middle.",
                        "Erhöhen, wenn Stücke mittendrin getrennt werden."
                    ),
                    Slider::new(&mut config.min_gap_s, 0.5..=15.0)
                        .step_by(0.1)
                        .suffix(" s"),
                );
                if config.split_mode == SplitMode::Title {
                    row(
                        &tr!("Search around title change", "Suche um Titelwechsel"),
                        &tr!(
                            "Titles are reported a little early or late. The split is made at the quietest point within this time before and after.",
                            "Titel werden etwas zu früh oder zu spät gemeldet. Geschnitten wird an der leisesten Stelle in dieser Zeit davor und danach."
                        ),
                        Slider::new(&mut config.title_search_s, 0.0..=MAX_TITLE_SEARCH_S)
                            .step_by(0.1)
                            .suffix(" s"),
                    );
                }
                row(
                    &tr!("Minimum length", "Mindestlänge"),
                    &tr!(
                        "Shorter tracks, such as system sounds, are discarded.",
                        "Kürzere Stücke, etwa Systemklänge, werden verworfen."
                    ),
                    Slider::new(&mut config.min_segment_s, 0.0..=120.0)
                        .step_by(1.0)
                        .suffix(" s"),
                );
                row(
                    &tr!("Silence at the edges", "Stille am Rand"),
                    &tr!(
                        "Maximum silence kept before and after the track.",
                        "So viel Stille bleibt höchstens vor und nach dem Stück."
                    ),
                    Slider::new(&mut config.keep_silence_s, 0.0..=3.0)
                        .step_by(0.1)
                        .suffix(" s"),
                );
                row(
                    &tr!("MP3 quality", "MP3-Qualität"),
                    &tr!(
                        "0 = best quality, 9 = smallest file.",
                        "0 = beste Qualität, 9 = kleinste Datei."
                    ),
                    Slider::new(&mut config.mp3_quality, 0..=9),
                );
                let hint = tr!(
                    "Embed the picture the system shows for the title into the MP3.",
                    "Bild, das das System zum Titel anzeigt, in die MP3 einbetten."
                );
                ui.label("Cover").on_hover_text(hint.as_str());
                ui.checkbox(
                    &mut config.embed_cover,
                    tr!("Embed into the MP3", "In die MP3 einbetten"),
                )
                .on_hover_text(hint);
                ui.end_row();
                ui.label("ffmpeg").on_hover_text(tr!(
                    "Name in PATH or full path.",
                    "Name im PATH oder voller Pfad."
                ));
                ui.text_edit_singleline(&mut config.ffmpeg_path);
                ui.end_row();
                ui.label(tr!("Language", "Sprache"));
                ComboBox::from_id_salt("language")
                    .selected_text(language_name(config.language))
                    .show_ui(ui, |ui| {
                        for language in Language::ALL {
                            let name = language_name(language);
                            ui.selectable_value(&mut config.language, language, name);
                        }
                    });
                ui.end_row();
            });
        if ui.button(tr!("Defaults", "Standardwerte")).clicked() {
            *config = Config {
                language: config.language,
                out_dir: config.out_dir.clone(),
                apps: config.apps.clone(),
                ffmpeg_path: config.ffmpeg_path.clone(),
                ..Config::default()
            };
        }
    }

    fn history(&self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.strong(tr!(
                "Tracks since program start",
                "Stücke seit Programmstart"
            ));
            if self.status.encoding > 0 {
                ui.spinner();
                ui.label(tr!("saving", "wird gespeichert"));
            }
        });
        if self.status.history.is_empty() {
            ui.weak(tr!("None yet.", "Noch keine."));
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
                        ui.weak(tr!("Too short, discarded", "Zu kurz, verworfen"));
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
        let (color, title) = match self.status.phase {
            Phase::Off => (GRAY, APP_NAME.to_owned()),
            Phase::Waiting => (AMBER, tr!("Active - {APP_NAME}", "Aktiv - {APP_NAME}")),
            Phase::Recording => (RED, tr!("Recording - {APP_NAME}", "Nimmt auf - {APP_NAME}")),
        };
        // Wechselt mit dem Zustand und mit der Sprache.
        if title != self.shown_title {
            self.shown_title.clone_from(&title);
            ctx.send_viewport_cmd(ViewportCommand::Title(title));
            ctx.send_viewport_cmd(ViewportCommand::Icon(Some(Arc::new(icon(color)))));
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let before = self.config.clone();
        CentralPanel::default().show(ui, |ui| {
            self.status_card(ui);
            ui.add_space(8.0);
            self.apps_menu(ui);
            ui.add_space(4.0);
            self.folder_row(ui);
            ui.separator();
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                CollapsingHeader::new(tr!("Settings", "Einstellungen"))
                    // Sonst klappt der Bereich beim Sprachwechsel zu.
                    .id_salt("settings")
                    .default_open(true)
                    .show(ui, |ui| self.settings(ui));
                ui.add_space(8.0);
                self.history(ui);
            });
        });
        if self.config != before {
            i18n::apply(self.config.language);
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

/// Kurzfassung der Auswahl für den Menüknopf.
fn summary(selected: &BTreeSet<String>) -> String {
    match selected.len() {
        0 => tr!("all", "alle"),
        1..=3 => {
            let names: Vec<_> = selected.iter().map(|app| display_name(app)).collect();
            names.join(", ")
        }
        n => tr!("{n} selected", "{n} ausgewählt"),
    }
}

fn language_name(language: Language) -> String {
    match language {
        Language::Auto => tr!("Same as system", "Wie System"),
        // Immer in der eigenen Sprache, damit man zurückfindet.
        Language::En => "English".into(),
        Language::De => "Deutsch".into(),
    }
}

/// Fenster- und Taskleistensymbol in der Farbe des Zustands.
fn icon(color: Color32) -> IconData {
    const SIZE: u32 = 64;
    IconData {
        rgba: crate::icon::render(SIZE, [color.r(), color.g(), color.b()]),
        width: SIZE,
        height: SIZE,
    }
}
