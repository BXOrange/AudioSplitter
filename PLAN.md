# Plan: system audio recorder in Rust (silence detection, title tagging)

## Context

The existing Python plan is to be implemented as a Rust variant: record system audio via WASAPI loopback, split it at silence, encode it as MP3 and tag it with titles from the Windows media controls (SMTC). The result is a single `audio-splitter.exe` that only needs ffmpeg at runtime.

**Scope (also goes into CLAUDE.md):** The tool only records what is played on the user's own computer and is meant for material they own or have licensed. It does not circumvent copy protection and is not tailored to protected streams.

**Starting point:** `d:\Workspace\LoopBackTool` is empty and not a Git repository. Rust, ffmpeg and the MSVC Build Tools were not found; git and winget are available.

## What changes compared to the Python plan

| Python | Rust | Reason |
|---|---|---|
| sounddevice | `wasapi` 0.28 | Loopback is documented: device `Direction::Render`, stream `Direction::Capture` |
| winsdk | `windows` (`Media_Control`) | official WinRT bindings |
| mutagen | `id3` 1.17 | writes ID3v2 |
| numpy, soundfile | dropped | RMS in our own code; PCM goes to ffmpeg via stdin, without intermediate WAVs |
| argparse, tomllib, pytest | `clap`, `serde` + `toml`, `cargo test` | standard in Rust |

Plus `anyhow`, `ctrlc` and `tempfile`.

Five corrections to the content:

1. **SMTC runs during the recording.** In the original, splitting only happens after Ctrl+C; by then the titles of earlier segments can no longer be queried. A thread therefore queries every 500 ms and writes a timeline `(position, title, artist, album)`. This replaces the waiting logic with 0.5 s and 3 s.
2. **Silence is filled in.** Loopback often delivers no packets when nothing is playing. Without filling with zeros by clock time, pauses would disappear and never be detected as gaps.
3. **Buffer on disk instead of in RAM.** 48 kHz stereo as f32 is about 1.4 GB per hour. The recording goes into a raw `.f32` file and is processed in blocks.
4. **Edges are trimmed.** At most 0.5 s of silence remains at each segment edge, never beyond the middle of the gap. Otherwise half the waiting time before the first title would stay in the file.
5. **The minimum length is a parameter.** Otherwise the 10 s test with two expected files contradicts the rule "discard below 10 s".

## Structure

```
LoopBackTool/
├── CLAUDE.md, PLAN.md, config.toml, Cargo.toml, .gitignore
├── src/
│   ├── main.rs       # CLI (clap), thin
│   ├── lib.rs        # modules, for integration tests
│   ├── config.rs     # config.toml with defaults
│   ├── silence.rs    # RMS level, gaps
│   ├── splitter.rs   # plan segments, call ffmpeg
│   ├── tagger.rs     # ID3 tags, file names
│   ├── metadata.rs   # SMTC, timeline, assignment
│   ├── recorder.rs   # WASAPI loopback
│   └── pipeline.rs   # recording → gaps → segments → files
└── tests/pipeline.rs # synthetic recording to tagged MP3
```

In Rust, unit tests live in the respective file (`#[cfg(test)]`).

`config.toml`: `threshold_db = -45.0`, `min_gap_s = 2.0`, `block_ms = 50`, `min_segment_s = 10.0`, `keep_silence_s = 0.5`, `mp3_quality = 2`, `smtc_poll_ms = 500`, `ffmpeg_path = "ffmpeg"`.

## Phases

Each phase ends with a green `cargo test` and `cargo clippy --all-targets -- -D warnings` and exactly one commit.

### Phase 0: Preparation
```powershell
winget install Rustlang.Rustup
winget install Gyan.FFmpeg
winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```
- The Build Tools provide the linker, are several GB in size and require administrator rights. Open a new terminal afterwards.
- Install the `rust-analyzer` extension in VS Code.
- Metadata test: play a file and check whether a title appears in the volume flyout.

### Phase 1: Skeleton and loopback probe
- `git init`, `cargo init --name audio-splitter`, then CLAUDE.md, `config.toml`, `config.rs` and this plan as `PLAN.md`.
- CLAUDE.md: scope; Rust only, no GUI; thresholds only in `config.toml`; `cargo test` before every change; no `unwrap()` outside of tests; one phase = one commit.
- `examples/loopback_probe.rs` records 5 s and prints the format, packet count and peak level, once with and once without playback. This settles the biggest risk first.

> Read CLAUDE.md and PLAN.md. Implement phase 1 and run the loopback probe.

### Phase 2: Silence detection
- `find_gaps(samples: &[f32], channels, sr, threshold_db, min_gap_s) -> Vec<Gap>` with `Gap { start_s, end_s }`. Underneath is a `GapFinder` that accepts blocks one after another, so long recordings do not have to fit into RAM.
- Tests: tone / 3 s silence / tone yields one gap of about 3 s; a 0.5 s pause yields none; silence only; empty input; silence at the start and end; same result for any block division.

> Implement src/silence.rs according to phase 2 in PLAN.md, with tests from synthetic signals.

