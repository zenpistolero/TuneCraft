# CLAUDE.md — TuneCraft agent guide

Read [AGENTS.md](AGENTS.md) first. This file is the map: layout, commands, licenses, migrations, and how to extend ingest or the media server.

## Layout

| Path | Owns |
|---|---|
| `src/` | React + TypeScript UI. Help copy lives in `src/helpText.ts`. The in-app manual is `docs/MANUAL.md`, imported as raw text. |
| `src-tauri/src/` | Rust core. App binary `tunecraft-app`. |
| `src-tauri/src/audio/` | Gapless playback (symphonia, rubato, cpal). |
| `src-tauri/src/library/` | Folder scan and tag read. |
| `src-tauri/src/db/` | SQLite schema, migrations, FTS5, playlists, ingest tables. |
| `src-tauri/src/tags/` | Tag and cover writes: plan, journal, undo. |
| `src-tauri/src/ingest/` | Catalog, forensic audit, organizer, quarantine. |
| `src-tauri/src/fingerprint/` | Local Chromaprint, AcoustID, MusicBrainz review. |
| `src-tauri/src/suno/` | Suno Connect: auth, sync, stream cache, download plans. |
| `src-tauri/src/media_server/` | DLNA / UPnP AV and OpenSubsonic. Off by default. |
| `src-tauri/src/api/` | Localhost HTTP `/v1`, bearer token, SSE. |
| `cli/` | `tunecraft` CLI and `tunecraft mcp`. |
| `docs/` | Architecture, formats, agent control, media-server adapters, user manual. |

The repo root is a Cargo workspace (`src-tauri` and `cli`) with one lockfile.

## Build and test

```
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
npm run build
cargo deny check licenses
python3 scripts/check_npm_licenses.py
```

App-level: `npm run tauri build -- --debug --no-bundle`. Dev: `npm run tauri dev`.

Tests and examples must use temp fixtures. Never touch a real user library. Never play to an HDMI / display device.

## License rules

- TuneCraft is MIT.
- Dependencies must be MIT, Apache-2.0, BSD, ISC, or similarly permissive. MPL-2.0 (symphonia) is allowed.
- No GPL, LGPL, or AGPL code, assets, or text. Do not copy from GPL players.
- After a dependency change, refresh `NOTICE` and `THIRD_PARTY_LICENSES.md` and re-run both license checks.
- Do not add a UPnP crate that is GPL/LGPL. SSDP and MediaServer XML are implemented in-tree.

## Safety

Any write to a music file (tags, covers, rename, move, copy, quarantine, Suno download) must:

1. Build a plan.
2. Show a preview / diff.
3. Require confirmation.
4. Journal or back up.
5. Provide undo.
6. Include a dry-run path and tests that prove undo.

Catalog, scan, fingerprint, and reports open files for reading only.

## Database migrations

Schema version is `PRAGMA user_version`. `MIGRATIONS` in `src-tauri/src/db/mod.rs` is a list of SQL batches. Index `N` upgrades version `N` to `N+1`.

- Never edit a migration that has shipped.
- Append a new string to `MIGRATIONS`.
- Keep `user_data`, playlists, and similar user-side tables keyed so they survive rescans.
- Tests assert `user_version == MIGRATIONS.len()`.

Current shipped version is 14 (fingerprints and related tables). Confirm `MIGRATIONS.len()` before adding one.

## How to add an ingest step

1. Describe the option in `src-tauri/src/ingest/options.rs`: `id`, `does`, `does_not`, `touches_disk`, `uses_network`, `implemented`. The UI reads those fields for badges and HelpTip.
2. If it is a new preset, add it to `presets()` and `apply_preset`.
3. Run read-only work in the ingest job (`src-tauri/src/ingest/mod.rs`). Persist results in SQLite through a new migration if needed.
4. If the step writes files, add a plan type, preview, `confirm: true` apply, journal, and undo. Follow `organize.rs` and `tags/`.
5. Expose the same actions on Tauri commands, `/v1/ingest/…`, `tunecraft ingest …`, and MCP tools in `cli/src/tools.rs`.
6. Add tests with generated files in a temp directory.
7. Document the step in `docs/MANUAL.md` and add HelpTip copy.

Zero-touch remains the default. A catalog pass must keep `touches_disk: false`.

## How to add a media-server adapter

Follow [docs/MEDIA_SERVER_ADAPTERS.md](docs/MEDIA_SERVER_ADAPTERS.md):

1. Create `src-tauri/src/media_server/<name>/mod.rs`.
2. Implement `MediaServerAdapter` (`id`, `name`, `port`, `capabilities`, `start`, `stop`, `status`).
3. Handle HTTP paths and register the adapter in `Manager::start`.
4. Add a Settings toggle, HelpTip, and `/v1/media-server/config` field.
5. Stay read-only except Subsonic star / rating / scrobble, which update TuneCraft user data only.
6. Do not mount `/v1` on the media-server port. Do not return Suno credentials or Suno URLs.
7. Tests must not touch real network devices. Reuse `testhttp`.

LAN-only is the default. **Allow outside my network** stays off unless the user confirms the warning.

## UI help

- Hover titles and circled-i popovers use `HelpTip` and `src/helpText.ts`.
- Say what the control does, what it does not do, and whether it touches disk or the network.
- F1 and the `?` button open `HelpViewer`, which searches the bundled manual.

## Docs to keep in sync

User-facing behavior: `docs/MANUAL.md`. Agent API: `docs/AGENT_CONTROL.md`. Contributor work: `ROADMAP.md` "Open for contributors". History: `CHANGELOG.md`.
