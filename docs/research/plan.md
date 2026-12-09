# TuneCraft — Plan (research phase output)

_Compiled 2026-12-09. Evidence for claims is in features.md and voices.md; license facts marked [crates.io] come from the crates.io API I queried today, [page] from a page I opened, and [bg] from my background knowledge that I did **not** verify today. Effort numbers are my judgment, not measured._

## 1. Product thesis
A **local-library music manager** that looks like what people already know (left source list, central song/album view, now-playing bar, search box at top), but fixes the things forums complain about:
1. Never loses or silently rewrites your files (preview + undo for every bulk write).
2. Fast at 100k+ tracks, light on RAM, gapless by default.
3. Same app on Windows, macOS, Linux. (MusicBee is the community favourite but Windows-only/closed; Swinsian is Mac-only/paid; Strawberry/Clementine are GPL with a dated UI.)
4. Smart playlists, tag editing, file organizing and duplicates are built in with sane UI, not plugin-hunting.
5. Familiar first, customizable second (themes via simple files; plugins later).

Non-goals for v1: iPhone sync (Apple-controlled; not researched in depth), Apple Music / streaming playback and DRM, video, a store.

## 2. Scope: MVP vs later
### MVP ("daily-driver alpha")
- **Library:** add folders, background scan + watch, SQLite store, tags/art via a tag library, incremental rescan, offline-drive tolerance (don't drop tracks when a drive is missing). Import iTunes/Apple Music XML or Library file for play counts, ratings, playlists.
- **Views:** Songs table (sortable, resizable columns), iTunes-style **column browser** (Genre/Artist/Album), Album grid with cover art, folder view. Virtualized lists. Instant search across fields.
- **Playback:** gapless, play/pause/seek/next/prev, queue (play next / add to end), shuffle (true shuffle) and repeat, volume, output device choice, **ReplayGain** (read tags), OS media keys + system media controls, mini-player.
- **Playlists:** manual playlists + folders, import/export M3U, **basic smart playlists** (rule builder: any tag, rating, play count, last played, date added; AND/OR).
- **Tagging:** edit single/multiple tracks, embed/replace cover art. Writes are explicit with a confirm.
- **Polish:** keyboard shortcuts (incl. search focus), light/dark theme, large-text option, restore session, ratings and play counts.
- **Formats:** MP3, FLAC, AAC/M4A, ALAC, Ogg Vorbis, Opus, WAV, AIFF (what the decoder library supports natively; check per library docs).

### v0.5 – v1.0
Crossfade, EQ + preamp, ReplayGain/EBU R128 scanning, lyrics (embedded + .lrc), scrobbling (Last.fm, ListenBrainz), file organizer/renamer with preview+undo, duplicate finder with "ignore this one" memory, MusicBrainz/AcoustID tagging with a review screen, library health checks (incomplete albums, inconsistent album artist), playback speed, sleep timer, multiple libraries, CUE support, WASAPI/CoreAudio exclusive, playlist export with file copies, sync to folder/SD/DAP with transcoding, podcasts, internet radio, accessibility audit (screen reader, high contrast), installers + auto-update.

### Later
Plugin/theme API (sandboxed), Subsonic/Navidrome client, remote control web UI, local sonic-similarity radio (nobody offers this locally except via Plex server), mobile companion, word-synced lyrics (elrc/ttml), classical-music tag views (work/movement/composer).

### Where nobody serves users well (opportunities)
1. A **cross-platform, open, MusicBee-quality** manager (Windows-only/closed MB; see voices.md B5).
2. Metadata **stored in files** with all rating styles handled (Reddit must-have thread).
3. **Transparent** bulk fixes (preview/undo; "albums" author's complaint).
4. **Resilient external drives** + incomplete-album detection.
5. **Migration from iTunes** with play counts/playlists (MB, Swinsian do it; most others don't).
6. Sonic/mood discovery without a server.
7. Word-synced lyrics.

## 3. Tech stack candidates
Key technical demands: (a) gapless with sample-accurate joins, (b) sane output-device control incl. exclusive mode, (c) 100k+ track tables staying smooth, (d) one codebase on 3 OSes, (e) small installer and RAM, (f) agent-friendly (strong types, good tests, headless testability).

| Stack | Audio | Gapless | Big-list perf | License/pitfalls | Verdict |
|---|---|---|---|---|---|
| **Tauri 2 + Rust core, Svelte/React UI** | Rust: symphonia (decode), rubato (resample), cpal (output), wasapi crate for exclusive | Do it in Rust, not in the webview. Symphonia's maintainer explains the pattern: enable_gapless trimming, preload next track on another thread, never reopen the audio device, fixed output rate + resampler [page: github.com/pdeljanov/Symphonia/discussions/169] | Rust + SQLite (+FTS) + virtualized list in webview: fine if engineered (judgment) | All MIT/Apache except symphonia MPL-2.0 (file-level copyleft, OK to link from MIT code) [crates.io]. Webview differences per OS (WebKitGTK on Linux; a Tauri issue shows local-file HTML audio failing on Linux webkit [page: github.com/tauri-apps/tauri/issues/8654]) → avoid HTML <audio>. Plexamp moved from Electron to Tauri with WASAPI exclusive support [page: XDA]. | **Top pick** |
| **.NET + Avalonia (C#)** | NAudio (Windows WASAPI/ASIO, MIT [page]); cross-platform audio is weaker: need another backend (e.g. LibVLCSharp or miniaudio bindings) [bg] | Doable with own mixer on top of a decoder; more custom work off-Windows | Avalonia has virtualized DataGrid/ItemsRepeater (bg); C# is productive | Avalonia is MIT [page]. libVLC is LGPL [page: videolan.org press release] | **Runner-up**, esp. if Chris already works in C# (check C:\dev findings) |
| **Qt 6 / C++** | Qt Multimedia, or GStreamer/FFmpeg/miniaudio; TagLib for tags | Possible, more manual | Best-in-class table/model views (Strawberry, Clementine, Elisa use Qt) | Qt is LGPL/GPL/commercial: dynamic-link under LGPL for an MIT app [bg]; TagLib LGPL/MPL [page: Wikipedia/GitHub]; Strawberry is GPL — cannot copy its code [page: LWN] | Great engine, heavier build/packaging and C++ review burden |
| **Electron + Web Audio/HTML audio** | Chromium audio | Hard. A Tauri dev spent months and abandoned WebAudio/MSE/WASM-worklet/WebRTC approaches for Rust Symphonia+cpal because of gaps [page: slavbasharov.com/blog/musicat-road-to-gapless] | Fine with virtualization | Dopamine (Electron) used 473.8 MiB across eight processes in one review [page: LinuxLinks] | Not recommended for the audio engine. Fine for UI-only experiments |
| **Flutter + media_kit (libmpv)** | libmpv via media_kit [pub.dev] | mpv supports gapless playlists (bg) | Fine | mpv is GPLv2+ by default; LGPL only if built with -Dgpl=false [page: licenseware wiki on mpv]. Prebuilt libmpv binaries may be GPL → risky for MIT distribution. | Avoid unless LGPL builds are guaranteed |
| Rust native GUI (egui/Slint/Iced) | same Rust audio stack | same | OK | Slint is GPL/commercial/Royalty-free licence [bg] — check | Interesting later; less familiar "look" without lots of work |

**Recommendation:** Tauri 2 + Rust engine + SQLite + a typed web UI. If, after the C:\dev review, Chris's comfort is strongly C#, Avalonia becomes the pick and we should prototype audio first on all three OSes.

**First technical spike (2–3 days, decides everything):** a headless Rust binary that plays two FLAC and two MP3 files gaplessly with ReplayGain through cpal, with an automated test that proves sample-continuity by rendering to a WAV and checking for silence/discontinuity. Then do a 150k-row synthetic library in SQLite + virtualized list to confirm scroll/search speed. If both pass, commit to Tauri.

## 4. Libraries worth reusing (permissive) and pitfalls
| Need | Library | License | Notes |
|---|---|---|---|
| Decode | symphonia 0.6.1 | MPL-2.0 [crates.io] | Pure Rust; MPL = keep its files' notices and share changes to *its* files only |
| Output | cpal 0.18.2 | Apache-2.0 [crates.io] | Exclusive/raw mode: the open WASAPI raw-mode issue is about capture; I did not find confirmed exclusive-mode playback in cpal. Use the wasapi crate (MIT, 0.28.0 [crates.io]) for exclusive on Windows. |
| High-level playback (optional) | rodio 0.23.0 | MIT OR Apache-2.0 [crates.io] | Fine for prototypes; for true gapless we probably write our own mixer |
| Resample | rubato 5.1.0 | MIT OR Apache-2.0 [crates.io] | Recommended by Symphonia's maintainer |
| Tags/art | lofty 0.26.0 | MIT OR Apache-2.0 [crates.io] | Read/write many formats |
| Loudness | ebur128 0.1.11 | MIT [crates.io] | ReplayGain 2 / R128 scanning |
| DB/search | rusqlite 0.43 (MIT), tantivy 0.27 (MIT) [crates.io] | | SQLite FTS5 may be enough [bg] |
| File watching | notify 9.0 | CC0-1.0 [crates.io] | |
| OS media controls | souvlaki 0.9.3 | MIT [crates.io] | MPRIS/Windows SMTC/macOS now playing |
| MusicBrainz | musicbrainz_rs 0.15 | MIT [crates.io] | Respect MusicBrainz rate limits/ToS [bg] |
| Fingerprint | rusty_chromaprint 0.3 | MIT [crates.io] | Check AcoustID terms of use before shipping [bg] |
| Lyrics .lrc | lrc 0.2 | MIT [crates.io] | |
| EQ filters | biquad 0.6 | MIT OR Apache-2.0 [crates.io] | |
| Reference player code (permissive) | **Museeks** | MIT [page: GitHub/positioniseverything] | The one mature MIT desktop player I found. Safe to learn from/reuse with attribution. |
| Server/clients (reference only) | Navidrome GPL-3.0 [page], Feishin GPL-3.0 [page], Finamp MPL-2.0 [page], Jellyfin GPL-2.0 [page] | | Read for ideas only; do not copy code (except MPL files under MPL terms) |

### License pitfalls (important)
- **Do not copy code, icons, skins or text from GPL players into MIT code:** Strawberry (GPLv3 [page: LWN]), Clementine (GPL [bg]), Tauon (GPL-3.0 [page: raw LICENSE]), Lollypop (GPLv3 [page: LinuxLinks]), Rhythmbox (GPL [page]), Quod Libet (GPL [bg]), Dopamine (GPL-3.0 per my memory; I did not confirm the file), Navidrome and Feishin (GPL-3.0 [page]), Jellyfin (GPL-2.0 [page]). Linking GPL code makes the combined app GPL.
- **Features and ideas are not copyrightable; code, assets, and distinctive UI art are.** Studying behavior (what a smart playlist can do) is fine. Practical rule for the agent: use docs/user-visible behavior as spec; don't paste or port code; for a GPL project, don't have the agent read its source while implementing a similar feature.
- **Winamp source** is released under the Winamp Collaborative License, which bans public forks [page: TechSpot]. Don't use it. WACUP, MusicBee, foobar2000, MediaMonkey, Plexamp, Swinsian are proprietary/freeware.
- **FFmpeg** is LGPL 2.1+ by default, GPL if built with --enable-gpl [page: ffmpeg.org]. If we ever ship FFmpeg (e.g., for transcoding), use an LGPL build, link dynamically, and ship notices. Safer: avoid it in the MVP (symphonia + a tag lib cover most). Codec patent issues are a separate question I did not research.
- **libVLC** is LGPL (relicensed) [page: videolan.org]; **mpv/libmpv** is GPL by default [page]; **TagLib** LGPL/MPL [page]; **Qt** LGPL (dynamic link) [bg].
- **Name:** I did not search for trademarks for "TuneCraft". Do a quick search before public release.
- Add a THIRD_PARTY_LICENSES file generated from the lockfile (cargo-about / cargo-deny in CI) so dependency licences are checked automatically.
- Cover art/metadata from online services (MusicBrainz, Cover Art Archive, Last.fm, Tidal/Deezer art as Strawberry uses) have their own terms; keep fetchers pluggable and opt-in.

## 5. Effort estimate (AI agent writes most code; Chris reviews)
Assumptions: one agent writing ~90% of code; Chris reviews diffs and tests builds ~5–8 hours/week; agent cannot hear audio or run a Mac/Windows GUI on the Linux box, so Chris's machines (WOOTOO for Windows) are needed for real device/UI testing; unit tests render audio to files for objective checks. Ranges are ±50%; calendar time, part-time review.

| Milestone | What you have | Estimate |
|---|---|---|
| Spike | Gapless + ReplayGain headless proof, big-list prototype, stack decision | 3–5 days |
| **MVP alpha** (Windows-first, runs from source/unsigned installer) | Everything in the MVP list above except polish | **4–6 weeks** |
| **MVP beta** (3 OSes, installers, bug-bash with Chris's real library) | Reliable daily driver for Chris | **8–12 weeks total** |
| v0.5 | Smart-playlist builder polish, organizer/renamer, duplicates, tagging with MusicBrainz, lyrics, scrobbling, EQ/crossfade | +6–8 weeks |
| **v1.0** (public, signed builds, auto-update, docs, accessibility pass) | Competitive with MusicBee/Swinsian for local libraries | **~5–7 months total** |

Biggest schedule risks: (1) audio edge cases across devices/sample rates/Bluetooth/exclusive mode; (2) metadata chaos (compilations, album artist, multi-value tags, ratings in different formats); (3) cross-platform packaging, macOS notarization and Windows signing (costs/requirements not researched today); (4) review bandwidth — agent output outpaces review, so keep PRs small and have the agent write tests and self-review notes; (5) scope creep (device sync, podcasts, streaming).

## 6. Suggested next steps
1. Check what Chris already uses in C:\dev on WOOTOO (not part of this research) to confirm stack fit (Rust vs C#).
2. Run the 3-day audio/list spike.
3. Write a one-page UI spec (wireframes of the 3 main views) before coding; confirm "familiar" layout with Chris.
4. Collect 3–5 real "messy" libraries (Chris's, one with compilations/classical) as test fixtures (small, shareable subset).
5. Repo setup: MIT license, cargo-deny, CI on Windows/macOS/Linux, THIRD_PARTY_LICENSES.
6. Follow-up research: Apple Music/iTunes mainstream-user complaints (r/applemusic), AIMP/Rhythmbox/VLC details, accessibility norms for desktop audio apps, Hydrogenaudio threads, and a trademark check on the name.
