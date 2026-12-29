# TuneCraft user manual

TuneCraft is a music player and library manager. It reads your files, plays them, and can repair or reorganize a library after you preview every change. Press **F1** or the **?** button for this manual inside the app. Help works offline.

This manual covers the current pre-alpha. Reading the library is always safe. Writing tags, renaming, moving, copying, quarantining, or downloading needs a plan, a preview, and your confirmation.

## Install and first run

You need Node.js 22 or newer and a current stable Rust toolchain if you build from source. Release packages are listed in the README.

1. Install the app, or from a clone run `npm install` then `npm run tauri dev`.
2. Click **Add folder…** and pick a music folder. You can add more than one folder, including a drive that is not always plugged in.
3. Click **Scan**. TuneCraft reads tags and fills the songs table. It does not change the files.
4. Double-click a song to play it. Pick an output device in the toolbar if the default is wrong. HDMI and display outputs are marked and are never chosen automatically.

Windows: Visual Studio 2022 Build Tools with Desktop development with C++, and the WebView2 runtime. macOS: Xcode Command Line Tools. Linux: the Tauri prerequisites plus an ALSA (Advanced Linux Sound Architecture) development package.

App data (database, settings, caches, credentials) lives in:

- Windows: `%APPDATA%\com.tunecraft.app`
- macOS: `~/Library/Application Support/com.tunecraft.app`
- Linux: `~/.local/share/com.tunecraft.app`

`TUNECRAFT_DATA_DIR` points the app at another folder. Music files stay where you keep them.

## Library scan

**Scan** walks every online library folder, reads tags with lofty, and updates `library.db`. A rescan skips files whose size and modified time are unchanged. New, changed, and removed files are picked up automatically while **watching** is shown.

- An unplugged drive is marked **offline**. Its songs stay in the library and are not treated as missing.
- A file whose tags are only partly readable is still added. Corrupt, unsupported, wrong-extension, DRM (Digital Rights Management), and partial-tag files appear under **Problems**.
- After a scan, a background pass hashes audio so a moved or renamed file can keep its rating, favorite, counts, custom fields, and playlist rows.
- **Settings → Library** lists folders, the missing-file count, and the log of matched moves and copies. **Forget missing files** drops that history after a confirmation. It cannot be undone. Music files are not deleted.

Formats TuneCraft plays itself: MP3, AAC/M4A, ALAC, FLAC, Ogg Vorbis, Opus, WAV, AIFF. WMA and similar files need the optional FFmpeg sidecar (**Settings → Extra formats**). DRM-protected WMA cannot be played.

## Playback

Playback runs in Rust, not in the webview. Gapless joins keep the output device open between tracks.

| Control | What it does |
|---|---|
| Previous | Restarts the track after 3 seconds; earlier than that, steps back |
| Play / Pause | Space |
| Next | Next track in the play order |
| Shuffle (S) | A permutation of the queue, each track once per pass |
| Repeat (R) | Off, all, or one |
| Seek | Drag the bar, or Left / Right for 5 seconds |
| Volume | Slider, mute (M), Up / Down arrows |
| Queue (Q) | Up Next: play next, add, remove, drag to reorder, clear |
| Mini-player | Ctrl+Shift+M. Always on top is optional |

**ReplayGain** (**Settings → Playback**) uses gain and peak tags already in the files: Off, Track, or Album, plus a pre-amp. Music files are not written.

OS media keys work when the platform session is available (SMTC on Windows, Now Playing on macOS, MPRIS on Linux).

A play is counted after 50% of the track or 4 minutes of listening, whichever comes first. A skip is counted when you move on before that. Ratings are half-stars, stored in the database (0 means unrated). Favorites and four custom fields are also database-only.

## Views, search, and playlists

- **Songs**: virtualized table. **Columns** chooses fields. Click a header to sort; Shift-click adds a sort column. **Column browser** filters Genre / Artist / Album.
- **Albums**: cover grid. Covers come from an embedded picture, then a `cover` / `folder` / `front` image, including Disc 1 / Disc 2 folders.
- **Search** matches prefixes of each typed word across title, artist, album, genre, and related fields.
- **Playlists**: `+` for a manual list, `✦+` for a smart list, folder button for grouping, import for M3U/M3U8. Drag to reorder. Export writes M3U8 outside the music folder.
- Smart rules use AND or OR, a sort, and an optional limit. Rating in rules is 0–100 (20 per star).
- **Import Apple library…** previews an Apple Music `Library.xml` (ratings, counts, user playlists) and writes only after you confirm. Built-in and smart iTunes playlists are skipped.

