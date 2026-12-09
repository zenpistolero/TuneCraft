# TuneCraft — Feature Catalog (research phase)

_Compiled 2026-12-09 (America/Los_Angeles). Purpose: list what media players offer so we can pick a small, familiar core._

## How to read this
- **Player codes:** iT = iTunes/Apple Music app, MB = MusicBee, FB = foobar2000, WA = Winamp/WACUP, AI = AIMP, MM = MediaMonkey, SB = Strawberry, CL = Clementine, QL = Quod Libet, RB = Rhythmbox, DP = Dopamine, SW = Swinsian, PA = Plexamp, NV = Navidrome (+Subsonic clients), JF = Jellyfin (+Finamp/Feishin), VLC, TA = Tauon, EL = Elisa, LP = Lollypop, MK = Museeks.
- **No mark** = confirmed in a page I opened this session (URL in the Sources list at the bottom, or in voices.md).
- **~** = from my general background knowledge, **not verified this session**. Treat as "probably, check before relying".
- Where a column says "(gap)" nobody I checked does it well.
- Caveat: search and review pages vary in quality. Several are SEO "comparison" sites; I used them for feature lists only, not for opinions.

---

## 1. Library & import
| Feature | Who has it | Notes |
|---|---|---|
| Watch folders / scan on start | SB, QL (watches for external changes), MB~, MM~, DP, SW~, PA/NV/JF (server scan) | SB can be set to rescan at startup or monitor changes; scanning 29k tracks on an external SSD took >30 min for one LWN reviewer. TA has **no** background scanning (rescan manually). |
| Import existing iTunes library incl. play counts & playlists | MB, SW, MM~ | MB: windowsmode; SW: andrewhuey blog (play counts + playlists imported). |
| Multiple libraries | MB (reported to freeze when switching, getmusicbee forum), MM~ | Users ask for it (r/musichoarder must-have thread). |
| Handle removable / offline drives gracefully | QL (hides songs on removable devices), new indie "AudioForge" (waits for remount, no re-index) | Recurrent need; most players re-scan or drop tracks. |
| Folder browser | TA (built for folder libraries), SW 3 (Folders column), QL (by directory), MM~, FB~ | DP has **no** folder browser (LinuxLinks). |
| Hide/show incomplete albums ("9 of 47 tracks") | AudioForge (indie) | Nobody major. |
| CUE sheet support | MM 2024, MB (tag "cue"), FB~ | |
| Very large libraries (100k+) | MM (user with 449k files, with slowness reports), TA (~50k "comfortably" per its FAQ), NV (10k scan 1–2 min per selfhosting.sh) | Perf is the #1 differentiator in forums. |

## 2. Metadata / tagging
| Feature | Who | Notes |
|---|---|---|
| Built-in tag editor (batch) | MB, MM, SB, QL, DP (adds composer/conductor), TA, FB~, SW~ | QL: change many files at once, tag from filename, rename from tags. |
| Auto-tag from MusicBrainz / online | MB, SB (less ergonomic than Picard per LWN), TA (MusicBrainz lookup), QL (plugin), MM (internet tagging per Reddit) | Picard/beets still seen as the tools for serious tagging (r/musichoarder wiki). |
| Classical tags (work, movement, composer, conductor) | SW 3, DP, QL | |
| Custom sort fields (sort artist/album) | SW 3 | |
| Metadata stored in files, not just DB | requested by users | Reddit must-have thread. |
| Audio fingerprint ID | QL (plugin) | |
| Tag health checks (25 checks e.g. trailing spaces) | "albums" (indie, GPL) | Visible, auditable fixes instead of silent "magic". |

## 3. Browsing & search
| Feature | Who | Notes |
|---|---|---|
| iTunes-style column browser (Genre/Artist/Album panes) | MM (List+Column Filter mode), QL (paned browser with any tags), SB (grouping), SW (browser configurable 1–3 columns) | Power users call out iTunes' 3-row browser as a gripe (andrewhuey). |
| Album grid with cover art | MB~, DP, LP, EL, QL, PA | One HN user wants a "beautiful list with all album covers". |
| Letter-jump in artist list | DP | |
| Regex / boolean / structured search | QL, FB~, MB~ | |
| Contextual search over all fields | MM 2024 | |
| Multiple grouping modes (artist/album/year/genre) | SB, DP | |
| Sort / alphabetize reliably | EL had trouble in an (undated) review | Dated: treat as old. |

