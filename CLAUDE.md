# audio-splitter

Records the system output via WASAPI loopback, splits it at silence or title changes, encodes to MP3 and tags it with titles from the Windows media controls (SMTC). Plan and phases: `PLAN.md`.

## Scope

The tool only records what is played on the user's own computer and is meant for material they own or have licensed. It does not circumvent copy protection and is not tailored to protected streams.

## Rules

- Rust only, one program only. `src/gui.rs` (egui) and `src/headless.rs` contain presentation only; the logic lives in the library.
- All thresholds are in `config.toml` (defaults in `src/config.rs`), not scattered through the code.
- Run `cargo test` before every change, and afterwards also `cargo clippy --all-targets -- -D warnings`.
- OS-specific code belongs in `src/platform/<system>/`. Every platform provides the same names, see `src/platform/mod.rs`.
- After changes to `platform` or its callers, also run `cargo clippy --all-targets --target aarch64-apple-darwin -- -D warnings`. This works on Windows; linking and testing require a Mac.
- Every text the user sees goes through `tr!("English", "Deutsch")` from `src/i18n.rs`. Documentation and the comments in `config.toml` are in English, code comments in German.
- No `unwrap()` outside of tests.
- Keep commits small, one phase = one commit.

## Notes

- macOS is a placeholder so far: it compiles but does not record. Open steps: `src/platform/macos/mod.rs`.
- The language is a global setting (`i18n::apply`), English unless set. Tests therefore see English texts and must not change it.
- The window and `--headless` record through the same `engine` and split continuously (`live`). `silence` and `pipeline::process` only split leftover raw files (`process`).
- `split_mode = "title"`: titles arrive early or late, so `live` cuts at the quietest block around the change. The raw file of the old track then already contains the start of the next one; `finish` truncates it.
- The program is a console application. `app.manifest` prevents the console window on double-click, `build.rs` embeds it.
- `src/icon.rs` draws the icon for the window and the EXE. `build.rs` includes the file too, so it may only use the standard library.
- The GUI rewrites `config.toml` completely. Add new entries and their comments to `Config::to_toml` as well.
- `windows` stays at the version `wasapi` uses (currently 0.62), otherwise the crate is built twice.
- Loopback of the whole device delivers no packets if no app has an audio stream open (measured). `mixer` fills such pauses with zeros.
- Loopback of an application always delivers packets, even during silence and after it has exited (measured). `capture` therefore regularly compares with the running processes. There is one stream per application, `mixer` adds them up.
- A stream includes child processes. `apps::roots` prevents sound from being recorded twice.
- Covers: `Timeline` collects all pictures of a section in memory, the first one belonging to the track is used, the rest are discarded after the track (`forget_before`).
- Tests that encode need ffmpeg in PATH.
