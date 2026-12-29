# TuneCraft Roadmap

Effort numbers are rough (±50%) and assume one AI agent writing most of the code with the maintainer reviewing a few hours a week.
Full reasoning: [docs/research/plan.md](docs/research/plan.md).

## Phase 0 — Spike and scaffold (3–5 days)  ← we are here
- [x] Repo, MIT license, CI on Windows/macOS/Linux, Hello TuneCraft (Rust command lists audio output devices)
- [x] Headless gapless-playback proof: symphonia decode, rubato resampling, cpal output, track queue with the next track pre-opened, play/pause/next/seek/volume (see [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)); an automated test joins two generated WAVs in memory and checks sample continuity; `cargo run --example gapless` plays real files and logs the join. Still open: ReplayGain, and a check on real FLAC and Ogg files
- [ ] Big-list prototype: 150,000 synthetic tracks in SQLite with a virtualized table; confirm scroll and search speed
- [ ] Decision gate: if both pass, commit to this stack

## Done: moved-file tracking
Keep ratings, favorites, counts, custom fields and playlist membership when files move, are renamed, or get their tags edited.
- An audio-content hash per track (the audio data only, so tag edits, renames and moves do not change it), computed in the background after a scan, incrementally and resumable.
- Files that disappear become orphans (their user data and playlist entries are kept). A new file with a matching hash takes the history back; a new copy of a file that still exists inherits it by copy. Every relink is logged.
- Cover finder gains the Windows Media Player file names and more image formats.
- Settings → Library: a "forget missing files" button (asks for confirmation, then calls `purge_orphans`) and a relink history view (`relink_log`).
- Still to do: a manual "these two files are the same song" link for re-encodes (needs acoustic fingerprinting, below).

## Phase 1 — MVP alpha (4–6 weeks, Windows first)
- Library (done: ratings (stars, half-star capable), favorite and 4 custom fields in the database that survive rescans, column chooser, multi-column sort; multiple folders, background scan, folder watching that rescans on add, change and remove, offline-drive tolerance, SQLite + FTS5, incremental rescan, virtualized songs table, device choice with fallback to a non-HDMI output, play and skip counts, import iTunes/Apple Music library XML (play counts, ratings, playlists) with a preview and confirm)
- Views (done: Songs table, virtualized album grid with cover art from embedded pictures or cover/folder/front images, instant search, column browser (Genre / Artist / Album), cover art for albums split across folders such as Disc 1 / Disc 2)
- Playback (done: gapless, play queue with play next / add / remove / reorder, true shuffle, repeat, volume, output device choice, ReplayGain, media keys / system media controls, mini-player, playback keyboard shortcuts)
- Playlists (done: manual playlists with add, remove, reorder and drag-and-drop, smart playlists with a rule builder (AND/OR, sort, limit), M3U8 export, M3U/M3U8 import, collapsible folders)
- Tagging (done: single and multi-track edit of title, artist, album artist, album, year, track, disc, genre and comment; embed, replace or remove JPEG/PNG cover art with an 8 MB cap; **plan → preview → confirm → undo** on every write, including skipped read-only, missing, unsupported and DRM files; UI, HTTP API, CLI and MCP)
- Polish (done: playback keyboard shortcuts, ratings, play counts, light/dark/system theme, restore session on relaunch with the queue paused)
- Formats: MP3, FLAC, AAC/M4A, ALAC, Ogg Vorbis, Opus, WAV, AIFF

## Phase 2 — MVP beta (8–12 weeks total)
- macOS and Linux builds and installers, bug-bash against real libraries, device/sample-rate/Bluetooth edge cases

## Ingest engine part 1 (built)
Read-only catalog and forensic audit, with a Basic / Advanced Ingest panel. Zero-touch is the default: music files are opened for reading only. Whole-drive scans skip OS/system folders. Optional deep-decode integrity (symphonia), audio-content hashes, bit-for-bit SHA-256 (`file_hash`, schema 11), duplicate groups, and CSV/JSON export. The same pass is available from the HTTP API (`/v1/ingest/*`), `tunecraft ingest`, and MCP (`ingest_*`). Tag write-back and fingerprint ingest passes are listed as coming soon and refused if requested.

