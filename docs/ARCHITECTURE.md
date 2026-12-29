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
│  audio/    gapless playback engine, devices, fallback (working)            │
│  library/  folder scanning (lofty, incremental)      (working)             │
│  watch.rs  folder watching, debounced rescans        (working)             │
│  stats.rs  play and skip counting                    (working)             │
│  art.rs    album cover art, thumbnail cache          (working)             │
│  hash.rs   audio-content hashes, relink pass         (working)             │
│  coverart/ online covers (MusicBrainz + CAA)         (working, opt-in)     │
│  db/       SQLite schema, migrations, FTS5, albums,                        │
│            playlists, sources                        (working)             │
│  tags/     read/write tags and cover art, plan+undo  (working)             │
│  fingerprint/ Chromaprint, AcoustID, review          (working, lookup opt-in) │
│  media_server/ DLNA/UPnP AV and OpenSubsonic         (working, off by default) │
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
- **Tauri commands:** `source_play`, `pause`, `resume`, `previous`, `next`, `stop`, `seek`, `set_volume`, `set_shuffle`, `set_repeat`, `set_replaygain`, `queue_list`, `queue_add`, `queue_play_next`, `queue_remove`, `queue_move`, `queue_clear`, `queue_jump`, `status`. The UI polls `status` (including title, artist, rating, shuffle, repeat and ReplayGain); it never plays audio itself.
- **Tests:** `cargo test` joins generated WAVs through the pipeline into memory and checks exact frame counts and continuity. `cargo run --release --example gapless -- <files>` does the same on real files and prints the measured join.
- **Output device fallback:** the saved device is used when connected. If it is missing at startup (or the saved choice is "system default" and the default is an HDMI or display output), `resolve_device` falls back to the system default output, or else the first output that is not HDMI-like, and the UI shows a notice. If the open device disappears during playback (a monitor thread checks every 2 s and the stream reports it), playback stops with a notice and the next play uses the fallback. The saved choice is never overwritten, so it applies again when the device returns. HDMI and display outputs are never chosen automatically; picking one by hand in the device list (marked with a warning) is still allowed.
- **Shuffle and repeat:** shuffle is a permutation of the queue (each track once per pass), not a new random pick per track. Repeat is off, all, or one. Repeat-all replays the current play order, including a shuffled one. Both are remembered before playback starts and do not open the sound card. Previous restarts the current track after 3 seconds; earlier than that it steps back in the play order, and with repeat-all it wraps from the first track to the last.
- **ReplayGain:** track and album gain/peak are read during scans (ID3 TXXX, Vorbis/FLAC/Opus comments including R128, MP4 freeform, WMA attributes) and stored in SQLite. Playback applies Off / Track / Album plus a pre-amp, and reduces gain when `gain × peak` would exceed full scale.
- **OS media controls:** SMTC, Now Playing and MPRIS publish title, artist, album, duration, position, state and cover art, and answer play/pause/toggle/next/previous/stop. Missing sessions (CI, no window, no D-Bus) are a no-op.
- **Known limits:** pause and volume changes are abrupt (no fade); the device is reopened only on the next play after it disappears. Toggling shuffle or repeat while the next track is already in the output buffer can still play that buffered track.

## Library and database (src-tauri/src/library/, db/)

