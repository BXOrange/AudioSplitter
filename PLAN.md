# Plan: Systemaudio-Recorder in Rust (Stille-Erkennung, Titel-Tagging)

## Context

Der vorhandene Python-Plan soll als Rust-Variante umgesetzt werden: Systemaudio per WASAPI-Loopback aufnehmen, an Stille schneiden, als MP3 kodieren und mit Titeln aus der Windows-Mediensteuerung (SMTC) taggen. Ergebnis ist eine einzelne `audio-splitter.exe`, die zur Laufzeit nur ffmpeg braucht.

**Geltungsbereich (kommt auch in die CLAUDE.md):** Das Tool nimmt nur auf, was auf dem eigenen Rechner ausgegeben wird, und ist für eigenes oder lizenziertes Material gedacht. Es umgeht keinen Kopierschutz und ist nicht auf geschützte Streams zugeschnitten.

**Ausgangslage:** `d:\Workspace\LoopBackTool` ist leer und kein Git-Repo. Rust, ffmpeg und die MSVC Build Tools wurden nicht gefunden; git und winget sind da.

## Was sich gegenüber dem Python-Plan ändert

| Python | Rust | Grund |
|---|---|---|
| sounddevice | `wasapi` 0.28 | Loopback ist dokumentiert: Gerät `Direction::Render`, Stream `Direction::Capture` |
| winsdk | `windows` (`Media_Control`) | offizielle WinRT-Bindings |
| mutagen | `id3` 1.17 | schreibt ID3v2 |
| numpy, soundfile | entfällt | RMS in eigenem Code; PCM geht per stdin an ffmpeg, ohne Zwischen-WAVs |
| argparse, tomllib, pytest | `clap`, `serde` + `toml`, `cargo test` | Standard in Rust |

Dazu `anyhow`, `ctrlc` und `tempfile`.

Fünf inhaltliche Korrekturen:

1. **SMTC läuft während der Aufnahme.** Im Original wird erst nach Strg+C geschnitten; dann sind die Titel früherer Segmente nicht mehr abfragbar. Ein Thread fragt deshalb alle 500 ms ab und schreibt eine Zeitleiste `(Position, Titel, Interpret, Album)`. Das ersetzt die Wartelogik mit 0,5 s und 3 s.
2. **Stille wird aufgefüllt.** Loopback liefert oft keine Pakete, wenn nichts abgespielt wird. Ohne Auffüllen mit Nullen nach Uhrzeit würden Pausen verschwinden und nie als Lücke erkannt.
3. **Puffer auf Platte statt im RAM.** 48 kHz Stereo als f32 ergibt etwa 1,4 GB pro Stunde. Die Aufnahme geht in eine rohe `.f32`-Datei und wird blockweise verarbeitet.
4. **Ränder werden gekürzt.** An jedem Segmentrand bleiben höchstens 0,5 s Stille, nie über die Lückenmitte hinaus. Sonst bliebe die halbe Wartezeit vor dem ersten Titel in der Datei.
5. **Mindestlänge ist ein Parameter.** Der 10-s-Test mit zwei erwarteten Dateien widerspricht sonst der Regel „unter 10 s verwerfen“.

## Struktur

```
LoopBackTool/
├── CLAUDE.md, PLAN.md, config.toml, Cargo.toml, .gitignore
├── src/
│   ├── main.rs       # CLI (clap), dünn
│   ├── lib.rs        # Module, für Integrationstests
│   ├── config.rs     # config.toml mit Standardwerten
│   ├── silence.rs    # RMS-Pegel, Lücken
│   ├── splitter.rs   # Segmente planen, ffmpeg aufrufen
│   ├── tagger.rs     # ID3-Tags, Dateinamen
│   ├── metadata.rs   # SMTC, Zeitleiste, Zuordnung
│   ├── recorder.rs   # WASAPI-Loopback
│   └── pipeline.rs   # Aufnahme → Lücken → Segmente → Dateien
└── tests/pipeline.rs # synthetische Aufnahme bis getaggte MP3
```

Modultests stehen in Rust in der jeweiligen Datei (`#[cfg(test)]`).

`config.toml`: `threshold_db = -45.0`, `min_gap_s = 2.0`, `block_ms = 50`, `min_segment_s = 10.0`, `keep_silence_s = 0.5`, `mp3_quality = 2`, `smtc_poll_ms = 500`, `ffmpeg_path = "ffmpeg"`.

## Phasen

