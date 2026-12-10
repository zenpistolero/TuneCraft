# Architecture

Status: pre-alpha. The audio module works; modules marked *stub* contain only doc comments for now.

## Overview

```
┌────────────────────────── Tauri window (webview) ──────────────────────────┐
│  React + TypeScript UI (src/)                                              │
│  source list · songs/albums views · now-playing bar · search               │
└───────────────▲────────────────────────────────────────────────────────────┘
                │ Tauri commands (invoke) and events
┌───────────────┴────────────────────────────────────────────────────────────┐
│  Rust core (src-tauri/src/)                                                │
│  audio/    gapless playback engine, output devices   (working, spike)      │
│  library/  folder scanning, watching, import         (stub)                │
│  tags/     read/write tags and cover art, plan+undo  (stub)                │
│  db/       SQLite schema, queries, search            (stub)                │
└────────────────────────────────────────────────────────────────────────────┘
```

## Playback engine (src-tauri/src/audio/)

```
files → pipeline (queue, pre-opens next track) → ring buffer → cpal callback → device
          └ decode (symphonia → channel map → rubato resample to device rate)
```

- **decode.rs:** one file as f32 frames at the device's rate and channel count. symphonia's gapless option trims encoder delay and padding (MP3 with a LAME header, AAC/M4A). Mono is copied to left and right, stereo to mono is averaged, other layouts keep the first channels (no surround downmix yet). rubato's FFT resampler is used only when the file rate differs from the device rate, and its start-up delay is trimmed so the output length is exact.
- **pipeline.rs:** the queue. While a track plays, the next one is already opened, and its first frames continue in the same buffer, so the device never sees a boundary. It reports a start event per track; an unreadable file is skipped with an error.
- **engine.rs:** a worker thread keeps about 0.5 s of audio buffered; the cpal callback drains it, applies volume, and records when each track becomes audible (plus any silent frames inserted when the buffer ran dry). Seek, next and stop drop the buffered audio and refill. Pause, resume and volume are atomics.
- **Tauri commands:** `play_files`, `pause`, `resume`, `next`, `stop`, `seek`, `set_volume`, `status`. The UI polls `status`; it never plays audio itself.
- **Tests:** `cargo test` joins generated WAVs through the pipeline into memory and checks exact frame counts and continuity. `cargo run --release --example gapless -- <files>` does the same on real files and prints the measured join.
- **Known limits:** no ReplayGain, shuffle, repeat or device choice yet; pause and volume changes are abrupt (no fade); the output device is opened once and not reopened if it disappears.

## Principles

- **Audio lives in Rust.** Decode with symphonia, resample with rubato, output with cpal. The device stays open between tracks so gapless joins are sample-accurate. The UI only sends commands ("play", "seek") and receives state events.
- **The database is a cache of your files**, plus things files cannot hold (play counts, smart playlists). Deleting it never loses music. Tags live in the files. Database choice: SQLite via rusqlite (MIT) with FTS5 for search; the files and tags are the source of truth and the DB is a rebuildable index ([FORMATS.md](FORMATS.md)).
- **Writes are planned.** The tag/organizer code produces a plan (list of intended changes), a preview, then applies it with backups and an undo journal.
- **Big libraries.** The UI renders only visible rows (virtualization); sorting, filtering and search happen in SQLite/Rust.
- **Portable.** No platform-specific code outside small, isolated modules (exclusive-mode output, media keys).

## Repository layout

| Path | Purpose |
|---|---|
| `src/` | React + TypeScript UI |
| `src-tauri/src/` | Rust core (`audio`, `library`, `tags`, `db`) |
| `src-tauri/examples/` | Headless programs: `devices` lists output devices, `gapless` plays files back to back and logs the join |
| `docs/research/` | Feature catalog, user-feedback research, original plan |
| `.github/workflows/` | CI: build and test on Windows, macOS, Linux |

## Dependencies to add (by phase)

- Spike: symphonia, rubato, ebur128 (ReplayGain), rusqlite
- Alpha: lofty (tags), notify (file watching), souvlaki (media controls)
- Later: musicbrainz_rs, rusty_chromaprint, biquad

Licenses are tracked in [docs/research/plan.md](research/plan.md) section 4. Add `cargo-deny` and a generated third-party license file during repo hardening.

