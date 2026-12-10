# TuneCraft Roadmap

Effort numbers are rough (±50%) and assume one AI agent writing most of the code with the maintainer reviewing a few hours a week.
Full reasoning: [docs/research/plan.md](docs/research/plan.md).

## Phase 0 — Spike and scaffold (3–5 days)  ← we are here
- [x] Repo, MIT license, CI on Windows/macOS/Linux, Hello TuneCraft (Rust command lists audio output devices)
- [x] Headless gapless-playback proof: symphonia decode, rubato resampling, cpal output, track queue with the next track pre-opened, play/pause/next/seek/volume (see [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)); an automated test joins two generated WAVs in memory and checks sample continuity; `cargo run --example gapless` plays real files and logs the join. Still open: ReplayGain, and a check on real FLAC and Ogg files
- [ ] Big-list prototype: 150,000 synthetic tracks in SQLite with a virtualized table; confirm scroll and search speed
- [ ] Decision gate: if both pass, commit to this stack

## Phase 1 — MVP alpha (4–6 weeks, Windows first)
- Library (first slice done: ratings (stars, half-star capable), favorite and 4 custom fields in the database that survive rescans, column chooser, multi-column sort; one folder, background scan, SQLite + FTS5, incremental rescan, virtualized songs table, device choice): add folders, background scan + watch, SQLite store, incremental rescan, tolerate offline drives, import iTunes/Apple Music library XML (play counts, ratings, playlists)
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

## AI-assisted library (aspirational, later phases, not MVP)
Goes on top of the Phase 3 organizer, renamer, duplicate finder and MusicBrainz tagging. The player and library work fully without any of it.
- **Bring your own key:** an OpenRouter or other OpenAI-compatible API key, or a local model (Ollama) with no key at all. The key is stored locally and never leaves the machine except in calls to the provider you chose.
- **Smart sorting and organizing:** propose folder layouts, album groupings and compilation handling.
- **Rename suggestions** for files and folders, following a user-chosen pattern.
- **Acoustic fingerprinting:** Chromaprint / AcoustID plus MusicBrainz lookups, with the AI choosing between conflicting matches and explaining why.
- **Artwork repair:** find missing or low-resolution covers and upscale them.
- **Metadata cleanup:** genre normalization, artist and album name variants, compilations, featured artists.
- **Duplicate detection** that goes beyond identical files (same recording at different bitrates or with different tags).
- **Safety, same as every write:** each AI suggestion becomes a plan with a before/after preview, batch review, a backup or journal, and an undo log. Nothing is written silently, and nothing is applied without confirmation.
- **Privacy:** only metadata (tags, file names, fingerprints) is sent to a model, never audio files, unless the user opts in. Free-model request limits and failures are handled with retries and fallbacks.

## Agent control (planned)
One local API core (localhost HTTP/WebSocket) that owns playback and library actions, with thin layers on top:
- **MCP server (built in):** tools such as play, pause, next, queue, search, rate, favorite, set custom field, create playlist.
- **`tunecraft` CLI:** talks to the running app through the same API.
- **OS media controls:** SMTC (System Media Transport Controls) on Windows, MPRIS (Media Player Remote Interfacing Specification) on Linux, Now Playing on macOS.
- The bring-your-own-key AI playlists and library assistant call the same actions, so they get the same preview and undo rules.
- **Skins and alternate layouts are planned,** so playback and library logic stay in Rust behind this API and never depend on the UI.

## Later
- **Tag writeback:** write ratings, favorites and other user data back to file tags (opt-in, through the plan, preview and undo flow). Until then everything the user sets lives in the database only.
- Plugin and theme API (sandboxed), Subsonic/Navidrome client, remote-control web UI, local sonic-similarity radio, word-synced lyrics, classical-music views, podcasts, internet radio, device sync

## Non-goals (for now)
iPhone sync, streaming-service playback and DRM (Digital Rights Management), video, a store.