### Phase 3: Splitter and tagger
- `plan_segments(gaps, total_s, min_segment_s, keep_silence_s) -> Vec<Segment>` is pure calculation and can be tested without ffmpeg.
- `encode_mp3` starts ffmpeg with `-f f32le -ar <sr> -ac <ch> -i pipe:0 -codec:a libmp3lame -q:a 2`. stderr is read in parallel so that nothing blocks. If ffmpeg is missing, the message names the winget command.
- The tagger sets title, artist, album and track number. Forbidden characters and reserved Windows names are removed from file names; existing files are not overwritten.
- Tests: a 10 s signal with one gap and `min_segment_s = 1` yields two MP3s; write tags and read them back; file name cases.

> Implement src/splitter.rs and src/tagger.rs according to phase 3 in PLAN.md, with tests.

### Phase 4: Metadata via SMTC
- Trait `MetadataSource { fn current(&self) -> Option<TrackInfo> }`. `SmtcSource` uses `GlobalSystemMediaTransportControlsSessionManager`, `GetCurrentSession` and `TryGetMediaPropertiesAsync`. Errors or a missing session yield `None`.
- `assign_titles(segments, timeline)` takes the title with the longest overlap for each segment. If it is missing or the same as in the previous segment, the fallback `Track 01 <timestamp>` applies, as in the original.
- Tests with a fake source: normal change, late title, no session, unchanged title. Real SMTC is checked manually.

> Implement src/metadata.rs according to phase 4 in PLAN.md, with tests using a fake source.

### Phase 5: Recording and CLI
- `recorder.rs`: `AudioClient::new_default_device_client(Direction::Render)`, then `initialize_client` with `Direction::Capture` and `PollingShared { autoconvert: true, .. }`, f32 stereo at the sample rate of the device. Polling, because event mode is not documented for loopback.
- Filling is a separate function `padding_frames(elapsed, written, sr)` with a test. A shared frame counter also gives the SMTC timeline its position.
- CLI:
  - `audio-splitter record --out .\aufnahmen [--manual-titles titel.txt] [--config …]`: records until Ctrl+C, then processes.
  - `audio-splitter process <file.f32>`: processes a raw recording again, for example with a different threshold. Format and timeline are stored next to it as JSON (hence `serde_json`).
- The raw file is only deleted after processing has succeeded completely; `--keep-raw` keeps it.
- `titel.txt`: one line per title, `Artist - Title` or just `Title`; takes precedence over SMTC.

> Implement src/recorder.rs, src/pipeline.rs and src/main.rs according to phase 5 in PLAN.md. Ctrl+C must end the recording cleanly and start the processing.

### Phase 6: Acceptance
See Verification. Then `cargo build --release` and a short README with installation and usage.

### Phase 7: GUI (added later)
- `audio-splitter-gui.exe` with egui, the CLI stays unchanged.
- Activate: wait for sound, record, save immediately after each gap, keep waiting (`live.rs`, `engine.rs`).
- Shows state, level, title and saved tracks; settings take effect immediately and end up in `config.toml`.

### Phase 8: One program (added later)
- `audio-splitter.exe` opens the window, with `--headless` it runs without one, active immediately until Ctrl+C. Both use `engine`.
- The `record` command with splitting after the recording is dropped. `process` stays, to rescue raw files after an error.

### Phase 9: App selection (added later)
- Menu with checkboxes in the window, `--app` without a window. The selection is stored as `apps` in `config.toml`, empty means everything.
- One stream per application (`capture.rs`), mixed in sync (`mixer.rs`). Applications may start and exit during the recording.
- Titles of running applications that are not selected are ignored, as far as Windows reveals the program.

### Phase 10: Covers (added later)
- Picture from the Windows media controls (`cover.rs`), read with every title query.
- The first picture per track counts. One carried over from the previous track only counts if no other arrives.
- Can be turned off with `embed_cover`, shown next to the title.

### Phase 11: Separate the platforms (added later)
- All Windows code is in `src/platform/windows/`, the behavior stays the same.
- `src/platform/macos/` is a placeholder with the same names. The open steps are listed there in `mod.rs`.

### Phase 12: Languages (added later)
- Program texts in English and German (`i18n.rs`), both next to each other in the code. English is the default, German is used on German systems.
- Can be set with `language` in `config.toml` or in the window, where it takes effect immediately.
- Documentation and the comments in `config.toml` are in English.

### Phase 13: Split at title changes (added later)
- `split_mode` in `config.toml` or in the window: `silence` as before, or `title`.
- `live.rs` keeps the last seconds in memory and cuts at the quietest block within `title_search_s` around the reported change. The sound after it goes to the next track.
- In title mode, silence only splits while no title is reported. Otherwise a stopped player would be recorded forever.

## Verification

1. **Automatic:** `cargo test` and clippy without errors. `tests/pipeline.rs` builds 3 × 20 s of tone with 3 s of silence and expects three tagged MP3s of about 20–21 s each.
2. **Real recording with metadata:** Create three test tracks with tags using ffmpeg and play them in Windows Media Player with a 3 s pause between them. Expected: three MP3s with the correct title and artist.
3. **Without metadata:** play the same files with `ffplay`. Expected: three files with fallback names.
4. **Pause without playback:** stop the player completely for 5 s between two tracks. Expected: the gap is detected.
5. **Tags:** check in Mp3tag or with `ffprobe`.

Steps 2 to 4 play audible sound; other audio sources must be muted.

## Limits

- With `split_mode = "silence"`, tracks that blend into each other stay one file. With `"title"`, the cut between them is only as exact as the reported title.
- Long pauses within a track split it; the second part gets the fallback name. A higher `min_gap_s` helps.