- **Scan:** walks the chosen folder, reads tags and properties with lofty on a rayon thread pool, and writes in one transaction. A rescan skips files whose modified time and size are unchanged and removes rows for deleted files. A missing folder is an error and never empties the library. Music files are only opened for reading.
- **Database:** SQLite (rusqlite, bundled) in the app data directory, never in the music folder. Versioned migrations use PRAGMA user_version. The tracks table has an FTS5 index (external content, kept in sync by triggers); search turns each typed word into a prefix match.
- **Sources:** the songs table, an album and a playlist are all a "source" (`db/source.rs`): the backend answers `source_count`, `source_page` and `source_play` for each, so the UI and the local agent API (`src-tauri/src/api/`, see [AGENT_CONTROL.md](AGENT_CONTROL.md)) treat every track list the same way. The table is virtualized and loads 200-row pages on demand (sorting and search happen in SQL); "play from here" asks Rust for the paths from that row onward.
- **Albums:** tracks are grouped by album artist (else artist) plus album, ignoring case; tracks without an album name are not in any album. Covers come from an embedded picture first, then a folder image named cover, folder or front (jpg, jpeg, png) in any of the album's folders, then the parent of a disc subfolder (`Disc 1`, `CD 2`, …), then a sibling track's folder that shares the same album key. Lookups stay on the `tracks_album_lookup` index. Thumbnails (256 px JPEG, made lazily on first view) are cached in `thumbs/` in the app data directory, named by a hash of the source file's path, modified time and size, so changed art is picked up and the music folder is never written to. Albums without art show a placeholder.
- **Online covers:** `coverart/` finds covers for albums that have none, from MusicBrainz (release search) and the Cover Art Archive (front image, 500 px thumbnails, never the originals). It is off until the user turns on "Online covers" (setting `online_art`); until then nothing is sent anywhere. Providers sit behind the `ArtProvider` trait (`search` and `image`), so Discogs, Last.fm and fanart.tv can be added later with the user's own keys. `scoring.rs` rates each release 0 to 1: title similarity (weight 5, bracketed edition notes and "disc N" ignored), artist similarity (4; "The" and "feat." parts ignored, "Various Artists" handled), then year and track count (0.5 each, only to prefer the right edition). A title or artist that clearly differs caps the score; an album with no artist is capped so it is always reviewed. At 0.88 or more (title at least 0.9, artist at least 0.8) the cover is applied automatically; from 0.6 it waits for review; below that it is ignored. `musicbrainz.rs` keeps to one request per second for the whole program (`limiter.rs`, shared by the background job and the per-album picker), sends `TuneCraft/<version> ( https://github.com/zenpistolero/TuneCraft )` as User-Agent, and retries 429/5xx answers with a growing pause (Retry-After wins). The job asks the release group's cover first (one request covers every edition), trying up to 3 distinct groups per album. Images are checked (they must decode) and saved as `onlineart/<provider>-<id>.jpg` in the app data directory, shown through the same thumbnail cache; the music folder is never written to. Records (status applied / review / none / rejected, release and group id, confidence, candidates, auto or manual) are in the `online_art` table on the user-data side, so they survive rescans and rebuilds. Local art always wins: `art::album_thumb` only uses the online file when no embedded picture or folder image exists. The job skips albums that already have a record, so it resumes after a cancel or restart; "Retry unmatched" searches the "none" ones again. Commands: `set_online_art`, `cover_album_info`, `cover_search`, `cover_preview`, `cover_apply`, `cover_accept`, `cover_reject`, `cover_review_list`, `cover_review_image`, `cover_job_start`, `cover_job_cancel`, `cover_job_status`. Tests use recorded MusicBrainz answers in `src-tauri/tests/fixtures/coverart/` and a fake provider; none touch the network. `examples/coverart_run.rs` runs the job headless on a copy of the database.
- **Playlists:** manual playlists (an ordered list of paths) and smart playlists (saved rules: field, operator and value joined by AND or OR, plus sort and limit) are stored in the same user-data side of the database, keyed by path like `user_data`, so they survive rescans and index rebuilds. Playlists can sit in nested folders (`playlist_folders`); deleting a folder moves its playlists and subfolders to the parent so nothing is lost. Rules are turned into parameterized SQL from a whitelist of fields. A manual entry whose file is missing is hidden and counted as "missing", and returns when the file does. Export writes an M3U8 file to a place the user picks; the backend refuses to write inside the library folder.
- **Theme and session:** Settings store `theme` (`system`, `light` or `dark`, default `system`) and `restoreSession` (on by default). The UI applies the theme before first paint from local storage so a relaunch does not flash. When restore is on, the main window geometry, last view, search, sort, column-browser selection and the paused play queue (with position, shuffle and repeat) come back on the next launch. Playback never starts on its own.
- **Play stats:** `stats.rs` counts a play after 50% of the track or 4 minutes of actual listening (whichever comes first; seeking ahead earns no credit) and a skip when the user moves on (next, or starting another list) before that point; letting a track end is never a skip. A monitor thread feeds it the player state four times a second and updates `play_count`, `skip_count` and `last_played`.
- **Folder watching:** after a scan the library folder is watched with notify (recursive). Changes to music files or folders are debounced (2 s of quiet, at most 30 s) into the existing incremental scan, so adds, changes and removes are picked up; a watcher overflow also triggers a rescan. User data is keyed by path, so a removed and re-added file keeps its rating and counts. Renaming or moving a file looks like a remove plus an add; see "Moved-file tracking" below.
- **User data:** rating (0-100, 5 stars with half steps), favorite, play and skip counts, last played, first-seen date and four custom text fields live in a separate `user_data` table keyed by path. Rescans and index rebuilds never delete it, and a file's tag rating only seeds the rating once on first import. Ratings are stored in the database only; TuneCraft does not write tags yet. A moved or renamed file gets its user data back through the audio hash (next item).
- **Moved-file tracking:** `hash.rs` computes a BLAKE3 hash (128 bits kept) over a file's demuxed audio packets (symphonia reads the container; tag blocks of every kind are skipped, nothing is decoded). Tag edits, renames and moves do not change it. CAF, MKA, MKV and WebM have no demuxer here and hash the whole file. Files are only opened for reading. Hashes live in `audio_hash` (path, mtime, size, hash; a NULL hash marks a file that is not readable audio and is not retried until it changes). A background pass on 2 low-priority threads hashes whatever lacks a current hash, in batches of 64 saved as it goes, so it is resumable; it pauses while a scan runs and starts after every scan, so watcher-triggered rescans relink within seconds. When a file leaves the index its `user_data` row is kept and marked `orphaned_at`. When a new path's hash matches an orphan, the history (rating, favorite, counts, last played, custom fields, earliest date added) moves to the new path and playlist entries are repointed; when it matches a file that still exists (a duplicate), the new copy gets a copy of the history and does not join playlists. Only files first seen after this feature existed inherit anything, and only on their first hash (`inherit_ok`), so an existing library's ratings are never rewritten. Every relink is in `relink_log`. Orphans are removed only by the explicit `purge_orphans` command (optionally only those older than N days); they are never purged automatically. A file that comes back at the same path simply clears its orphan mark.
- **Settings:** output device and library folders are saved in settings.json in the app data directory. An older single `libraryFolder` is copied into `libraryFolders` on load.
- **Library folders:** several roots can be configured. Each online root is scanned and watched. An offline root is skipped: its tracks stay in the library and are not marked missing. Settings → Library lists every root and whether it is online.
- **Column browser:** Genre, Artist and Album columns above the songs table. Distinct values come from SQLite; selecting a value filters the next column and the songs list, and composes with search and sort.
- **Playlist import:** M3U/M3U8 files become a manual playlist (matched by path, path relative to the playlist file, then a unique file name). Apple Library.xml import shows a preview (matched tracks, ratings, counts, playlists) and writes only after confirmation. Built-in and smart iTunes playlists are skipped. Music files are never written.
- **Play queue:** the engine keeps the play order. The UI shows an Up Next panel with play next, add to queue, remove, clear and drag-and-drop reorder.
- **Known gaps:** CAF, MKA, MKV and WebM are indexed by file name only (lofty cannot read their tags).

