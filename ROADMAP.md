# TuneCraft Roadmap

Effort numbers are rough (±50%) and assume one AI agent writing most of the code with the maintainer reviewing a few hours a week.
Full reasoning: [docs/research/plan.md](docs/research/plan.md).

## Phase 0 — Spike and scaffold (3–5 days)  ← we are here
- [x] Repo, MIT license, CI on Windows/macOS/Linux, Hello TuneCraft (Rust command lists audio output devices)
- [x] Headless gapless-playback proof: symphonia decode, rubato resampling, cpal output, track queue with the next track pre-opened, play/pause/next/seek/volume (see [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)); an automated test joins two generated WAVs in memory and checks sample continuity; `cargo run --example gapless` plays real files and logs the join. Still open: ReplayGain, and a check on real FLAC and Ogg files
- [ ] Big-list prototype: 150,000 synthetic tracks in SQLite with a virtualized table; confirm scroll and search speed
- [ ] Decision gate: if both pass, commit to this stack

## Phase 1 — MVP alpha (4–6 weeks, Windows first)
- Library (done so far: ratings (stars, half-star capable), favorite and 4 custom fields in the database that survive rescans, column chooser, multi-column sort; one folder, background scan, folder watching that rescans on add, change and remove, SQLite + FTS5, incremental rescan, virtualized songs table, device choice with fallback to a non-HDMI output, play and skip counts): multiple folders, tolerate offline drives, import iTunes/Apple Music library XML (play counts, ratings, playlists)
- Views (done so far: Songs table, virtualized album grid with cover art from embedded pictures or cover/folder/front images, instant search): column browser (Genre / Artist / Album), more cover file names, cover art for albums split across folders
- Playback: gapless, queue, true shuffle, repeat, volume, output device choice, ReplayGain, media keys / system media controls, mini-player
- Playlists (done so far: manual playlists with add, remove and reorder, smart playlists with a rule builder (AND/OR, sort, limit), M3U8 export): folders, M3U import, drag-and-drop reordering, a play queue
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

## Library organization levels (planned)
A settings checklist with four levels. Each level includes the ones before it and is opt-in. Planned only, nothing here is built yet.
1. **DB only (the default):** everything the user sets lives in the database. Files are never touched, and the music folder can be read-only.
2. **Write tags into files:** a per-group checklist: basic tags, artwork (with a size cap), lyrics, ratings, play counts and custom fields. Ratings carry a warning that apps disagree on the format (ID3 POPM email/scale, Vorbis RATING vs FMPS_RATING, MP4 rate), so another app may show a different value or ignore it. Play counts and custom fields have no standard tag in most formats and need a documented mapping.
3. **Sidecar files:** write cover.jpg and .lrc lyrics next to the tracks instead of embedding them.
4. **Organize files:** move or rename by a template such as `Album Artist/Year - Album/NN Title`.

Every action that changes files gets a dry-run preview (before/after), a journal with an undo log, and backups, and nothing is applied without confirmation.

**Backup and portability of the database**
- **Scheduled DB backup:** a compressed (zip or zstd) SQLite online backup, with rotation (keep N). It is off by default, since the app otherwise never writes into the music folder. The user can opt in to a destination inside the music folder, or choose any other folder.
- **User-data export/import:** a portable JSON or CSV file of ratings, favorites, plays and custom fields, keyed by path (with a tag-based match as a fallback), so user data survives a fresh install or moved files.

## Audio analysis: BPM and key detection (planned)
Planned only, nothing here is built yet.
- **Background job** that analyzes tracks with no BPM or key tag. We write our own implementation of published methods: onset detection plus tempo autocorrelation for BPM, and chroma plus key-profile matching for key.
- **License:** no GPL/AGPL code (aubio, Essentia and Mixxx are excluded). MIT, BSD or Apache-2.0 crates are fine if they suit the job.
- **Stored in the database:** BPM and key, each with a column showing whether the value came from a tag or from detection, and a confidence value. Writing results back to files follows the library organization levels above.
- **Correction and overrides:** half- and double-tempo correction, a tap-tempo button for a manual override, and manual key editing.
- **Tags:** existing TBPM (ID3), tmpo (MP4) and Vorbis BPM tags are respected and take precedence over detection. Optional key display in Camelot notation for DJs.
- **Today:** 205 of 54,773 tracks in the current library have a BPM tag.

## Later
- **Tag writeback:** write ratings, favorites and other user data back to file tags (opt-in, through the plan, preview and undo flow). See Library organization levels above. Until then everything the user sets lives in the database only.
- Plugin and theme API (sandboxed), Subsonic/Navidrome client, remote-control web UI, local sonic-similarity radio, word-synced lyrics, classical-music views, podcasts, internet radio, device sync

## Non-goals (for now)
iPhone sync, streaming-service playback and DRM (Digital Rights Management), video, a store.