**Online covers** on the Albums bar is off by default. When on, MusicBrainz and the Cover Art Archive are asked for missing art, about one request per second. Images stay in the app data folder. Local art always wins. **Find cover online…** on an album lets you pick a match.

## Tag editing

Select one or more songs and click **Edit Tags…**, or **Edit tags…** on an album.

You can change title, artist, album artist, album, year, track, disc, genre, and comment, and embed, replace, or remove a JPEG or PNG cover (8 MB cap).

1. **Preview** builds a per-file before/after plan. Read-only, missing, unsupported, and DRM files are skipped and listed.
2. **Confirm & Apply** writes the files. Prior tags and pictures are journaled.
3. **Undo** restores that batch. **Edit history** lists recent batches.

Ratings, play counts, and custom fields are not written into tags. They stay in the database.

## Themes and session

The toolbar theme button cycles Auto, Light, and Dark. **Settings → Appearance** has the same choice. **Restore session on launch** brings back the window, last view, search, sort, and the paused queue. Playback never starts on its own.

## Ingest: Basic, Advanced, and the zero-touch pass

**Ingest** in the sidebar opens the catalog and repair tools.

**Basic** shows preset cards. **Zero-Touch Catalog** is the default: walk folders, read tags, fill the database, write nothing. Other presets:

- **Health & Duplicate Audit**: deep-decode integrity, audio hashes, bit-for-bit SHA-256, duplicate groups, reports.
- **Catalog + Online Art**: catalog, then cache missing covers. Music folders are not written.
- **Copy & Organize into Managed Folder**: copy into a template after preview. Originals stay.
- **Organize / Rename**: rename or move after preview.
- **Audit & Quarantine Duplicates**: move extras into quarantine after preview. Nothing is permanently deleted.
- **Identify & verify my songs**: local fingerprints, optional AcoustID lookup.

**Advanced** exposes scope (folder, library, or whole drive with OS folders skipped), recursion, offline skip, hidden files, symlinks, tag reading, filename salvage, ReplayGain, local art, integrity depth, hashes, DRM and unsupported flags, and report export. Each option has a circled **i** that says what it does, what it does not do, and whether it touches disk or the network.

Whole-drive scans skip operating-system folders. A catalog pass opens music files for reading only.

## Forensic audit and reports

**Duplicates** (or the Problems list) shows:

- **Exact copies**: identical bytes (SHA-256).
- **Same audio**: identical audio content even when tags or names differ.
- **Problems**: scan skips and partial reads.

Export CSV or JSON to a place you pick. These reports never delete or rewrite music. CLI: `tunecraft ingest duplicates` and `tunecraft ingest export --report problems|duplicates --format csv|json`.

## Organizer, renamer, quarantine, and undo

Organize modes: leave in place (default), rename in place, move into a template, copy to a managed folder.

Templates use `{album_artist}`, `{artist}`, `{album}`, `{year}`, `{disc}`, `{track}`, `{title}`, `{ext}`, `{genre}`. Windows reserved names and illegal characters are sanitized. Sidecars (`.lrc`, `cover.jpg`, and similar) can travel with tracks.

Collisions never overwrite. Choices: skip, append a number, or quarantine the duplicate.

**Quarantine** moves a file into a folder you choose and writes a JSON note beside it. **Restore** or **Undo** puts it back. TuneCraft never permanently deletes a quarantined file.

Every organize, rename, copy, or quarantine run is plan → preview → confirm → undo. The same flow is on `/v1/ingest/organize/*`, `tunecraft ingest organize`, and MCP `ingest_*_organize`.

## AcoustID and MusicBrainz matching

**Identify & verify my songs** computes a Chromaprint-compatible fingerprint locally and stores it with duration. Unchanged files (size, mtime, hash) are skipped. Suno cloud tracks with no local file are skipped.

Lookups are opt-in. They send fingerprints and durations, never audio.

You need your own keys in **Settings → AcoustID**:

