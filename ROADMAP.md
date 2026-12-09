# TuneCraft Roadmap

Effort numbers are rough (±50%) and assume one AI agent writing most of the code with the maintainer reviewing a few hours a week.
Full reasoning: [docs/research/plan.md](docs/research/plan.md).

## Phase 0 — Spike and scaffold (3–5 days)  ← we are here
- [x] Repo, MIT license, CI on Windows/macOS/Linux, Hello TuneCraft (Rust command lists audio output devices)
- [ ] Headless gapless-playback proof: two FLAC + two MP3 files through symphonia + cpal, with ReplayGain, and an automated test that renders to WAV and checks for sample-continuity
- [ ] Big-list prototype: 150,000 synthetic tracks in SQLite with a virtualized table; confirm scroll and search speed
- [ ] Decision gate: if both pass, commit to this stack

## Phase 1 — MVP alpha (4–6 weeks, Windows first)
- Library: add folders, background scan + watch, SQLite store, incremental rescan, tolerate offline drives, import iTunes/Apple Music library XML (play counts, ratings, playlists)
- Views: Songs table, column browser (Genre / Artist / Album), album grid with cover art, instant search, virtualized lists
- Playback: gapless, queue, true shuffle, repeat, volume, output device choice, ReplayGain, media keys / system media controls, mini-player
- Playlists: manual + folders, M3U import/export, basic smart playlists (rule builder, AND/OR)
- Tagging: single and multi-track edit, cover art, **plan → preview → confirm → undo** on every write
- Polish: keyboard shortcuts, light/dark theme, restore session, ratings, play counts
- Formats: MP3, FLAC, AAC/M4A, ALAC, Ogg Vorbis, Opus, WAV, AIFF

## Phase 2 — MVP beta (8–12 weeks total)
- macOS and Linux builds and installers, bug-bash against real libraries, device/sample-rate/Bluetooth edge cases

## Phase 3 — v0.5 (+6–8 weeks)
- File organizer/renamer with preview + undo, duplicate finder, MusicBrainz tagging with a review screen
- Lyrics (embedded and .lrc), scrobbling (Last.fm, ListenBrainz), EQ, crossfade, EBU R128 loudness scanning
- Library health checks (incomplete albums, inconsistent album artist), sleep timer, CUE support

## Phase 4 — v1.0 (~5–7 months total)
- Signed builds, auto-update, accessibility pass (screen reader, high contrast), user docs, exclusive-mode output (WASAPI / CoreAudio)

## Later
- Plugin and theme API (sandboxed), Subsonic/Navidrome client, remote-control web UI, local sonic-similarity radio, word-synced lyrics, classical-music views, podcasts, internet radio, device sync

## Non-goals (for now)
iPhone sync, streaming-service playback and DRM (Digital Rights Management), video, a store.
