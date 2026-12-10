# Audio formats and database

Policy: use the best libraries available under permissive licenses (MIT, Apache-2.0, BSD, ISC; MPL-2.0 is allowed for unmodified libraries). If a format has no such decoder, TuneCraft does not support it now. Esoteric formats are a late-stage task.

## Supported now (symphonia, MPL-2.0, used unmodified)

MP3, AAC-LC/M4A, ALAC, FLAC, Ogg Vorbis, WAV, AIFF, CAF, MKV/WebM audio.

The playback spike has been run on real MP3, M4A and WAV files. The other formats above are enabled in the symphonia build but not yet tested on real files.

## Next

- **Opus** via libopus (BSD).

## Tags

- **lofty** (MIT/Apache-2.0).

## Not supported now

- **WMA:** there is no permissive decoder.

## Late-stage (esoteric formats)

WavPack, Monkey's Audio, HE-AAC, DSD, and other esoteric formats. Only if a permissive decoder exists or a clean-room implementation is worth the effort.

## Database

SQLite via **rusqlite** (MIT), with FTS5 for search. The files and their tags are the source of truth; the database is a rebuildable index (plus data files cannot hold, such as play counts and smart playlists).