## 4. Playlists & smart playlists
| Feature | Who | Notes |
|---|---|---|
| Manual playlists, queue, play next | all | iT Windows reportedly can't reorder songs in a playlist view (Notebookcheck). |
| Smart/auto playlists by rules (rating, genre, last played, year) | SB, MB (AlternativeTo list), DP (incl. tempo), iT, MM~, NV, SW~ | A r/musichoarder user's favourite iTunes feature: "comment contains" rule. |
| Playlist folders | DP | |
| Save queue as playlist | DP | |
| Import/export M3U/PLS/XSPF | QL, MM (Linux separators option), NV (M3U auto-import) | |
| Export playlist **with copies of files** | SW 3 | Handy for DAPs. |
| Party mode / auto-DJ | LP | |
| Sonic-similarity radio/mixes | PA (needs Plex Pass server) | Likely the best "discovery" feature among local libraries. |
| Weighted-by-rating shuffle, real shuffle (whole list before repeat) | QL; MM reworked shuffle in 2024 | |

## 5. Playback & audio quality
| Feature | Who | Notes |
|---|---|---|
| **Gapless** | MB, FB, DP (added Oct 2024, **off by default**), PA, MM (sends one stream to remotes), QL~, SB~, VLC~ (historically weak), iT~ | Hardest to get right in web tech; see plan.md. |
| ReplayGain / loudness leveling | QL (rich: track/album auto-select, clipping prevention), DP, SW 3 (also SoundCheck), FB, LP, PA ("loudness leveling"), MB~, SB~ | |
| Crossfade / "Sweet Fades" | DP, PA, MB~ | |
| Equalizer | MB (15-band per windowsmode), DP, SW 3 (20+ presets), SB, QL (plugin), WA, AI~ | |
| DSP chain / VST | FB (VST, Audio Units), MB (DSP effects) | |
| Playback speed / pitch | MM 2024, DP | |
| Per-track volume, custom start/stop time | SW 3 | |
| Sleep timer | AI~, iT has none (HN complaint) | |
| Bit-perfect / exclusive output / hog mode | SB (Linux bit-perfect focus), SW 3 (hog mode, sample-rate matching), PA (WASAPI exclusive), MB (WASAPI, ASIO) | |
| Output device choice | DP, SW, MB, FB~ | |
| Formats | MP3/FLAC/Ogg/Opus/AAC/WMA (QL also MPC, WavPack, MOD, APE); FB extends via components/FFmpeg | |
| Chapters / bookmarks | QL (bookmarks in files), iT (audiobooks/podcasts) | |

## 6. Lyrics & artwork
| Feature | Who | Notes |
|---|---|---|
| Synced (.lrc) lyrics | QL (plugin), DP (lyrics), SB (context view lyrics via APIs), MB (lyrics finder), AudioForge | A user wants elrc/ttml (word-synced) support (Reddit). |
| Auto cover-art fetch | MB, SB (Tidal, Deezer sources), DP, LP, QL (plugin), TA (quick-fetch) | |
| Save art to album folder / embed | SB (option to save to album dir), TA (embed via tag editor) | |
| Artist info/biography | LP, SB dropped it (no good API) | |

## 7. Podcasts, radio, streaming
| Feature | Who |
|---|---|
| Podcasts | MB, QL, WA/WACUP (improved handling in 1.99.57), iT (separate Podcasts app on Windows) ; SB **dropped** (never finished) |
| Internet radio | MB, SB (Radio Paradise, SomaFM, add-by-URL), QL, LP, WACUP (stream artwork, now-playing), iT |
| Subsonic/Navidrome/Jellyfin/Plex client | SB (Subsonic, Tidal, Qobuz, Spotify per its wiki), TA (Jellyfin, Plex, Subsonic), JF/Feishin/Finamp, PA |
| Streaming-service integration | SB, QL (SoundCloud), MB (SoundCloud only), iT (Apple Music) |

## 8. Devices & sync
| Feature | Who | Notes |
|---|---|---|
| Sync to Android / DAP / SD card with transcoding | MM (resize artwork, force resync changed metadata), MB, SB (copy + transcode), LP (MTP) | |
| iPhone/iPad sync | iT/Apple Devices app only; SW supports only older iPods (2017 note) | Closed ecosystem. Not in scope for TuneCraft. |
| Home/Network sharing (UPnP/DLNA) | MM (UPnP server), MB (plugin), FB (UPnP) | |

## 9. Remote / mobile
| Feature | Who |
|---|---|
| Server + many phone apps | NV (20+ Subsonic clients), JF (Finamp), PA |
| Phone web UI served by desktop player | AudioForge (indie) |
| MPRIS/DBus/CLI/MQTT control | QL |
| Network remote | Clementine (dropped from SB — no maintainers for an Android app) |

## 10. Scrobbling & stats
| Feature | Who |
|---|---|
| Last.fm | MB (integrated), DP, SB (also Libre.fm, ListenBrainz), QL (plugin), LP, MM (via UPnP server) |
| ListenBrainz | DP, SB |
| Play counts, ratings (incl. ID3 ratings) | MM, MB, QL, SW, iT; users ask for broad ID3-rating support |
| Listening recap / streaks | AudioForge (indie) |