Jede Phase endet mit grünem `cargo test` und `cargo clippy --all-targets -- -D warnings` und genau einem Commit.

### Phase 0: Vorbereitung
```powershell
winget install Rustlang.Rustup
winget install Gyan.FFmpeg
winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```
- Die Build Tools liefern den Linker, sind mehrere GB groß und verlangen Administratorrechte. Danach ein neues Terminal öffnen.
- In VS Code die Erweiterung `rust-analyzer` installieren.
- Metadaten-Test: Datei abspielen und prüfen, ob im Lautstärke-Flyout ein Titel erscheint.

### Phase 1: Gerüst und Loopback-Probe
- `git init`, `cargo init --name audio-splitter`, dann CLAUDE.md, `config.toml`, `config.rs` und dieser Plan als `PLAN.md`.
- CLAUDE.md: Geltungsbereich; nur Rust, keine GUI; Schwellen nur in `config.toml`; vor jeder Änderung `cargo test`; kein `unwrap()` außerhalb von Tests; eine Phase = ein Commit.
- `examples/loopback_probe.rs` nimmt 5 s auf und gibt Format, Paketzahl und Spitzenpegel aus, einmal mit und einmal ohne Wiedergabe. Das klärt das größte Risiko zuerst.

> Lies CLAUDE.md und PLAN.md. Setze Phase 1 um und führe die Loopback-Probe aus.

### Phase 2: Stille-Erkennung
- `find_gaps(samples: &[f32], channels, sr, threshold_db, min_gap_s) -> Vec<Gap>` mit `Gap { start_s, end_s }`. Darunter liegt ein `GapFinder`, der Blöcke nacheinander annimmt, damit lange Aufnahmen nicht in den RAM müssen.
- Tests: Ton / 3 s Stille / Ton ergibt eine Lücke von ca. 3 s; 0,5 s Pause ergibt keine; nur Stille; leere Eingabe; Stille am Anfang und Ende; gleiches Ergebnis bei beliebiger Blockaufteilung.

> Implementiere src/silence.rs gemäß Phase 2 in PLAN.md, mit Tests aus synthetischen Signalen.

### Phase 3: Splitter und Tagger
- `plan_segments(gaps, total_s, min_segment_s, keep_silence_s) -> Vec<Segment>` ist rein rechnerisch und ohne ffmpeg testbar.
- `encode_mp3` startet ffmpeg mit `-f f32le -ar <sr> -ac <ch> -i pipe:0 -codec:a libmp3lame -q:a 2`. stderr wird parallel gelesen, damit nichts blockiert. Fehlt ffmpeg, nennt die Meldung den winget-Befehl.
- Der Tagger setzt Titel, Interpret, Album und Tracknummer. Dateinamen werden von verbotenen Zeichen und reservierten Windows-Namen bereinigt; bestehende Dateien werden nicht überschrieben.
- Tests: 10-s-Signal mit einer Lücke und `min_segment_s = 1` ergibt zwei MP3s; Tags schreiben und zurücklesen; Dateinamen-Fälle.

> Implementiere src/splitter.rs und src/tagger.rs gemäß Phase 3 in PLAN.md, mit Tests.

### Phase 4: Metadaten über SMTC
- Trait `MetadataSource { fn current(&self) -> Option<TrackInfo> }`. `SmtcSource` nutzt `GlobalSystemMediaTransportControlsSessionManager`, `GetCurrentSession` und `TryGetMediaPropertiesAsync`. Fehler oder fehlende Session ergeben `None`.
- `assign_titles(segments, timeline)` nimmt pro Segment den Titel mit der längsten Überlappung. Fehlt er oder ist er derselbe wie im vorherigen Segment, greift wie im Original der Fallback `Track 01 <Zeitstempel>`.
- Tests mit Fake-Quelle: normaler Wechsel, verspäteter Titel, keine Session, unveränderter Titel. Echtes SMTC wird manuell geprüft.

> Implementiere src/metadata.rs gemäß Phase 4 in PLAN.md, mit Tests über eine Fake-Quelle.

