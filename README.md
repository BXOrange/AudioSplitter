# audio-splitter

Nimmt unter Windows auf, was der Rechner gerade ausgibt, schneidet die Aufnahme an Stille und speichert jedes Stück als MP3 mit Titel, Interpret und Album.

Nur für eigenes oder lizenziertes Material. Das Tool umgeht keinen Kopierschutz.

## Installation

Voraussetzungen: Windows 10 (1809) oder neuer, ffmpeg, zum Bauen Rust und die MSVC Build Tools.

```powershell
winget install Gyan.FFmpeg
winget install Rustlang.Rustup
winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

In einem neuen Terminal:

```powershell
cargo build --release
```

Das Programm liegt danach unter `target\release\audio-splitter.exe`.

### macOS (in Arbeit)

Unter macOS kann das Programm noch **nicht aufnehmen**. Der Stand dient der Entwicklung und liegt auf dem Branch `crossplatform`. Auf einem Mac getestet ist er noch nicht.

Voraussetzungen: Rust, [Homebrew](https://brew.sh) und die Xcode Command Line Tools (`xcode-select --install`). Für die geplante Aufnahme wird macOS 14.2 oder neuer nötig sein.

```sh
brew install ffmpeg
git clone https://github.com/BXOrange/AudioSplitter
cd AudioSplitter
git switch crossplatform
cargo test
cargo run
```

Das Fenster sollte sich öffnen. Beim Aktivschalten erscheint die Meldung, dass die Aufnahme noch nicht umgesetzt ist. Die offenen Schritte stehen in [src/platform/macos/mod.rs](src/platform/macos/mod.rs).

## Mit Fenster

`audio-splitter.exe` starten und **Aktiv schalten**. Das Programm wartet dann auf Ton, nimmt ihn auf und speichert jedes Stück, sobald es zu Ende ist. Danach wartet es auf das nächste. Beim Warten wird nichts auf die Platte geschrieben.

| Farbe | Zustand |
|---|---|
| Grau | Aus |
| Gelb | Aktiv, wartet auf Ton |
| Rot | Nimmt auf |

Die Farbe zeigt auch das Symbol in der Taskleiste, eine durchgeschnittene Note. Der Pegelbalken hat einen Strich bei der Stille-Schwelle: In Pausen muss der Pegel links davon liegen, bei Musik rechts.

Einstellungen gelten sofort und werden in `config.toml` gespeichert. Beim Inaktivschalten oder Schließen wird ein laufendes Stück noch gespeichert.

## Ohne Fenster

```powershell
# Sofort aktiv, Strg+C beendet
audio-splitter --headless

# Anderer Zielordner
audio-splitter --headless --out D:\Musik
```

Strg+C speichert ein laufendes Stück noch. Wird stattdessen das Konsolenfenster geschlossen, bleibt davon nur die Rohdatei übrig.

## Nur bestimmte Anwendungen

Im Menü **Anwendungen** legst du per Checkbox fest, welche Programme aufgenommen werden. Ohne Auswahl ist es alles. Die Auswahl wird gespeichert und darf sich auch während der Aufnahme ändern. Ein gewähltes Programm muss noch nicht laufen.

```powershell
audio-splitter --headless --app spotify --app vlc
```

- Das Menü zeigt Programme, die seit ihrem Start Ton ausgegeben haben.
- Mehrere gewählte Programme landen zusammen in einer Aufnahme.
- Beim Browser gilt die Auswahl für alle Tabs.
- Ton von Programmen, die das gewählte selbst gestartet hat, gehört dazu, etwa Spiele bei Steam.
- Ein neu gestartetes Programm wird nach höchstens einer halben Sekunde erkannt.
- Nötig ist Windows 10 Version 2004 oder neuer.

## Weitere Angaben

```powershell
# Titel selbst vorgeben, eine Zeile pro Stück: "Interpret - Titel" oder "Titel"
audio-splitter --manual-titles titel.txt

# Übrig gebliebene Rohaufnahme schneiden, etwa nach einem Absturz
audio-splitter process ".\aufnahmen\aufnahme 2026-01-31 20-15-00.f32"
```

`--manual-titles` und `--config` gehen mit und ohne Fenster.

Wird alles aufgenommen, vorher andere Tonquellen stummschalten, auch Systemklänge. Das laufende Stück liegt als Rohaufnahme im Zielordner (etwa 1,4 GB pro Stunde) und wird nach dem Speichern als MP3 gelöscht.

## Titel

Die Titel kommen aus der Windows-Mediensteuerung. Zeigt das Lautstärke-Flyout beim Abspielen keinen Titel an, liefert die App keine Daten. Titel angehaltener Apps werden ignoriert. Das Stück heißt dann `Track 01 <Startzeit>`, ebenso wenn sich der Titel seit dem vorherigen Stück nicht geändert hat.

## Cover

Liefert die App ein Bild, wird es als Cover in die MP3 eingebettet. Meldet sie während eines Stücks mehrere, zählt das erste. Es ist dasselbe Vorschaubild wie im Lautstärke-Flyout, also meist klein. Stücke mit Fallback-Namen und mit `process` gerettete Aufnahmen haben kein Cover. Abschalten lässt es sich im Fenster oder mit `embed_cover = false`.

## Einstellungen

Alle Schwellen stehen kommentiert in `config.toml`. Verwendet wird die Datei im aktuellen Ordner, sonst die neben dem Programm, oder die mit `--config` angegebene.

- Stücke werden mittendrin getrennt: `min_gap_s` erhöhen.
- Pausen mit Rauschen werden nicht erkannt: `threshold_db` erhöhen, z. B. auf `-40.0`.
- Nahtlos ineinander übergehende Stücke bleiben eine Datei.

## Lizenz

[MIT](LICENSE)