## Ingest engine part 3 (built)
Acoustic fingerprinting with a pure-Rust Chromaprint-compatible crate (`rusty-chromaprint`, MIT). Local fingerprints and duration are stored in schema 14 and skipped when size, mtime and hash are unchanged. Opt-in AcoustID and MusicBrainz lookups (user's own key, rate limits, SQLite cache) fill a review queue, flag mis-tagged files, group acoustic duplicates, and offer Cover Art Archive upgrades for art below 500 px. Tag and art writes still go through preview, confirm and undo. Same flow on `/v1/ingest/fingerprint/*`, `tunecraft ingest fingerprint`, and MCP `ingest_fingerprint_*`.

## Ingest engine part 2 (built)
Safe file organizer, renamer, copy-to-managed-folder and quarantine. Modes: leave in place (default), rename in place, move into a template, copy to a managed folder. Templates use `{album_artist}`, `{artist}`, `{album}`, `{year}`, `{disc}`, `{track}`, `{title}`, `{ext}`, `{genre}` with sanitization for Windows reserved names and illegal characters. Sidecars can travel with tracks. Collisions never overwrite. Quarantine keeps a JSON note and never permanently deletes. Every write is plan → preview → confirm → undo (schema 12). Same flow on the HTTP API (`/v1/ingest/organize/*`), `tunecraft ingest organize`, and MCP (`ingest_*_organize`).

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

## Agent control (built)
One local API core (localhost HTTP + server-sent events, off by default, bearer token) that owns playback and library actions, with thin layers on top. See [docs/AGENT_CONTROL.md](docs/AGENT_CONTROL.md).
- **MCP server:** done. `tunecraft mcp` exposes 62 tools (play, pause, next, queue, ReplayGain, search, rate, favorite, custom fields, playlists, playlist folders, devices, `fetch_art`, tag plan/apply/undo/history, ingest capabilities/plan/run/status/duplicates/export, organize plan/apply/undo, quarantine list/restore).
- **`tunecraft` CLI:** done. Talks to the running app through the same API; `--json` for agents. `fetch-art` looks up album covers (one album, or the background search for albums that have none).
- **OS media controls:** done. SMTC (System Media Transport Controls) on Windows, MPRIS (Media Player Remote Interfacing Specification) on Linux, Now Playing on macOS. Headless environments no-op.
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

### Safety level for file changes (planned)
A setting that applies to every action that changes files (tags, renames, moves, tag writeback). Three choices:
1. **Without a net:** change in place and write a log only.
2. **Keep the old data available (default):** save the original tags and names to an undo manifest, with one-click undo.
3. **Full journaling:** also keep a copy of each original file before changing it, with rotation and a size cap, plus a full undo history.

## Skins and layouts (planned, not started)
Playback and library logic stay behind the Rust API, so skins are layouts only. We copy layouts, never assets or names.
- **Apple-style skin**, following Apple's published design guidance.
- **MusicBee-style skin** as the main alternate for PC and Linux (the first one Chris wants after the default).
- **Modernized Winamp-style skin**, later.

## First toolbar (built)
One main toolbar. It is layout only: playback and library actions stay in Rust (Tauri commands and the same local API), so a later skin restyles the bar without moving logic. The bar is a row of groups — `toolbar-transport`, `toolbar-now`, `toolbar-output`, `toolbar-nav` — colored with the `--tc-*` variables in `src/App.css` (foreground, background, accent, art size, control height). A skin overrides those variables and the group classes.

- **Transport:** previous, play/pause, and next. Previous restarts the current track after 3 seconds; before that it steps back in the play order, and with repeat-all it wraps from the first track to the last.
- **Modes:** shuffle and repeat. Shuffle plays a permutation of the queue, each track once per pass (not a fresh random pick every song). Repeat is off, all, or one. Repeat-all replays the current order, including a shuffled one. Repeat-one restarts the current track. Both are remembered before anything is playing and do not open the sound card. Commands: `set_shuffle`, `set_repeat`. Status includes `shuffle` and `repeat`.
- **Now playing:** album cover, title, artist, a seek bar with elapsed and total time, and the same half-star rating as the songs table (stored in the database, 0–100).
- **Output:** volume slider, mute (the previous level is restored), and the output-device picker.
- **Navigation:** Songs / Albums / Playlists, the instant search box, and Settings.

The old footer player is gone, and search, the device picker, and Settings are no longer a second copy in the header. Choosing a folder, scanning, and agent control live in the sidebar. Folder choice, scan, and the playlist list were not part of this bar.

## Audio analysis: BPM and key detection (planned)
Planned only, nothing here is built yet.
- **Background job** that analyzes tracks with no BPM or key tag. We write our own implementation of published methods: onset detection plus tempo autocorrelation for BPM, and chroma plus key-profile matching for key.
- **License:** no GPL/AGPL code (aubio, Essentia and Mixxx are excluded). MIT, BSD or Apache-2.0 crates are fine if they suit the job.
- **Stored in the database:** BPM and key, each with a column showing whether the value came from a tag or from detection, and a confidence value. Writing results back to files follows the library organization levels above.
- **Correction and overrides:** half- and double-tempo correction, a tap-tempo button for a manual override, and manual key editing.
- **Tags:** existing TBPM (ID3), tmpo (MP4) and Vorbis BPM tags are respected and take precedence over detection. Optional key display in Camelot notation for DJs.
- **Today:** 205 of 54,773 tracks in the current library have a BPM tag.

## Settings and preferences page (planned)
One page, many tabs, kept simple. Planned tabs: General, Library, Organization levels, Playback and Devices, Metadata and Art sources, Analysis (BPM and key), AI and API keys, Agent control, Backup, Advanced.
- **Search box across all settings:** typing jumps to matching settings in any tab, so nobody has to know which tab holds what.
- **Basic and advanced toggle:** basic (the default) shows only the common options; advanced reveals the power options (custom field names, thread counts, cache sizes, rate limits, agent API port).
- **Safe defaults:** a fresh install changes nothing on disk. Everything that writes files, calls the network or spends money is off until the user turns it on.
- **Short help text under every setting**, and a "reset this tab to defaults" button.
- **Dry-run previews:** any setting that makes TuneCraft touch files (tag writing, sidecar files, organizing, backups into the music folder) shows what would change, with a before/after list, before it can be switched on; the preview, journal and undo rules from the Library organization levels section apply.
- **Keys:** API keys are stored locally, shown masked, and never leave the machine except in calls to the service they belong to.
- The goal: many tabs, but every tab short, searchable and safe, so the page stays straightforward.

## Online art sources (built: MusicBrainz and Cover Art Archive)
- **Done:** MusicBrainz release search plus Cover Art Archive front covers, no key. Off by default (Albums → Online covers). A per-album "Find cover online" picker, and a background "Fetch missing covers" job (one request per second, cancel and resume) that applies confident matches, queues likely ones for review, and never overrides local art. Matches (release id, confidence, status) are stored on the user-data side. A provider trait is in place for the planned sources below. The now-playing bar shows the current album's cover too. The same lookup is available to scripts and agents (`tunecraft fetch-art`, the `fetch_art` MCP tool, `POST /v1/art/fetch`) and stays off until Online covers is on.
- **Still to do:** use a MusicBrainz release id from file tags or an acoustic fingerprint instead of a name search; a "check for better art" option; Discogs, Last.fm and fanart.tv providers.
- **Cover Art Archive** (MusicBrainz) is the default: it needs no key. Respect MusicBrainz's limit of 1 request per second, send a proper User-Agent (app name, version and a contact URL), and look albums up by MusicBrainz release id (from file tags, a fingerprint match, or a search by artist and album).
- **Cache for display only:** downloaded art lives in the thumbnail cache in the app data folder. It is never bundled or redistributed, and never written into the music folder unless the user chooses the sidecar or embed levels.
- **Discogs, Last.fm and fanart.tv are opt-in,** each with the user's own key and subject to that service's terms (rate limits, attribution, no bulk re-hosting).
- A local source always wins over an online one, and nothing is downloaded until the user turns online art on.

## Acoustic fingerprinting (planned)
- **Purpose:** relink re-encoded files (the audio-content hash only catches byte-identical audio), and identify tracks for metadata fixes through AcoustID and MusicBrainz, always with a review screen.
- **Licensing:** prefer a pure-Rust MIT or BSD implementation. `rusty-chromaprint` (MIT) is a port of Chromaprint; because the original Chromaprint library is LGPL-2.1, check where the port's code comes from before depending on it. Linking libchromaprint itself (LGPL-2.1) is acceptable only if needed, and only dynamically linked. Writing our own implementation from the published algorithm is the fallback.
- **AcoustID web service:** needs an application API key and has its own terms (free for non-commercial use, a rate limit of about 3 requests per second); only fingerprints and durations are sent, never audio.
- **"Clean up my library" service (opt-in):** a resumable background job that fingerprints the library, looks each track up on AcoustID, fetches release details from MusicBrainz (1 request per second), and only sends conflicting or ambiguous matches to the user's AI model, under a daily request cap that pauses until the provider's reset. The result is a proposals list (path, field, old, new, source, confidence, reason) sorted by confidence, which the user approves by category. Changes are applied at the chosen safety level, and nothing is written before approval. A prototype of this pipeline was proven on Chris's 54k-track library in December 2026.
- **Key setup walkthrough:** when the user turns the service on, a settings dialog explains what the AcoustID key is for, opens https://acoustid.org/new-application (it needs a free MusicBrainz login), and lets them paste and test the key. The same dialog covers the optional AI key (OpenRouter free models, another OpenAI-compatible provider, or a local Ollama model with no key). Keys are stored locally. Without an AI key the job still runs and leaves conflicts for manual review.

## Optional FFmpeg fallback decoder (built, opt-in)
Status: built. Settings can download a checksum-verified static build into the app data folder (or use one on the PATH or a chosen path), playing a WMA without it offers to download it, WMA tags and art come from our own ASF reader, and DRM-protected WMA files are refused with a plain-language message (the ASF header says they are locked, and FFmpeg cannot unlock them either). Original plan:
Chris's library has about 17,900 WMA files (84 GB, 528 of them WMA Lossless) that symphonia cannot decode, and he is keeping them as WMA. They need to be playable without changing TuneCraft's MIT license.
- **Opt-in, never bundled.** Settings button "Enable extra formats (FFmpeg)" downloads an official static FFmpeg build on demand (gyan.dev or BtbN on Windows, the equivalent official builds on macOS and Linux), verifies its checksum, and stores it in the app data directory. Nothing FFmpeg is shipped with TuneCraft, so TuneCraft stays MIT (the same approach Audacity uses).
- **Sidecar process.** FFmpeg runs as a separate process that decodes to PCM and streams it to the existing cpal output. It is used only when symphonia cannot decode a file, so everything symphonia handles keeps the normal gapless path. Gapless and seeking across the sidecar need a design pass.
- **Without it,** such files show as unsupported, with a hint to turn on extra formats. They stay in the library and keep their ratings and counts.
- **WMA tags (ASF) need a reader too.** lofty 0.26 has no ASF support (its modules cover AAC, APE, DSF, FLAC, ID3, IFF/WAV/AIFF, MP4, MPEG, Musepack, Ogg and WavPack), so WMA files currently get no tags from the scanner. Options to evaluate: a small MIT-compatible ASF tag reader written for this project (the container is documented in Microsoft's public ASF specification), a licence-checked Rust crate, or reading tags through the FFmpeg sidecar's ffprobe once it is enabled.
- **Rejected:** writing a WMA decoder from scratch. The codec has no complete public specification, and the known open implementations are LGPL derivatives, which is a licensing risk for an MIT project.

## User manual, in-app help, and hover text (built)
- **User manual (`docs/MANUAL.md`):** install, scan, playback, tags, themes, ingest, audit, organizer, AcoustID/MusicBrainz, Suno Connect, media server, agent control, troubleshooting, privacy.
- **In-app help:** offline searchable viewer (`F1` or `?`), rendering the bundled manual.
- **Hover text and circled-i popovers:** shared strings in `src/helpText.ts`; Ingest and Media Server already used this style, and the rest of the window now matches.

## ArtCraft project alignment
Conventions common to ArtCraft projects (checked against `storytold/artcraft`) to adopt before handoff:
- **Licensing and third-party attribution (done):** `NOTICE`, `THIRD_PARTY_LICENSES.md`, `licenses/`, `deny.toml`, and CI (`cargo deny check licenses` plus `scripts/check_npm_licenses.py`) so MIT-or-equivalent compliance is verified on every PR. Dual-licensed crates are used under their MIT/Apache-2.0 branch. Optional MIT / Apache-2.0 dual licensing of TuneCraft itself is still open if ArtCraft prefers it.
- **Packaging and release pipeline (started):** `.github/workflows/release.yml` builds unsigned, signing-ready installers on `v*` tags and `workflow_dispatch` (Windows NSIS/MSI, macOS DMG/app, Linux AppImage/deb) and attaches the `tunecraft` CLI. Signed builds and auto-update are still Phase 4.
- **Unified Cargo workspace (done):** root `Cargo.toml` workspace for `src-tauri` and `cli`, one `Cargo.lock`, and root commands `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`. `CLAUDE.md` points at `AGENTS.md`. Still open: shared `rustfmt.toml` and `.github/dependabot.yml`.
- **Performance and regression baselines (`docs/performance.md`, `test_data/`):** track scan, search, and virtualized-list benchmarks (including the 150k-track target) alongside deterministic fixture data for regression tests.

## Later
- **Tag writeback:** write ratings, favorites and other user data back to file tags (opt-in, through the plan, preview and undo flow). See Library organization levels above. Until then everything the user sets lives in the database only.
- Plugin and theme API (sandboxed), Subsonic/Navidrome client, remote-control web UI, local sonic-similarity radio, word-synced lyrics, classical-music views, podcasts, internet radio, device sync

## Open for contributors
Future or community-contributed work. The maintainer is not planning to build these items and welcomes anyone who wants to.

### Suno Connect Part 2: credit-spending actions
Remix (cover in a new style or voice), Extend from a chosen point, Regenerate (same lyrics and prompt, fresh takes), Get Stems, and Mashup. Each shows its credit cost and asks for confirmation first, and new takes land in the library for audition.

### Add a Suno song by link
Paste a `suno.com` song URL and import it as a cloud track, the same way owned generations already appear.

First step: test whether a signed-in API key can retrieve and stream someone else's public song by ID. The official API at `api.suno.com` needs a bearer key; unauthenticated audio requests return 401, and the CDN needs signed URLs. If a signed-in key cannot fetch another person's public song, stop and report that. Do not scrape the website as a fallback in this item.

### Follow a Suno artist
Give a handle, import that artist's published songs, and check for new ones on demand when their page is opened or on a user-set schedule.

The official API has no public artist/profile endpoint. Frame this as an optional, contributor-built **AI assistant** feature: the user supplies their own model API key, and an agent drives TuneCraft through its MCP/HTTP tools to find an artist's public songs and keep them refreshed. Scraping `suno.com` may conflict with Suno's terms, so the feature stays opt-in and is the user's choice.

Design it as a source adapter, the same way other library sources plug in. Tie it to the existing bring-your-own-key AI-help aspiration above: local or user-chosen model, preview before any library change, metadata only unless the user opts in.

## Non-goals (for now)
iPhone sync, streaming-service playback and DRM (Digital Rights Management), video, a store.