## 11. Plugins / skins / customization
| Feature | Who | Notes |
|---|---|---|
| Component/plugin ecosystem | FB (components), QL (80+ Python plugins), WA/WACUP (Winamp plugins), MB (plugins), MM (add-ons) | MB can run Winamp plugins per AlternativeTo tags. |
| Skins | WA/WACUP, MB, AI~ | FB UI customization needs obscure SDK/GDI+ hacking per one HN user (2018). |
| Light/dark mode, themes | SW 3, QL, DP, MB | "Change fonts/theme with little skill" is a user wish. |
| Discord Rich Presence | DP | |

## 12. Accessibility, keyboard, mini-player
| Feature | Who | Notes |
|---|---|---|
| Global media keys | QL, SB (global shortcuts X11+Windows), most | |
| Search shortcut, standard Windows conventions | iT Windows reportedly lacks proper keyboard shortcuts for search (Notebookcheck) | Easy win. |
| Taskbar controls / system media integration | PA (new Tauri desktop: native window, Windows media integration), iT Windows lacks taskbar controls | |
| Large-text option | SW | |
| Mini-player / tray control | QL (tray), WA~, MB~, iT~ | Verify per player before copying. |
| Screen reader support | **Not found in anything I read** (gap — research further) | |
| HiDPI | EL, LP | |

## 13. Maintenance: duplicates, organizing, renaming
| Feature | Who |
|---|---|
| Duplicate finder | MM (advanced), SB, QL (plugin; also near-duplicates), AudioForge (with "ignore this version" memory) |
| Auto-organize / rename files by pattern | SB (on import too), MM (rules), QL, TA no (does not organize) |
| Backup/restore of settings and add-ons | MM 2024; MusicBee backups reported not working for one user |
| Transcoding | SB, FB, MM~ |
| CD ripping | MB, FB, WA~, iT~, MM~ ; SB removed it deliberately |
| ReplayGain scan | QL (batch), FB~, MB~ |

## 14. What only the "server" players do
Plexamp: sonic analysis, sonic radio, AI playlist assistant (Sonic Sage) – needs Plex Pass + server. Navidrome: lightweight multi-user server (~50 MB RAM per selfhosting.sh), Subsonic API. Neither is a desktop library manager, but they set expectations for mobile access.

---

## Sources used in this file
- https://lwn.net/Articles/1069368/ (Strawberry review, Apr 2026)
- https://wiki.strawberrymusicplayer.org/index.php?title=Differences_from_Clementine&oldid=207
- https://quodlibet.readthedocs.io/en/latest/features.html
- https://www.linuxlinks.com/revisited-dopamine-electron-based-music-player/
- https://windowsforum.com/windows-news.4/dopamine-3-0-cross-platform-music-manager-with-gapless-playback.388447/
- https://www.mediamonkey.com/wiki/WebHelp:What%27s_New
- https://www.windowsmode.com/top-5-itunes-alternatives-on-windows/
- https://www.itechguides.com/compare/foobar2000-vs-musicbee/
- https://alternativeto.net/software/musicbee/about/
- https://swinsian.com/blog/2025/08/19/swinsian-3/
- https://blog.andrewhuey.com/2017/09/itunes-vs-swinsian/
- https://www.xda-developers.com/winamp-set-the-bar-for-music-players-and-plexamp-is-the-only-one-thats-lived-up-to-it/
- https://support.plex.tv/articles/sonic-analysis-music/ and https://www.audiosciencereview.com/forum/index.php?threads/plexamp-adds-ai-driven-library-and-playlist-features-for-plex-pass-users.25729/
- https://selfhosting.sh/compare/navidrome-vs-jellyfin/
- https://tauonmusicbox.rocks/manual/faq/
- https://www.linuxlinks.com/lollypop/
- https://www.neowin.net/software/wacup-1995725452-preview/
- https://technastic.com/elisa-music-player-kde/ (undated, likely old)
- https://www.notebookcheck.net/Apple-Music-for-Windows-Why-its-garbage-listening-experience-has-been-failing-loyal-users-since-2023.1110071.0.html
- https://www.macrumors.com/2024/02/07/apple-splits-itunes-for-windows/
- https://www.reddit.com/r/musichoarder/comments/1qyhyei/discussion_what_are_your_musthave_features_for_a
- https://www.reddit.com/r/musichoarder/wiki/index/
- https://www.reddit.com/r/musichoarder/comments/1y9hlg6/comment/19tfm5c3z60v7/?context=3 (AudioForge post)
- https://www.reddit.com/r/musichoarder/comments/1rwuxt9/albums_an_interactive_tool_to_help_manage_a_music/
- https://news.ycombinator.com/item?id=45133792 , https://news.ycombinator.com/item?id=17141330

## Known research gaps
AIMP, Rhythmbox, VLC library behaviour, Museeks internals, and iTunes' own feature list were not opened in detail (fetches failed or I ran out of time-box); those rows rely on background knowledge (~) or are omitted. Reddit pages for r/foobar2000 and r/MusicBee mostly timed out; I relied on search-result excerpts of them.
