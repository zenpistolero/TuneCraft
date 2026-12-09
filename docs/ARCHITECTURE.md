# Architecture

Status: pre-alpha. Modules marked *stub* contain only doc comments for now.

## Overview

```
┌────────────────────────── Tauri window (webview) ──────────────────────────┐
│  React + TypeScript UI (src/)                                              │
│  source list · songs/albums views · now-playing bar · search               │
└───────────────▲────────────────────────────────────────────────────────────┘
                │ Tauri commands (invoke) and events
┌───────────────┴────────────────────────────────────────────────────────────┐
│  Rust core (src-tauri/src/)                                                │
│  audio/    playback engine, output devices           (devices: working)    │
│  library/  folder scanning, watching, import         (stub)                │
│  tags/     read/write tags and cover art, plan+undo  (stub)                │
│  db/       SQLite schema, queries, search            (stub)                │
└────────────────────────────────────────────────────────────────────────────┘
```

## Principles

- **Audio lives in Rust.** Decode with symphonia, resample with rubato, output with cpal. The device stays open between tracks so gapless joins are sample-accurate. The UI only sends commands ("play", "seek") and receives state events.
- **The database is a cache of your files**, plus things files cannot hold (play counts, smart playlists). Deleting it never loses music. Tags live in the files.
- **Writes are planned.** The tag/organizer code produces a plan (list of intended changes), a preview, then applies it with backups and an undo journal.
- **Big libraries.** The UI renders only visible rows (virtualization); sorting, filtering and search happen in SQLite/Rust.
- **Portable.** No platform-specific code outside small, isolated modules (exclusive-mode output, media keys).

## Repository layout

| Path | Purpose |
|---|---|
| `src/` | React + TypeScript UI |
| `src-tauri/src/` | Rust core (`audio`, `library`, `tags`, `db`) |
| `src-tauri/examples/` | Headless programs, for example `devices` lists output devices |
| `docs/research/` | Feature catalog, user-feedback research, original plan |
| `.github/workflows/` | CI: build and test on Windows, macOS, Linux |

## Dependencies to add (by phase)

- Spike: symphonia, rubato, ebur128 (ReplayGain), rusqlite
- Alpha: lofty (tags), notify (file watching), souvlaki (media controls)
- Later: musicbrainz_rs, rusty_chromaprint, biquad

Licenses are tracked in [docs/research/plan.md](research/plan.md) section 4. Add `cargo-deny` and a generated third-party license file during repo hardening.