1. **Application API key** from [acoustid.org/new-application](https://acoustid.org/new-application) (needs a free MusicBrainz login). This identifies TuneCraft to AcoustID.
2. **User API key** from [acoustid.org/api-key](https://acoustid.org/api-key). Optional until **1 January 2027**. From that date, lookups need the user key as well.

Keys are stored in `acoustid-credentials.json` in the app data folder (mode 0600 on Unix), never in the repo, never in `settings.json`, and never in logs.

After a lookup, TuneCraft fills a review queue, flags likely mis-tags, groups acoustic duplicates, and can offer Cover Art Archive upgrades for art below 500 px. Accept or reject matches. Writing tags or art still goes through preview, confirm, and undo. You can write matches to the database only, or to tags after confirmation.

MusicBrainz is limited to about one request per second. AcoustID is limited to about three requests per second. Answers are cached in SQLite.

## Suno Connect

**Settings → Suno** connects an API key or a suno.com sign-in. **Sign in with Suno** is the path that can list **My Songs** (`library:read`). An API key alone may get 403 on the full library listing.

After connect, TuneCraft imports generations you own as streamable cloud tracks (`suno://…`). Nothing is written to the music folder until you download.

- **Sync now**, or a sync interval in minutes (0 = manual / on start). Sync never spends generation credits.
- **Include liked songs by others** imports liked tracks marked not-owned. Likes on suno.com are not changed.
- Streaming uses Suno's stream endpoint. The songs table marks cloud tracks with ☁ and downloaded copies with ⬇.
- Select a Suno track and press **I** for details, style, lyrics, and synced words when alignment is available.
- **Download…** needs a download folder. Preview, then confirm. MP3 or WAV. A download credit is spent only if the API requires it and you confirm. Undo removes the downloaded file TuneCraft wrote.
- **Hidden** is TuneCraft-only. **H** or **Hide / Unhide** does not change suno.com. The API cannot delete songs there.
- **Auto-hide songs rated 1 star** (Settings → Suno) hides a track in TuneCraft when you rate it 1 star. 0 is still unrated.
- Workspaces, playlists, and albums from Suno appear as playlists named `Workspace: …`, `Playlist: …`, and `Album: …` in a Suno folder.

Suno Connect Part 2 (remix, extend, regenerate, stems, mashup) is not in this build. Those actions spend credits and are listed on the roadmap.

## Media server (DLNA / UPnP and OpenSubsonic)

**Settings → Media Server** is off by default. When enabled, TVs, receivers, and phone apps on your home network can browse and play the library. The server is read-only except Subsonic star, rating, and scrobble, which update TuneCraft user data only.

- **DLNA / UPnP AV**: SSDP discovery. Clients see Artists, Albums, Playlists, and Suno. No transcoding. The TV cannot edit the library.
- **OpenSubsonic**: REST at `/rest`. Needs at least one username and password. Apps such as Symfonium, DSub, play:Sub, Feishin, and Supersonic can connect.
- Default port **8200** (0 in the port field means 8200). Agent control stays on **7766**.
- **LAN-only by default.** Non-private source addresses are refused unless **Allow outside my network** is on. That option shows a warning and is off by default. It does not add encryption or a public hostname. Leave it off on home Wi-Fi.
- **Include hidden tracks** is off by default. Hidden tracks stay off the network unless you turn it on.
- **Include Suno tracks** lets clients play cloud tracks. TuneCraft proxies the stream. Clients never see Suno URLs or your Suno login. A downloaded local copy is used when it exists.
- Subsonic passwords live in `media-server-users.json` (mode 0600 on Unix). Token+salt authentication needs the original password, so it is not hashed away. Passwords are never logged and never returned by status APIs.
- The media server never serves the `/v1` agent API.

A QR code of the server URL is shown while it is running.

## Agent control: HTTP `/v1`, CLI, and MCP

**Agent control** is off by default. **Allow local control** starts HTTP on `127.0.0.1` only, default port 7766, with a bearer token in `api.json` (mode 0600 on Unix). **New token** invalidates the old one at once.

Build the command-line tool with `cargo build -p tunecraft-cli --release`. Examples:

```
tunecraft status
tunecraft play "dark side"
tunecraft ingest plan '{"preset":"zero_touch"}'
tunecraft media-server status
tunecraft mcp
```

`tunecraft mcp` speaks MCP (Model Context Protocol) over standard input/output for Claude Desktop, Cursor, and similar tools. Every tool calls the same code as the window. Tag, organize, fingerprint, and Suno download writes still need a plan id and `"confirm": true`.

The HTTP API is `http://127.0.0.1:<port>/v1`. Details: [AGENT_CONTROL.md](AGENT_CONTROL.md).

The media server and the agent API are separate. Turning on the media server does not expose `/v1`.

## Keyboard shortcuts

| Key | Action |
|---|---|
| F1 | Open Help |
| Space | Play / pause |
| Left / Right | Seek 5 seconds |
| Up / Down | Volume |
| M | Mute |
| S | Shuffle |
| R | Repeat |
| Q | Queue |
| H | Hide / unhide the selected track |
| I | Suno details for the selected Suno track |
| Ctrl+Shift+M | Mini-player |

Shortcuts are ignored while you type in a field, except F1.

## Troubleshooting

**No sound.** Check the output device. If the saved device is missing, TuneCraft falls back to a non-HDMI output and shows a notice. HDMI is never chosen automatically.

**A file will not play.** Open **Problems**. Unsupported WMA needs FFmpeg. DRM-protected WMA cannot be unlocked. CAF, MKA, MKV, and WebM may be indexed by file name only.

**Scan found nothing.** Confirm the folder is online and contains supported files. A missing folder is an error and does not empty the library.

**Ratings vanished after a rename.** Wait for "Matching files for move tracking". The audio hash must finish before a moved file is relinked. Re-encodes are not matched; that needs fingerprinting.

**Online covers do nothing.** Turn on **Online covers**. The job needs the network and stays at about one request per second.

**AcoustID lookup fails.** Save an application key. From 1 January 2027 also save a user key. Lookups need the network.

**Suno library is empty after an API key.** Use **Sign in with Suno** so the token includes `library:read`.

**Phone cannot see the media server.** Enable it, stay on the same Wi-Fi, and leave **Allow outside my network** off unless you understand the warning. OpenSubsonic needs a user. Some TVs need DLNA left on and a rescan of media servers.

**CLI says the app cannot be found.** Start TuneCraft and turn on Agent control. Exit code 2 means the app is not running or Agent control is off.

**Help is empty.** The manual is bundled. Rebuild the UI with `npm run build` if you are running from source.

## Privacy and security

TuneCraft does not require an account.

| What | Where | Notes |
|---|---|---|
| Library index, ratings, playlists, fingerprints, Suno clip metadata | `library.db` in app data | Rebuildable catalog plus user data. Not stored in the music folder. |
| Settings | `settings.json` | Device, folders, theme, feature flags. No API secrets. |
| Agent token | `api.json` | Mode 0600 on Unix. Treat it like a local password. |
| Suno token or API key | `suno-credentials.json` | Mode 0600 on Unix. Never logged. |
| AcoustID keys | `acoustid-credentials.json` | Mode 0600 on Unix. Never logged. |
| Subsonic passwords | `media-server-users.json` | Mode 0600 on Unix. Needed in recoverable form for token+salt. Never logged. |
| Cover thumbnails and online art | `thumbs/`, `onlineart/` | Display cache only. |
| FFmpeg | app data, if you enabled it | Downloaded on request, checksum-verified, not bundled. |

Network use is opt-in: online covers, AcoustID/MusicBrainz lookups, Suno, FFmpeg download, and the media server. A default install does not call those services.

The agent API refuses requests with an `Origin` header or a non-loopback `Host`, which blocks drive-by web pages and DNS rebinding. Any program running as you can read `api.json`, so leave Agent control off when you do not use it.

Writes to music files always use plan, preview, confirm, and undo. Quarantine never permanently deletes.

## Where to go next

- [README.md](../README.md) — build and checks
- [AGENT_CONTROL.md](AGENT_CONTROL.md) — full HTTP, CLI, and MCP reference
- [MEDIA_SERVER_ADAPTERS.md](MEDIA_SERVER_ADAPTERS.md) — adding a media-server protocol
- [ARCHITECTURE.md](ARCHITECTURE.md) — how the pieces fit
- [ROADMAP.md](../ROADMAP.md) — planned work and contributor items
