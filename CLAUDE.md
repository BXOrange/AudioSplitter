# audio-splitter

Nimmt die Systemausgabe per WASAPI-Loopback auf, schneidet an Stille, kodiert zu MP3 und taggt mit Titeln aus der Windows-Mediensteuerung (SMTC). Plan und Phasen: `PLAN.md`.

## Geltungsbereich

Das Tool nimmt nur auf, was auf dem eigenen Rechner ausgegeben wird, und ist für eigenes oder lizenziertes Material gedacht. Es umgeht keinen Kopierschutz und ist nicht auf geschützte Streams zugeschnitten.

## Regeln

- Nur Rust, nur ein Programm. `src/gui.rs` (egui) und `src/headless.rs` enthalten nur Darstellung; die Logik liegt in der Bibliothek.
- Alle Schwellen stehen in `config.toml` (Standardwerte in `src/config.rs`), nicht verstreut im Code.
- Vor jeder Änderung `cargo test` ausführen, danach zusätzlich `cargo clippy --all-targets -- -D warnings`.
- Betriebssystemabhängiger Code gehört nach `src/platform/<system>/`. Jede Plattform stellt dieselben Namen bereit, siehe `src/platform/mod.rs`.
- Nach Änderungen an `platform` oder seinen Aufrufern auch `cargo clippy --all-targets --target aarch64-apple-darwin -- -D warnings` ausführen. Das geht unter Windows, linken und testen nur auf einem Mac.
- Kein `unwrap()` außerhalb von Tests.
- Commits klein halten, eine Phase = ein Commit.

## Hinweise

- macOS ist bisher ein Platzhalter, der baut, aber nicht aufnimmt. Offene Schritte: `src/platform/macos/mod.rs`.
- Fenster und `--headless` nehmen über dieselbe `engine` auf und schneiden laufend (`live`). `silence` und `pipeline::process` schneiden nur noch übrig gebliebene Rohdateien (`process`).
- Das Programm ist eine Konsolenanwendung. `app.manifest` verhindert das Konsolenfenster beim Doppelklick, `build.rs` bettet es ein.
- `src/icon.rs` zeichnet das Symbol für Fenster und EXE. `build.rs` bindet die Datei ebenfalls ein, deshalb darf sie nur die Standardbibliothek verwenden.
- `config.toml` wird von der GUI komplett neu geschrieben. Neue Einträge samt Kommentar deshalb auch in `Config::to_toml` ergänzen.
- `windows` bleibt auf der Version, die `wasapi` verwendet (derzeit 0.62), sonst wird die Crate doppelt gebaut.
- Loopback des ganzen Geräts liefert keine Pakete, wenn keine App einen Audiostream offen hat (gemessen). `mixer` füllt solche Pausen mit Nullen.
- Loopback einer Anwendung liefert immer Pakete, auch bei Stille und nach deren Ende (gemessen). `capture` gleicht deshalb regelmäßig mit den laufenden Prozessen ab. Pro Anwendung gibt es einen Stream, `mixer` summiert sie.
- Ein Stream umfasst auch Kindprozesse. `apps::roots` verhindert, dass Ton doppelt aufgenommen wird.
- Cover: `Timeline` sammelt alle Bilder eines Abschnitts im Speicher, verwendet wird das erste eigene, der Rest wird nach dem Stück verworfen (`forget_before`).
- Tests, die kodieren, brauchen ffmpeg im PATH.
