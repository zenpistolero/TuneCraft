# TuneCraft

**Open-source, MIT-licensed, cross-platform music player and library manager.**
A familiar iTunes-style app without the bloat.

> **Status: pre-alpha.** You can scan a music folder into a searchable library (and it keeps watching the folder for
> new, changed and removed files; several folders, including drives that are sometimes offline), browse it as a songs table, a Genre / Artist / Album column browser, or an album grid with cover art, and double-click to
> play gapless through your chosen output device. A scan keeps a file whose tags are only partly readable, and lists
> every skipped or problem file (corrupt, unsupported, wrong extension, DRM, partial tags) in the app and with
> `tunecraft problems`. You can rate tracks (half stars), mark favorites, fill four custom
> fields, pick columns and sort by several columns, build manual and smart playlists (export them as M3U8), and play
> and skip counts are tracked. Playlists can be grouped in folders, reordered by drag-and-drop, imported from M3U/M3U8, and ratings and playlists can be imported from an Apple Music Library.xml after a preview. The last view and paused queue can be restored on the next launch, and the theme can follow the system or stay light or dark. Ratings, counts and playlist entries follow a file when it is moved or renamed, even
> across tag edits (matched by a hash of the audio data). You can edit tags and cover art on one track or a selection: every write is planned, previewed, confirmed, and can be undone. You can also preview, confirm and undo organize, rename, copy-to-managed-folder and quarantine; quarantine never permanently deletes a file. An optional LAN media server (DLNA/UPnP AV and OpenSubsonic, off by default) lets TVs and phone apps play the library, including Suno cloud tracks, without sharing your Suno login. See [ROADMAP.md](ROADMAP.md) and [docs/MEDIA_SERVER_ADAPTERS.md](docs/MEDIA_SERVER_ADAPTERS.md).

## Goals

- **Familiar first.** Source list on the left, songs/albums in the middle, now-playing bar, search box at top.
  If you have used iTunes, MusicBee or Winamp, you already know how to use it.
- **Gapless by default**, fast on 100,000+ track libraries, light on memory.
- **Windows, macOS and Linux** from one codebase.
- **Your files, your rules.** Smart playlists, tag editing, file organizing and duplicate finding are built in, not plugin hunts.
- **Optional AI help, later:** bring your own API key (or a local model) to assist with sorting, renaming, fingerprinting, artwork and metadata cleanup. Every change is previewed first, and only metadata is ever sent. See [ROADMAP.md](ROADMAP.md).
- **MIT licensed.** No code is copied from GPL players.

## The preview-before-write promise

TuneCraft never changes your music files without showing you first:

1. **Plan:** every bulk change (tag edits, renames, moves, deletes) builds a plan you can read, with a per-file before/after diff.
2. **Dry run:** nothing is written until you confirm.
3. **Backup and undo:** originals are backed up (or the change is journaled) so any batch can be undone.

Reading your library is always safe. Writing is always explicit.

## Tech stack

| Layer | Choice |
|---|---|
| App shell | [Tauri 2](https://tauri.app) (Rust) |
| Audio decode / resample / output | symphonia / rubato / cpal |
| Tags | lofty (read, and write through plan → preview → confirm → undo) |
| Library database | SQLite via rusqlite (FTS5) |
| Cover art thumbnails | image (jpeg, png, bmp, gif, webp) |
| Online covers (off by default) | MusicBrainz and the Cover Art Archive via ureq (HTTP, rustls) and strsim |
| OS media controls | souvlaki (SMTC, Now Playing, MPRIS) |
| Moved-file tracking | blake3 hash of the audio data |
| Folder watching | notify |
| UI | React + TypeScript + Vite |

Playback runs in Rust, not in the webview, so it behaves the same on all three operating systems.
Details: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). Format and database policy: [docs/FORMATS.md](docs/FORMATS.md). Research behind these choices: [docs/research/](docs/research/).

## Build from source

