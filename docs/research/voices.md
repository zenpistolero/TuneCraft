# TuneCraft — Voices: what users love, hate, and wish existed

_Compiled 2026-12-09. Every claim has a link to a page I opened (or a search-result excerpt of it, noted). Text in quotation marks is copied from the source; everything else is my paraphrase. Reddit mostly timed out on direct fetch, so Reddit items marked (excerpt) come from the search tool's excerpt of the page, not a full read._

## A. What people love

1. **Gapless playback done right** — A reviewer returned to Dopamine specifically because gapless arrived (Oct 2024); an unwanted pause on albums where tracks run together made a player "very easy to give up on". https://www.linuxlinks.com/revisited-dopamine-electron-based-music-player/  Plexamp's reviewer lists gapless, loudness leveling and fades as the small things that matter. https://www.xda-developers.com/winamp-set-the-bar-for-music-players-and-plexamp-is-the-only-one-thats-lived-up-to-it/
2. **Information-dense library views** — An HN user who left Apple Music praises Swinsian: "The information density is so incredibly refreshing after using Apple Music." https://news.ycombinator.com/item?id=45133792  A MediaMonkey user with ~449k files insists on the three-pane column filter and refuses managers without it. https://www.mediamonkey.com/forum/viewtopic.php?t=108800
3. **Smart playlists on arbitrary metadata** — A r/musichoarder user's favourite iTunes feature is the smart playlist with a "comment contains" rule. (excerpt) https://www.reddit.com/r/musichoarder/comments/1qyhyei/discussion_what_are_your_musthave_features_for_a  Strawberry's rule-based playlists (rating, genre, years, days since played) are highlighted in LWN's review. https://lwn.net/Articles/1069368/
4. **Easy, good-looking customization** — One reddit user wants fonts/themes changeable "with little to no skill"; another replied MusicBee does that. (excerpt, same Reddit thread). An HN user switched from foobar2000 to MusicBee because it was easier to get a good-looking player; he likes a "beautiful list with all the album covers". https://news.ycombinator.com/item?id=17141330
5. **MusicBee as the all-rounder** — Reddit threads recommend it for tagging+playback, NAS use and DAC output. (excerpt) https://www.reddit.com/r/musichoarder/comments/1hvlqmt/musicbee_vs_mediamonkey/  Reviewers say it imports iTunes libraries including play counts. https://www.windowsmode.com/top-5-itunes-alternatives-on-windows/
6. **The "my music, my player" feeling** (Winamp nostalgia) — the XDA author says Winamp never tried to sell an algorithm or push podcasts; Plexamp is the modern thing that feels closest. https://www.xda-developers.com/winamp-set-the-bar-for-music-players-and-plexamp-is-the-only-one-thats-lived-up-to-it/
7. **Sonic similarity / radio from your own files** — Plex says analysis lets similarity work for music with no metadata; reviewers like it for rediscovering a stagnant library. https://www.audiosciencereview.com/forum/index.php?threads/plexamp-adds-ai-driven-library-and-playlist-features-for-plex-pass-users.25729/  and the XDA piece above.
8. **ReplayGain / loudness normalisation** — Dopamine reviewer calls it "particularly" welcome when shuffling albums mastered at different levels. https://www.linuxlinks.com/revisited-dopamine-electron-based-music-player/  Swinsian 3 added it as a headline feature. https://swinsian.com/blog/2025/08/19/swinsian-3/
9. **Rename/organize files from tags, device sync with transcoding** — LWN's Strawberry reviewer values both and says it is the one he keeps coming back to for local music. https://lwn.net/Articles/1069368/
10. **Server + great phone apps (Subsonic ecosystem)** — Navidrome is lighter (~50 MB RAM vs 250+ for Jellyfin per this comparison) and has 20+ clients. https://selfhosting.sh/compare/navidrome-vs-jellyfin/
11. **Playback queue that you can turn into a playlist** — the Dopamine reviewer would use "save queue as playlist" most. https://www.linuxlinks.com/revisited-dopamine-electron-based-music-player/
12. **Minimal "just play" mode** — A Reddit commenter describes wanting WinAmp 2.9-style essentials only: find with drill-down, a queue with insert-here/add-to-end for albums and tracks, basic controls, and few settings; another wants any extra features to be hideable. (excerpt) https://www.reddit.com/r/musichoarder/comments/1qyhyei/discussion_what_are_your_musthave_features_for_a