### Phase 5: Aufnahme und CLI
- `recorder.rs`: `AudioClient::new_default_device_client(Direction::Render)`, dann `initialize_client` mit `Direction::Capture` und `PollingShared { autoconvert: true, .. }`, f32 Stereo in der Samplerate des Geräts. Polling, weil der Event-Modus für Loopback nicht dokumentiert ist.
- Das Auffüllen ist eine eigene Funktion `padding_frames(elapsed, written, sr)` mit Test. Ein gemeinsamer Frame-Zähler gibt auch der SMTC-Zeitleiste ihre Position.
- CLI:
  - `audio-splitter record --out .\aufnahmen [--manual-titles titel.txt] [--config …]`: Aufnahme bis Strg+C, danach Verarbeitung.
  - `audio-splitter process <datei.f32>`: verarbeitet eine Rohaufnahme erneut, etwa mit anderer Schwelle. Format und Zeitleiste liegen als JSON daneben (dafür `serde_json`).
- Die Rohdatei wird erst nach vollständig erfolgreicher Verarbeitung gelöscht; `--keep-raw` behält sie.
- `titel.txt`: eine Zeile pro Titel, `Interpret - Titel` oder nur `Titel`; hat Vorrang vor SMTC.

> Implementiere src/recorder.rs, src/pipeline.rs und src/main.rs gemäß Phase 5 in PLAN.md. Strg+C muss die Aufnahme sauber beenden und die Verarbeitung starten.

### Phase 6: Abnahme
Siehe Verifikation. Danach `cargo build --release` und eine kurze README mit Installation und Aufruf.

### Phase 7: GUI (nachträglich ergänzt)
- `audio-splitter-gui.exe` mit egui, die CLI bleibt unverändert.
- Aktiv schalten: auf Ton warten, aufnehmen, nach jeder Lücke sofort speichern, weiter warten (`live.rs`, `engine.rs`).
- Anzeige von Zustand, Pegel, Titel und gespeicherten Stücken; Einstellungen gelten sofort und landen in `config.toml`.

### Phase 8: Ein Programm (nachträglich ergänzt)
- `audio-splitter.exe` öffnet das Fenster, mit `--headless` läuft es ohne, sofort aktiv bis Strg+C. Beide nutzen `engine`.
- Der Befehl `record` mit dem Schnitt nach der Aufnahme entfällt. `process` bleibt, um Rohdateien nach einem Fehler zu retten.

### Phase 9: App-Auswahl (nachträglich ergänzt)
- Menü mit Checkboxen im Fenster, `--app` ohne Fenster. Die Auswahl steht als `apps` in `config.toml`, leer heißt alles.
- Ein Stream pro Anwendung (`capture.rs`), zeitgleich gemischt (`mixer.rs`). Anwendungen dürfen während der Aufnahme starten und enden.
- Titel laufender, nicht gewählter Anwendungen werden ignoriert, soweit Windows das Programm erkennen lässt.

### Phase 10: Cover (nachträglich ergänzt)
- Bild aus der Windows-Mediensteuerung (`cover.rs`), bei jeder Titelabfrage mitgelesen.
- Pro Stück zählt das erste Bild. Ein vom vorherigen Stück übernommenes zählt nur, wenn kein anderes kommt.
- Abschaltbar mit `embed_cover`, Anzeige neben dem Titel.

### Phase 11: Plattformen trennen (nachträglich ergänzt)
- Aller Windows-Code liegt in `src/platform/windows/`, das Verhalten bleibt gleich.
- `src/platform/macos/` ist ein Platzhalter mit denselben Namen. Die offenen Schritte stehen dort in `mod.rs`.

## Verifikation

1. **Automatisch:** `cargo test` und clippy ohne Fehler. `tests/pipeline.rs` baut 3 × 20 s Ton mit 3 s Stille und erwartet drei getaggte MP3s von je ca. 20–21 s.
2. **Echte Aufnahme mit Metadaten:** Drei Testtitel mit Tags per ffmpeg erzeugen und im Windows Media Player mit je 3 s Pause abspielen. Erwartung: drei MP3s mit korrektem Titel und Interpret.
3. **Ohne Metadaten:** dieselben Dateien mit `ffplay` abspielen. Erwartung: drei Dateien mit Fallback-Namen.
4. **Pause ohne Wiedergabe:** Player zwischen zwei Titeln 5 s ganz stoppen. Erwartung: Die Lücke wird erkannt.
5. **Tags:** in Mp3tag oder mit `ffprobe` prüfen.

Schritte 2 bis 4 spielen hörbar Ton ab; andere Audioquellen müssen dabei stumm sein.

## Grenzen

- Geschnitten wird nur an Stille. Nahtlos ineinander übergehende Titel bleiben eine Datei.
- Lange Pausen innerhalb eines Stücks trennen es; der zweite Teil erhält den Fallback-Namen. Abhilfe ist ein höheres `min_gap_s`.