Common to all platforms: [Node.js](https://nodejs.org) 22 or newer and [Rust](https://rustup.rs) (stable, via rustup).

```
git clone https://github.com/zenpistolero/TuneCraft.git
cd TuneCraft
npm install
npm run tauri dev          # run the app with hot reload
npm run tauri build -- --debug --no-bundle   # compile only, no installer
```

### Windows
- Visual Studio 2022 Build Tools with the **Desktop development with C++** workload.
- WebView2 runtime (already included in Windows 10/11).
- Rust target: `stable-x86_64-pc-windows-msvc` (the rustup default on Windows).

### macOS
- Xcode Command Line Tools: `xcode-select --install`

### Linux (Debian/Ubuntu)
```
sudo apt update
sudo apt install -y libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev \
  libssl-dev libayatana-appindicator3-dev librsvg2-dev libasound2-dev pkg-config
```
Other distributions: see the [Tauri prerequisites](https://tauri.app/start/prerequisites/) and install your ALSA (Advanced Linux Sound Architecture) development package.

## Checks

```
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p tunecraft --example devices    # prints your audio output devices
cargo run -p tunecraft --release --example gapless -- a.mp3 b.flac   # plays files back to back and logs the join (never uses an HDMI device)
cargo run -p tunecraft --release --example scan -- <music folder> <database file>   # read-only scan, prints a summary
cargo run -p tunecraft --release --example albums -- <database file> <thumbnail folder>   # album count, cover art coverage, thumbnail cache size
cargo run -p tunecraft --release --example watch    # folder-watcher check in a temp folder (add, change, remove, re-add, rename)
cargo run -p tunecraft --release --example coverart_run -- <database copy> <data folder> [limit]   # online cover job on a COPY of the database (needs network, ~2-3 s per album)
cargo run -p tunecraft --release --example hash -- <database file> [--limit N]   # audio-hash pass over a database copy: files/s, MB/s (reads music, never writes it)
npm run build                  # type-check and bundle the UI
cargo deny check licenses      # Rust dependency licenses (install cargo-deny first)
python3 scripts/check_npm_licenses.py
```

CI (`.github/workflows/ci.yml`) runs the format, Clippy, test, UI, and license checks on Windows, macOS, and Linux.


## Project layout

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). In short: `src-tauri/` is the Rust core (app binary `tunecraft-app`), `src/` is the UI, `cli/` is the `tunecraft` command-line tool and MCP server, `docs/` holds plans and research. The repo root is a Cargo workspace so both crates share one lockfile.

## Control it from scripts and AI agents

Turn on **Agent control** in the toolbar and TuneCraft listens on 127.0.0.1 (off by default, bearer token). The `tunecraft` command (`cargo build -p tunecraft-cli --release`) and its MCP server (`tunecraft mcp`) use that API: `tunecraft play "dark side"`, `tunecraft rate current 4.5`. See [docs/AGENT_CONTROL.md](docs/AGENT_CONTROL.md).

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). AI coding agents: read [AGENTS.md](AGENTS.md) and [CLAUDE.md](CLAUDE.md) first.

User manual: [docs/MANUAL.md](docs/MANUAL.md). In the app, press **F1** or the **?** button. History: [CHANGELOG.md](CHANGELOG.md).

## Release builds

Push a `v*` tag, or run the **Release** workflow by hand. `.github/workflows/release.yml` builds:

- Windows: NSIS and MSI installers, plus the `tunecraft` CLI
- macOS: DMG and `.app`, plus the `tunecraft` CLI (ad-hoc signed until a Developer ID is configured)
- Linux: AppImage and `.deb`, plus the `tunecraft` CLI

Tag builds create a draft GitHub Release. These packages are unsigned and meant to be signing-ready. The Cargo app binary is `tunecraft-app` so it does not collide with the `tunecraft` CLI in the shared workspace `target/` directory.

## License

[MIT](LICENSE) © 2026 Chris Patterson

Third-party crates and npm packages are listed in [NOTICE](NOTICE) and [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md). License texts are in [licenses/](licenses/).





