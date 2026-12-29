# Changelog

All notable changes to TuneCraft are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). The project is pre-alpha (`0.0.1`); dates are the merge or commit dates on `main`.

## [Unreleased]

### Added

- App-wide hover tooltips and circled-i help popovers on controls that did not already have them.
- Searchable in-app Help viewer (F1 and the `?` button) that renders the bundled `docs/MANUAL.md` offline.
- User manual, this changelog, and `CLAUDE.md` for coding agents.
- Roadmap contributor items: add a Suno song by link, and follow a Suno artist through an optional bring-your-own-key assistant.

## [2026-12-29] — Media server, fingerprinting, Suno Connect

### Added

- LAN media server, off by default: DLNA / UPnP AV and OpenSubsonic, LAN-only default, outside-access warning, Suno stream proxy, hidden-track filter (#13).
- Ingest Part 3: local Chromaprint-compatible fingerprints, opt-in AcoustID and MusicBrainz matching, review queue, Cover Art Archive upgrade offers (#12).
- Suno Connect Part 1: sign-in, cloud library, streaming, synced lyrics, optional download with preview and undo, Hidden flag, 1-star auto-hide, workspace and playlist mirrors (#11).

## [2026-12-28] — Safe organizer

### Added

- Ingest Part 2: organizer, renamer, copy-to-managed-folder, and quarantine with plan, preview, confirm, and undo. Quarantine never permanently deletes (#10).

## [2026-12-25] — Zero-touch ingest

### Added

- Ingest Part 1: Basic / Advanced ingest panel, zero-touch catalog, forensic audit, duplicate reports, CSV/JSON export, and the same flow on HTTP, CLI, and MCP (#9).

## [2026-12-24] — Handoff hygiene

### Added

- Cargo workspace, `NOTICE`, `THIRD_PARTY_LICENSES.md`, license checks in CI, and unsigned release bundles (#8).

## [2026-12-22] — Tags, playback, library views, polish

### Added

- Theme (system / light / dark), session restore, playlist folders, split-album covers (#7).
- Tag and cover-art editing with plan, preview, confirm, and undo (#6).
- Play queue, ReplayGain, media keys, mini-player (#5).
- Multiple library folders, column browser, playlist import, ingest fallbacks (#4).

## [2026-12-15] — Problem files

### Added

- Keep tracks with bad tags and list every skipped or problem file (#3).

## [2026-12-11] — Toolbar and first fixes

### Added

- Main toolbar with shuffle, repeat, and now-playing controls (#2).
- DRM-protected WMA explanation, `fetch-art` for agents, relink settings (#1).
- Online album covers from MusicBrainz and the Cover Art Archive.
- Optional FFmpeg fallback decoder and WMA/ASF support.
- Local agent API, `tunecraft` CLI, and MCP server.

## [2026-12-09] — Library and playback foundation

### Added

- Moved-file tracking by audio-content hash.
- Albums view, cover art, playlists, folder watching, play stats, output-device fallback.
- Ratings, favorites, custom fields, column chooser, multi-column sort.
- Library scan with SQLite FTS5 and a virtualized songs table.
- Gapless playback engine spike (symphonia, rubato, cpal).
- Initial Tauri 2 + React scaffold, MIT license, CI.
