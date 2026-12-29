# Agent control

TuneCraft can be driven by scripts, a terminal and AI agents. There is one local API inside the app, and two thin layers on top of it:

```
AI agent (Claude Desktop, Cursor, ...)  --MCP over stdio-->  tunecraft mcp  --+
terminal / scripts                      ------------------>  tunecraft ...  --+--HTTP+JSON-->  TuneCraft app (127.0.0.1)
anything that speaks HTTP               ------------------------------------+
```

Everything goes through the same code the UI uses (library, playback, playlists), so an agent can never do something the app cannot.

## Turning it on

Off by default. In the app, click **Agent control** in the toolbar and tick **Allow local control**. That:

- starts an HTTP server on `127.0.0.1` (loopback only, never the network), default port **7766** (changeable),
- creates a random 256-bit **bearer token** the first time, and
- writes the port and token to `api.json` in the app data folder (`%APPDATA%\com.tunecraft.app` on Windows, `~/Library/Application Support/com.tunecraft.app` on macOS, `~/.local/share/com.tunecraft.app` on Linux). On macOS and Linux the file is mode 0600; on Windows the folder belongs to your user profile.

"New token" in the same panel makes a new token; the old one stops working at once. The choice survives restarts.

### Security model

- Only 127.0.0.1 is bound. Other computers cannot connect.
- Every request needs `Authorization: Bearer <token>` (compared in constant time). No token or a wrong one gets 401.
- Requests carrying an `Origin` header (web pages) or a non-loopback `Host` header are refused, which blocks drive-by web pages and DNS rebinding.
- Any program running as you can read `api.json`, so treat the token like a local password. Do not leave the API on if you do not use it.
- Ratings, favorites and custom fields go to TuneCraft's database only. Tag and cover-art writes go through plan → preview → confirm → undo; apply is refused without a plan id and `"confirm": true`.
- Playing on an HDMI / display output is refused unless a request says `"force": true` (see below).

## The tunecraft command

Build it with `cargo build -p tunecraft-cli --release` from the repo root (the program is `target/release/tunecraft`). It finds the app through `api.json`; set `TUNECRAFT_DATA_DIR` (or `--data-dir`) to point at another data folder, or `TUNECRAFT_PORT` + `TUNECRAFT_TOKEN` to skip the file.

```
tunecraft status                          what is playing
tunecraft play "dark side"                play a search (no arguments: resume)
tunecraft play --album "Kind of Blue" --artist "Miles Davis"
tunecraft play --playlist "Road trip"     a playlist by name or id
tunecraft pause | resume | toggle | stop | next | previous
tunecraft seek 1:30 | +10 | -10 | 90
tunecraft volume 40
tunecraft shuffle on | off
tunecraft repeat off | all | one
tunecraft queue | queue add jazz --limit 5 | queue next jazz | queue remove 2 | queue move 2 4 | queue clear
tunecraft replaygain off | track | album [--preamp 1.5]
tunecraft search miles davis --sort genre,-year --limit 10 [--albums]
tunecraft problems [--reason "DRM-protected"] [--limit 200]
tunecraft info current                    all fields of the playing track (or a track id)
tunecraft rate current 4.5                0 to 5 in half steps; "none" clears
tunecraft fav current [--off]
tunecraft custom current 1 "mood: calm"   custom fields 1 to 4
tunecraft library | library add <folder> | library remove <folder> | library scan | scan [folder]
tunecraft playlist list | show <id|name> | create <name> [--query text] | add <id|name> <search>
tunecraft playlist import <file.m3u8>
tunecraft import-itunes <Library.xml> [--apply]
tunecraft playlist create "Best of" --smart @rules.json
tunecraft playlist rules <id|name> @rules.json | rename | delete
tunecraft playlist folders | folder-create <name> [--parent id] | folder-rename <id> <name>
tunecraft playlist folder-delete <id> | folder-move <id> --parent <id> | folder-move <id> --root
tunecraft playlist move <id|name> --folder <id> | move <id|name> --root
(`playlists` is an alias of `playlist`.)
tunecraft devices | devices select "Speakers (Realtek)" [--force]
tunecraft fetch-art                       progress of online cover lookup
tunecraft fetch-art --album "Kind of Blue" --artist "Miles Davis"
tunecraft fetch-art --missing [--retry]   background search for albums with no cover
tunecraft fetch-art --cancel
tunecraft tags plan '{"ids":[1],"changes":{"title":"New"}}'
tunecraft tags apply <planId> --confirm
tunecraft tags undo [batchId]
tunecraft tags history
tunecraft ingest capabilities
tunecraft ingest plan ['{"preset":"zero_touch"}']
tunecraft ingest run ['{"preset":"health_audit","scope":"folder","paths":["/music"]}'] [--wait]
tunecraft ingest status
tunecraft ingest duplicates
tunecraft ingest export --report problems|duplicates --format csv|json
tunecraft ingest organize plan ['{"mode":"rename_in_place"}']
tunecraft ingest organize plans
tunecraft ingest organize show <planId>
tunecraft ingest organize apply <planId> --confirm
tunecraft ingest organize undo <planId>
tunecraft ingest quarantine list
tunecraft ingest quarantine restore <id> --confirm
tunecraft suno status | capabilities | connect <token> | disconnect | sync [--liked]
tunecraft suno list | get <id> | lyrics <id> | hide <id> | unhide <id>
tunecraft suno download-plan '<json>' | download-apply <planId> --confirm | download-undo <planId>
tunecraft media-server status | start | stop | config ['{"friendlyName":"Living Room"}']
tunecraft media-server users | users set <name> <password> | users remove <name>
tunecraft events                          prints playback changes as JSON lines
tunecraft mcp                             the MCP server (below)
```

