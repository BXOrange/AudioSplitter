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

## Aufruf

```powershell
# Aufnehmen, Strg+C beendet und startet die Verarbeitung
audio-splitter record --out .\aufnahmen

# Titel selbst vorgeben, eine Zeile pro Stück: "Interpret - Titel" oder "Titel"
audio-splitter record --manual-titles titel.txt

# Rohaufnahme behalten und mit anderen Schwellen erneut schneiden
audio-splitter record --keep-raw
audio-splitter process ".\aufnahmen\aufnahme 2026-01-31 20-15-00.f32" --config andere.toml
```

Während der Aufnahme alle anderen Tonquellen stummschalten, auch Systemklänge. Die Rohaufnahme braucht etwa 1,4 GB pro Stunde und wird nach erfolgreicher Verarbeitung gelöscht.

## Titel

Die Titel kommen aus der Windows-Mediensteuerung. Zeigt das Lautstärke-Flyout beim Abspielen keinen Titel an, liefert die App keine Daten. Titel angehaltener Apps werden ignoriert. Das Stück heißt dann `Track 01 <Startzeit>`, ebenso wenn sich der Titel seit dem vorherigen Stück nicht geändert hat.

## Einstellungen

Alle Schwellen stehen kommentiert in `config.toml`. Die Datei wird aus dem aktuellen Ordner gelesen oder per `--config` angegeben.

- Stücke werden mittendrin getrennt: `min_gap_s` erhöhen.
- Pausen mit Rauschen werden nicht erkannt: `threshold_db` erhöhen, z. B. auf `-40.0`.
- Nahtlos ineinander übergehende Stücke bleiben eine Datei.
