# audio-splitter

Nimmt die Systemausgabe per WASAPI-Loopback auf, schneidet an Stille, kodiert zu MP3 und taggt mit Titeln aus der Windows-Mediensteuerung (SMTC). Plan und Phasen: `PLAN.md`.

## Geltungsbereich

Das Tool nimmt nur auf, was auf dem eigenen Rechner ausgegeben wird, und ist für eigenes oder lizenziertes Material gedacht. Es umgeht keinen Kopierschutz und ist nicht auf geschützte Streams zugeschnitten.

## Regeln

- Nur Rust. Die GUI (`src/bin/audio-splitter-gui.rs`, egui) enthält nur Darstellung; die Logik liegt in der Bibliothek.
- Alle Schwellen stehen in `config.toml` (Standardwerte in `src/config.rs`), nicht verstreut im Code.
- Vor jeder Änderung `cargo test` ausführen, danach zusätzlich `cargo clippy --all-targets -- -D warnings`.
- Kein `unwrap()` außerhalb von Tests.
- Commits klein halten, eine Phase = ein Commit.

## Hinweise

- Zwei Wege zum Schneiden: Die CLI nimmt alles auf und schneidet danach (`silence`, `pipeline`). Die GUI schneidet laufend und schreibt nur bei Ton (`live`, `engine`).
- `config.toml` wird von der GUI komplett neu geschrieben. Neue Einträge samt Kommentar deshalb auch in `Config::to_toml` ergänzen.
- `windows` bleibt auf der Version, die `wasapi` verwendet (derzeit 0.62), sonst wird die Crate doppelt gebaut.
- Loopback liefert keine Pakete, wenn keine App einen Audiostream offen hat (gemessen). Der Recorder füllt solche Pausen mit Nullen.
- Tests, die kodieren, brauchen ffmpeg im PATH.
