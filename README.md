# audio-splitter

Records whatever your Windows computer is playing, splits the recording at silence or when the title changes, and saves each track as an MP3 with title, artist and album.

Only for material you own or have licensed. The tool does not circumvent copy protection.

## Installation

Requirements: Windows 10 (1809) or later, ffmpeg, and Rust plus the MSVC Build Tools for building.

```powershell
winget install Gyan.FFmpeg
winget install Rustlang.Rustup
winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

In a new terminal:

```powershell
cargo build --release
```

The program is then at `target\release\audio-splitter.exe`.

### macOS (in progress)

On macOS the program **cannot record yet**. The current state is for development and lives on the `crossplatform` branch. It has not been tested on a Mac.

Requirements: Rust, [Homebrew](https://brew.sh) and the Xcode Command Line Tools (`xcode-select --install`). The planned recording will need macOS 14.2 or later.

```sh
brew install ffmpeg
git clone https://github.com/BXOrange/AudioSplitter
cd AudioSplitter
git switch crossplatform
cargo test
cargo run
```

The window should open. Activating it shows a message that recording is not implemented yet. The open steps are listed in [src/platform/macos/mod.rs](src/platform/macos/mod.rs).

## Language

The program is in English. On a German system it switches to German automatically. To choose a language yourself, use **Language** in the window settings or `language` in `config.toml`:

| Value | Language |
|---|---|
| `"auto"` | German on German systems, otherwise English (default) |
| `"en"` | English |
| `"de"` | German |

## With a window

Start `audio-splitter.exe` and click **Activate**. The program then waits for sound, records it and saves each track as soon as it ends. After that it waits for the next one. Nothing is written to disk while waiting.

| Color | State |
|---|---|
| Gray | Off |
| Yellow | Active, waiting for sound |
| Red | Recording |

The taskbar icon, a note cut in two, shows the same color. The level meter has a line at the silence threshold: the level must be to the left of it during pauses and to the right of it during music.

Settings take effect immediately and are saved in `config.toml`. When you deactivate or close the program, a track in progress is still saved.

## Without a window

```powershell
# Active immediately, Ctrl+C quits
audio-splitter --headless

# Different output folder
audio-splitter --headless --out D:\Music
```

Ctrl+C still saves a track in progress. If you close the console window instead, only the raw file is left.

## Only certain applications

In the **Applications** menu you choose which programs are recorded. With nothing selected, everything is. The selection is saved and may change during a recording. A selected program does not have to be running yet.

```powershell
audio-splitter --headless --app spotify --app vlc
```

- The menu shows programs that have played sound since they were started.
- Several selected programs end up together in one recording.
- For a browser, the selection applies to all tabs.
- Sound from programs started by the selected one is included, such as games started by Steam.
- A newly started program is detected within half a second.
- Requires Windows 10 version 2004 or later.

## More options

```powershell
# Provide the titles yourself, one line per track: "Artist - Title" or "Title"
audio-splitter --manual-titles titles.txt

# Split a leftover raw recording, for example after a crash
audio-splitter process ".\aufnahmen\aufnahme 2026-01-31 20-15-00.f32"
```

`--manual-titles` and `--config` work with and without a window.

If you record everything, mute other sound sources first, including system sounds. The track in progress is stored as a raw recording in the output folder (about 1.4 GB per hour) and deleted once it has been saved as an MP3.

## Where to split

Under **Split at** in the window settings, or with `split_mode` in `config.toml`, you choose what separates the tracks. You can switch at any time, even during a recording.

| Value | Splits |
|---|---|
| `"silence"` | after `min_gap_s` of silence (default) |
| `"title"` | when the app reports a new title |

With `"title"`:

- Tracks that blend into each other are separated too, and quiet passages do not split a track.
- Apps report the title a little early or late. The split is therefore made at the quietest point up to `title_search_s` before or after the change. If tracks blend without a pause, it can be off by that much.
- While no title is reported, for example because playback is paused or the app does not provide any, silence splits as usual.
- If the same track repeats, the title does not change and everything stays in one file.

`process` always splits at silence.

## Titles

Titles come from the Windows media controls. If the volume flyout shows no title during playback, the app does not provide any. Titles of paused apps are ignored. The track is then called `Track 01 <start time>`, and also if the title has not changed since the previous track.

## Covers

If the app provides a picture, it is embedded into the MP3 as the cover. If it reports several during one track, the first one counts. It is the same thumbnail as in the volume flyout, so it is usually small. Tracks with fallback names and recordings rescued with `process` have no cover. You can turn covers off in the window or with `embed_cover = false`.

## Settings

All thresholds are in `config.toml`, with comments. The program uses the file given with `--config`, otherwise the one in the current folder, otherwise the one next to the program.

- Tracks are split in the middle: increase `min_gap_s`.
- Pauses with noise are not detected: increase `threshold_db`, e.g. to `-40.0`.
- Tracks that blend into each other stay one file: set `split_mode` to `"title"`.

## License

[MIT](LICENSE)