Add `--json` to any command for the app's raw JSON reply (best for agents with a shell). JSON arguments can be text, `@file.json`, or `-` for stdin; on Windows PowerShell a file is easiest because it mangles quotes.

Exit codes: 0 ok, 1 the app refused or failed, 2 the app cannot be found (not running, or Agent control is off).

## MCP server (for AI agents)

`tunecraft mcp` speaks the Model Context Protocol (MCP) over standard input/output: newline-delimited JSON-RPC 2.0 with `initialize`, `ping`, `tools/list` and `tools/call`. It is written by hand (no SDK), so it adds no dependencies. TuneCraft must be running with Agent control on.

**Claude Desktop** (`claude_desktop_config.json`):

```json
{
  "mcpServers": {
    "tunecraft": { "command": "C:\\path\\to\\tunecraft.exe", "args": ["mcp"] }
  }
}
```

**Cursor** (`~/.cursor/mcp.json` or the project's `.cursor/mcp.json`): the same `mcpServers` block. For another data folder add `"env": { "TUNECRAFT_DATA_DIR": "..." }`.

Tools: `get_status`, `play`, `pause`, `resume`, `stop`, `next`, `previous`, `seek`, `set_volume`, `set_shuffle`, `set_repeat`, `set_replaygain`, `get_queue`, `queue_add`, `queue_play_next`, `queue_remove`, `queue_move`, `queue_clear`, `search_tracks`, `search_albums`, `get_track`, `set_rating`, `set_favorite`, `set_custom_field`, `list_playlists`, `get_playlist_tracks`, `create_playlist`, `update_playlist`, `add_to_playlist`, `delete_playlist`, `list_playlist_folders`, `create_playlist_folder`, `update_playlist_folder`, `delete_playlist_folder`, `move_playlist`, `list_output_devices`, `select_output_device`, `fetch_art`, `list_library`, `add_library_folder`, `remove_library_folder`, `scan_library`, `import_playlist`, `import_itunes`, `plan_tags`, `apply_tags`, `undo_tags`, `tag_history`, `ingest_capabilities`, `ingest_plan`, `ingest_run`, `ingest_status`, `ingest_duplicates`, `ingest_export`, `ingest_plan_organize`, `ingest_list_organize_plans`, `ingest_get_organize_plan`, `ingest_apply_organize`, `ingest_undo_organize`, `ingest_list_quarantine`, `ingest_restore_quarantine`, `ingest_fingerprint_run`, `ingest_fingerprint_status`, `ingest_fingerprint_results`, `ingest_fingerprint_lookup`, `ingest_fingerprint_review_list`, `ingest_fingerprint_review_accept`, `ingest_fingerprint_review_reject`, `ingest_fingerprint_plan`, `ingest_fingerprint_apply`, `ingest_fingerprint_undo`, `ingest_fingerprint_art_plan`, `ingest_fingerprint_art_apply`, `suno_status`, `suno_capabilities`, `suno_connect`, `suno_disconnect`, `suno_sync`, `suno_list`, `suno_get`, `suno_lyrics`, `suno_download_plan`, `suno_download_apply`, `suno_download_undo`, `suno_hide`, `suno_unhide`, `suno_generate` (coming soon, refused), `media_server_status`, `media_server_start`, `media_server_stop`, `media_server_config`, `media_server_users`. Each has a JSON schema and a description (the playlist tools describe the smart-rule format). Track results are trimmed to the useful fields (stars, seconds, counts); pass `"full": true` to `search_tracks` for everything. A failed call comes back with `isError: true` and the reason.

`fetch_art` looks up covers from MusicBrainz and the Cover Art Archive. With no arguments it returns progress. `albumArtist` and `album` fetch that album now. `missing: true` starts the background search for albums that have no cover (`retryNone` searches again where an earlier search found nothing). `cancel: true` stops that search after the current album. It is refused while Online covers is off in the app, and it does not turn that setting on. The same one-request-per-second MusicBrainz limit applies. Images are cached in the app data folder; music files are never written, and local art still wins for display.

## HTTP API

Base `http://127.0.0.1:<port>/v1`, JSON in and out, `Authorization: Bearer <token>`. Errors are `{"error": "..."}` with status 400 (bad request), 401, 403, 404, 409 (nothing playing) or 503 (no audio output).

| Method and path | Body / query | Does |
|---|---|---|
| GET `/status` | | state, position, volume, `shuffle`, `repeat` (`off`, `all`, `one`), `replaygain` (`off`, `track`, `album`), `replaygainPreamp`, current `track` (with rating, counts), `device`, queue size |
| GET `/events` | | server-sent events: `event: status` on track/state/volume/queue changes, a comment ping every 15 s |
| POST `/play` | a track selector (below), `force` | replace the queue and play; empty body resumes |
| POST `/pause` `/resume` `/stop` `/next` `/previous` | | transport (these never open the sound card when idle) |
| POST `/seek` | `{"secs":90}` or `{"delta":-10}` | |
| POST `/volume` | `{"volume":0.4}` (0 to 1) | |
| POST `/shuffle` | `{"on":true}` | permute the not-yet-playing tracks, or restore queue order. Does not open the sound card |
| POST `/repeat` | `{"mode":"off"\|"all"\|"one"}` | `all` replays the current play order; `one` restarts the current track. Does not open the sound card |
| POST `/replaygain` | `{"mode":"off"\|"track"\|"album","preamp":0}` | ReplayGain mode and optional pre-amp in dB. Does not open the sound card |
| GET `/queue` | `offset`, `limit` | queue from the current track |
| POST `/queue` | a track selector | append (starts playing if idle) |
| POST `/queue/next` | a track selector | insert immediately after the current track (play next) |
| POST `/queue/move` | `{"from":0,"to":2}` | reorder (0-based play-order positions) |
| POST `/queue/jump` | `{"position":3}` | start that queue position |
| DELETE `/queue` | | drop everything after the current track |
| DELETE `/queue/{position}` | | remove one item (0-based) |
| GET `/search` | `q`, `sort` (`genre,artist,-year`), `limit` (max 200), `offset` | full-text search: `{total, tracks}` |
| GET `/albums` | `q`, `sort` (artist, album, year, recent), `limit`, `offset` | |
| GET `/tracks/{id\|current}` | | one track |
| POST `/tracks/{id\|current}/rating` | `{"stars":4.5}` or `null` | 0 to 5, half steps |
| POST `/tracks/{id\|current}/favorite` | `{"favorite":true}` | |
| POST `/tracks/{id\|current}/custom/{1-4}` | `{"value":"text"}` or `null` | |
| GET `/playlists`, GET `/playlists/{id}` | | each playlist includes `folderId` (`null` at the root) |
| POST `/playlists` | `{"name", "rules"?, "folderId"?, <selector>?}` | smart if `rules` is given; otherwise a manual playlist, filled from the selector if present |
| PATCH `/playlists/{id}` | `{"name"?, "rules"?, "folderId"?}` | `folderId: null` moves the playlist to the root |
| DELETE `/playlists/{id}` | | |
| GET `/playlist-folders` | | `{folders: [{id, name, parentId, position}]}` |
| POST `/playlist-folders` | `{"name", "parentId"?}` | create a folder; omit `parentId` for the root |
| PATCH `/playlist-folders/{id}` | `{"name"?, "parentId"?}` | rename and/or move; `parentId: null` moves to the root |
| DELETE `/playlist-folders/{id}` | | delete a folder; its playlists and subfolders move to the parent (or the root) |
| GET `/playlists/{id}/tracks` | `limit`, `offset` | |
| POST `/playlists/{id}/tracks` | a track selector | add to a manual playlist |
| DELETE `/playlists/{id}/tracks` | `{"positions":[0,3]}` | |
| GET `/devices` | | outputs, with `isHdmi`, the saved `selected` and the `active` one |
| POST `/devices/select` | `{"name":"Speakers","force":false}` (`null` = system default) | refuses HDMI-like outputs unless `force` |
| GET `/art` | | whether Online covers is on, the job progress, and how many covers are saved, waiting, not found or rejected |
| POST `/art/fetch` | `{"albumArtist","album"}` or `{"missing":true,"retryNone":false}` | look up one album now, or start the background search for albums with no cover |
| POST `/art/cancel` | | stop that search after the album it is on |
| GET `/library` | | configured folders and whether each is online; `folder` is the first one (old single-folder field) |
| POST `/library/folders` | `{"path"}` optional `replace` | add a folder; `replace: true` keeps only that folder |
| DELETE `/library/folders` | `{"path"}` | stop using a folder |
| POST `/library/scan` | optional `{"folder"}` | scan every online folder; a given folder is added first |
| POST `/playlists/import` | `{"path"}` | import an M3U/M3U8 file as a new manual playlist |
| POST `/library/itunes` | `{"path","apply":false}` | preview an Apple Library.xml import; `apply: true` writes ratings, counts and playlists |
| POST `/tags/plan` | `{"ids" or "paths", "changes", "cover"?}` | preview tag/cover edits; omitted fields stay unchanged, `null` clears; returns a plan id and per-track diffs |
| POST `/tags/apply` | `{"planId","confirm":true}` | write a previewed plan; refused unless `confirm` is true |
| POST `/tags/undo` | `{"batchId"?}` | restore the prior tags and covers of a batch (latest applied batch if omitted) |
| GET `/tags/history` | `limit` | recent applied and undone tag-edit batches |
| GET `/ingest/capabilities` | | ingest presets and options (`touches_disk`, `uses_network`, `implemented`) plus runtime flags such as FFmpeg |
| POST `/ingest/plan` | ingest options (`preset`, `scope`, `paths`, …) | dry-run: validates paths, counts files, confirms `touches_disk: false` for read-only passes |
| POST `/ingest/run` | ingest options | start a background ingest / audit job; poll `/ingest/status` |
| GET `/ingest/status` | | running, phase, progress, error, summary |
| GET `/ingest/duplicates` | | bit-for-bit groups (`exact`) and audio-identical groups (`audio`) |
| GET `/ingest/export` | `report=problems\|duplicates`, `format=csv\|json` | report text |
| POST `/ingest/organize/plan` | organize options (`mode`, templates, folders, collision, …) | preview plan; music files are not written |
| GET `/ingest/organize/plans` | `limit` | saved organize plans |
| GET `/ingest/organize/plans/{id}` | | one saved plan |
| POST `/ingest/organize/plans/{id}/apply` | `{"confirm":true}` | apply a previewed plan; refused unless `confirm` is true |
| POST `/ingest/organize/plans/{id}/undo` | | reverse an applied plan |
| GET `/ingest/quarantine` | | files currently in quarantine |
| POST `/ingest/quarantine/{id}/restore` | `{"confirm":true}` | restore one quarantined file |
| POST `/ingest/fingerprint/run` | `{"lookup":false}` | compute fingerprints locally; optional lookup sends fingerprints, not audio |
| GET `/ingest/fingerprint/status` | | fingerprint job progress |
| GET `/ingest/fingerprint/results` | | matches, mismatches, acoustic duplicates, review, art offers |
| POST `/ingest/fingerprint/lookup` | | opt-in AcoustID + MusicBrainz lookup |
| GET `/ingest/fingerprint/review` | | review queue |
| POST `/ingest/fingerprint/review/accept` | `{"id":1}` or `{"threshold":0.9}` | accept review rows |
| POST `/ingest/fingerprint/review/reject` | `{"id":1}` | reject a review row |
| POST `/ingest/fingerprint/plan` | `{"target":"db"}` or `{"target":"tags"}` | preview write-back |
| POST `/ingest/fingerprint/apply` | `{"planId":"…","confirm":true}` | apply write-back |
| POST `/ingest/fingerprint/undo` | `{"planId":"…"}` | undo write-back |
| POST `/ingest/fingerprint/art-upgrade/plan` | `{"path":"…"}` | preview Cover Art Archive upgrade |
| POST `/ingest/fingerprint/art-upgrade/apply` | `{"planId":"…","confirm":true}` | apply art upgrade |
| GET `/media-server/status` | | running, URL, adapters, recent clients; never passwords |
| POST `/media-server/start` `/media-server/stop` | | turn the LAN media server on or off |
| GET `/media-server/config` | | current media server settings |
| POST `/media-server/config` | settings patch | save settings and restart the server if needed |
| GET `/media-server/users` | | Subsonic usernames only |
| POST `/media-server/users` | `{"username","password"}` | create or update a Subsonic user |
| DELETE `/media-server/users/{name}` | | remove a user; at least one must remain |

`/art/fetch` returns 403 while Online covers is off (it does not turn the setting on), 404 when the named album is not in the library, and 409 when a search is already running. One album returns `{outcome, confidence, releaseId, hasLocal, status}` where `outcome` is `applied` (confident match, saved), `review` (likely match, waiting in the app) or `none`. A `missing` request returns immediately with `{started: true}`; poll `GET /art` for progress. MusicBrainz stays at about one request per second. Downloaded images stay in the app data folder. Music files are never written, and an album that already has local art still shows that art (`hasLocal: true`).

PUT is accepted wherever POST sets a value.

**Track selector** (play, queue, playlist add): one of `id`, `ids`, `path` / `paths` (must be in the library), `query` (a search; optional `sort`, `offset`), `album` (`{"albumArtist","album"}`), `playlist` (id) or `source` (the UI's source object); optional `limit`.

**Smart playlist rules**:

```json
{ "matchAny": false,
  "rules": [ {"field": "rating", "op": "ge", "value": 80}, {"field": "favorite", "op": "is", "value": true} ],
  "sorts": [ {"key": "rating", "desc": true} ],
  "limit": 50 }
```

Rating is 0-100 (20 per star) inside rules. Text fields: title, artist, album_artist, album, genre, composer, comment, grouping, codec, path, custom1-4. Numbers: year, track_no, disc_no, bpm, bitrate, sample_rate, bit_depth, channels, size, duration (seconds), rating, play_count, skip_count. Yes/no: favorite. Dates: last_played, date_added, mtime. Ops: is, is_not, contains, not_contains, starts_with, ends_with, is_empty, not_empty, eq, ne, gt, ge, lt, le, in_last_days, not_in_last_days, before, after.

## Not done yet

- OS media controls publish now-playing metadata and answer media keys when the platform session is available; they no-op in headless environments.
- Organize, rename, copy and quarantine use plan → preview → confirm → undo. Files are never permanently deleted. Acoustic fingerprinting is local; AcoustID lookups are opt-in and write only to the database unless a tag write-back is confirmed.
- The event stream is one-way and has no authentication beyond the same bearer token.
- Playback endpoints open the sound card on first use, like the UI.
- Stopping the API while someone is connected to `/events` closes that stream within a second.

## For developers

- Code: `src-tauri/src/api/` (`routes.rs` endpoints, `server.rs` sockets + auth + tests), `cli/` (`client.rs`, `tools.rs` the MCP tool table, `mcp.rs`, `main.rs`).
- Tests run in-process and against a real loopback socket with a temporary database; none of them open a sound card.
- `TUNECRAFT_DATA_DIR` makes the app use another data folder (handy for tests and portable setups).