## B. What people hate

1. **Apple Music/iTunes on Windows** — Notebookcheck's piece, drawing on Apple support threads, reports audio cutting out, volume slider unresponsive, failed library sync, memory leaks, crashes, no taskbar playback controls, and no keyboard shortcut to search. It also relays a user list of missing iTunes features: reordering songs in playlists, removing songs without deleting from library, Home Sharing, column browsing. https://www.notebookcheck.net/Apple-Music-for-Windows-Why-its-garbage-listening-experience-has-been-failing-loyal-users-since-2023.1110071.0.html  (Note: this is one outlet's compilation; treat individual bug claims as reported, not verified.)
2. **iTunes split into several apps** — After the split iTunes only handles podcasts and audiobooks on PCs where the new apps are installed. https://www.macrumors.com/2024/02/07/apple-splits-itunes-for-windows/  A top MacRumors commenter calls the split a worse experience than "one robust app" (same URL).
3. **Apple Music desktop UX in general** — HN user: the clients got so bad he gave up; no easy way to cache the whole library to disk; another HN user notes there is no sleep timer in the app. https://news.ycombinator.com/item?id=45133792
4. **foobar2000: powerful but hard to style and learn** — HN: customizing the UI means an obscure C++ SDK or "GDI+ and old JavaScript". https://news.ycombinator.com/item?id=17141330  Reddit: looks like 90s software, the bare core needs extensions, steep learning curve, outdated extensions stay in the repository. (excerpt) https://www.reddit.com/r/musichoarder/comments/1hvlqmt/musicbee_vs_mediamonkey/ The r/musichoarder wiki says foobar is "not very well-optimized for extensive library usage" (and wrongly calls it open source; it is freeware). https://www.reddit.com/r/musichoarder/wiki/index/
5. **MusicBee: Windows-only, closed source, memory at scale** — Windows-only per https://www.itechguides.com/compare/foobar2000-vs-musicbee/ ; closed source per the r/musichoarder wiki, which also reports "frequent crashes" with >1 TB libraries from one user. A getmusicbee forum post describes heavy memory use with large metadata libraries and an out-of-memory workaround. https://getmusicbee.com/forum/index.php?topic=22778.0 (excerpt). One r/musicbee poster gave up after ~3 weeks because music went missing after scans. (excerpt) https://www.reddit.com/r/musicbee/comments/1lkkhdk/done_with_musicbee/ Another reported library backups did not restore. (excerpt) https://www.reddit.com/r/musicbee/comments/1eawf06/tifupsa_library_backups_dont_work/
6. **MediaMonkey's rewrite** — A Reddit commenter says that before MediaMonkey was rewritten "as an overgrown web page" it was "pretty much perfect" (excerpt, must-have thread). Another says it can be laggy on big libraries and "has kind of fallen off" (excerpt, MusicBee-vs-MediaMonkey thread). A MediaMonkey forum thread, "MM 2024 performance is very slow", exists. http://mediamonkey.com/forum/viewtopic.php?t=107354&view=print (title only, I did not open it).
7. **Electron heaviness** — Dopamine showed 473.8 MiB RAM across eight processes for a small collection in LinuxLinks' test. https://www.linuxlinks.com/revisited-dopamine-electron-based-music-player/  An HN user complained that other services' clients are "heaps of Electron". https://news.ycombinator.com/item?id=45133792
8. **Opaque defaults / hidden essentials** — Dopamine ships with gapless **off** while the wizard asks about Discord presence; the reviewer calls that bad design. Same LinuxLinks URL.
9. **Dopamine has no folder browser, so messy tags splinter albums** — same URL.
10. **Slow scans and no background scan** — 29k tracks took >30 min to scan on an external SSD in Strawberry (LWN). Tauon has no background scanning (FAQ: https://tauonmusicbox.rocks/manual/faq/).
11. **Maintainer risk** — Strawberry is kept running by a single maintainer with little documentation (LWN); Clementine's own site long advertised a 2016 release. https://lwn.net/Articles/1069368/
12. **Silent "magic" tag fixes** — the author of the "albums" tool says some tools apply subtle fixes without saying what they fixed. (excerpt) https://www.reddit.com/r/musichoarder/comments/1rwuxt9/albums_an_interactive_tool_to_help_manage_a_music/
13. **Winamp's "open source" isn't** — the Winamp Collaborative License bans public forks. https://www.techspot.com/news/104872-llama-group-releases-winamp-source-code-but-significant.html
14. **Very simple KDE/GNOME players lack basics** — an (undated, probably old) Elisa review could not sort the artist view or fetch art. https://technastic.com/elisa-music-player-kde/ (don't judge today's Elisa from this).

## C. What people wish existed

| Wish | Source |
|---|---|
| "Marvis but for desktop" and a JRiver/Plexamp-like manager that works well on Mac | (excerpt) r/musichoarder must-have thread https://www.reddit.com/r/musichoarder/comments/1qyhyei/discussion_what_are_your_musthave_features_for_a |
| More than one active library | same thread |
| Support for the various rating methods in ID3 and metadata stored in the files, not a local database | same thread |
| Proper folder browsing | same thread |
| Streaming + local together (e.g. Apple Music content in the same app) | same thread |
| Word-synced lyrics (elrc/ttml) | same thread |
| Streaming integration, Last.fm, smart playlists, ReplayGain and DR analysis | same thread |
| Auto-import: watch a folder for new downloads; and an intuitive UI to confirm online matches (about a tagging tool, relevant to our tagging UX) | (excerpt) https://www.reddit.com/r/musichoarder/comments/1nkfpmz/musicarr_a_tool_for_organizing_music/ |
| Playlist management that works with relative paths; syncing playlists to media servers | same Musicarr thread |
| Send a MusicBrainz correction without retyping | LWN comment https://lwn.net/Articles/1069368/ |
| Better caching of streamed music for offline | LWN comment, same URL |
| A modern, easily customizable frontend over foobar-quality engine | https://news.ycombinator.com/item?id=17141330 |
| Incomplete-album detection, a duplicate finder that remembers "this remaster is fine", external-drive resilience, phone web UI, recaps | AudioForge post (excerpt) https://www.reddit.com/r/musichoarder/comments/1y9hlg6/comment/19tfm5c3z60v7/?context=3 |
| Cache the **entire** library on disk (Apple Music), a sleep timer | https://news.ycombinator.com/item?id=45133792 |
| A real (OSI-open) MusicBee: Windows-only/closed source is a limit | https://www.itechguides.com/compare/foobar2000-vs-musicbee/ , r/musichoarder wiki |

## D. Counter-view worth remembering
- Some users do not care about looks: an HN reply says they rarely look at their player at all, and another says tweaking the UI is a form of procrastination. https://news.ycombinator.com/item?id=17141330  Design for "it gets out of the way" first, skins later.
- Not everyone wants a manager: Navidrome/Jellyfin fans want streaming from a server and reuse phone apps; the same selfhosting.sh page notes Jellyfin's music is "good enough for casual listeners".

## E. Honest limits of this research
- I could not open most Reddit threads in full (timeouts), nor Hydrogenaudio. Treat "excerpt" items as pointers to read in full later.
- No Hacker News thread dedicated to "iTunes replacement" was found beyond the two linked; the best HN material is a self-hosting thread and a foobar thread.
- Forum sentiment skews toward power users. Mainstream Apple Music users (the "familiar to anyone" audience) are barely represented here. Recommend a short follow-up pass on r/applemusic and r/mac complaint threads.