## Principles

- **Audio lives in Rust.** Decode with symphonia, resample with rubato, output with cpal. The device stays open between tracks so gapless joins are sample-accurate. The UI only sends commands ("play", "seek") and receives state events.
- **The database is a cache of your files**, plus things files cannot hold (play counts, smart playlists). Deleting it never loses music. Tags live in the files. Database choice: SQLite via rusqlite (MIT) with FTS5 for search; the files and tags are the source of truth and the DB is a rebuildable index ([FORMATS.md](FORMATS.md)).
- **Writes are planned.** Tag and cover-art edits produce a `TagEditPlan` (per-file before/after, skipped files, plan id). The UI, HTTP API, CLI and MCP show that preview first. Apply requires the plan id and an explicit confirm. Before each file is changed, the prior tags and embedded pictures are journaled in SQLite. Writes copy the file to a temp name in the same folder, let lofty write the copy, then replace the original (Windows moves the original aside first). After a write the database is refreshed and the audio hash, ratings, counts, custom fields and playlist membership are kept. Undo restores the journaled tags and pictures.
- **Big libraries.** The UI renders only visible rows (virtualization); sorting, filtering and search happen in SQLite/Rust.
- **Portable.** No platform-specific code outside small, isolated modules (exclusive-mode output, media keys).

## Repository layout

| Path | Purpose |
|---|---|
| `src/` | React + TypeScript UI |
| `src-tauri/src/` | Rust core (`audio`, `library`, `db`, `art`, `coverart`, `hash`, `stats`, `watch`, `tags`); app binary `tunecraft-app` |
| `src-tauri/examples/` | Headless programs: `devices` lists output devices, `gapless` plays files back to back and logs the join |
| `docs/research/` | Feature catalog, user-feedback research, original plan |
| `Cargo.toml` | Workspace root for `src-tauri` and `cli` (shared lockfile and profiles) |
| `.github/workflows/` | CI on Windows, macOS, Linux; license check; tagged release bundles |

## Dependencies to add (by phase)

- Spike: symphonia, rubato, ebur128 (ReplayGain), rusqlite
- Alpha: lofty (tags, in use), notify (file watching, in use; CC0-1.0 licensed), image (cover thumbnails, in use; MIT or Apache-2.0), souvlaki (media controls)
- Later: musicbrainz_rs, rusty_chromaprint, biquad

Licenses are tracked in [docs/research/plan.md](research/plan.md) section 4. CI runs `cargo deny check licenses` and `python3 scripts/check_npm_licenses.py`. Attribution lives in [NOTICE](../NOTICE), [THIRD_PARTY_LICENSES.md](../THIRD_PARTY_LICENSES.md), and [licenses/](../licenses/).





