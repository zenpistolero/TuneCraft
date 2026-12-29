//! The agent tools: one table used by the MCP server. Each tool maps to one API call.

use serde_json::{Map, Value, json};

use crate::client::{Api, enc};

const SELECTOR: &str = "Which tracks: give ONE of query (library search text), id, ids, path, paths, album (an object {albumArtist, album} from search_albums), playlist (a playlist id), or source (advanced). Optional: sort (for query: comma list, '-' for descending, e.g. 'genre,artist,-year'), limit, offset.";

const RULES: &str = "Smart playlist rules: {\"matchAny\": false, \"rules\": [{\"field\": ..., \"op\": ..., \"value\": ...}], \"sorts\": [{\"key\": \"rating\", \"desc\": true}], \"limit\": 50}. Text fields: title, artist, album_artist, album, genre, composer, comment, grouping, codec, path, custom1-custom4. Number fields: year, track_no, disc_no, bpm, bitrate, sample_rate, bit_depth, channels, size, duration (seconds), rating (0-100, 20 per star), play_count, skip_count. Yes/no field: favorite. Date fields: last_played, date_added, mtime. Ops: is, is_not, contains, not_contains, starts_with, ends_with, is_empty, not_empty, eq, ne, gt, ge, lt, le, in_last_days, not_in_last_days, before, after.";

fn obj(props: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": props, "required": required, "additionalProperties": false })
}

fn selector_props() -> Value {
    json!({
        "query": {"type": "string", "description": "Library search text (words match title, artist, album, genre and more; each word is a prefix match)"},
        "id": {"type": "integer"},
        "ids": {"type": "array", "items": {"type": "integer"}},
        "path": {"type": "string"},
        "paths": {"type": "array", "items": {"type": "string"}},
        "album": {"type": "object", "properties": {"albumArtist": {"type": "string"}, "album": {"type": "string"}}, "required": ["albumArtist", "album"]},
        "playlist": {"type": "integer", "description": "Playlist id"},
        "sort": {"type": "string", "description": "With query: 'genre,artist,-year'"},
        "limit": {"type": "integer"},
        "offset": {"type": "integer"},
    })
}

fn tool(name: &str, description: &str, schema: Value) -> Value {
    json!({ "name": name, "description": description, "inputSchema": schema })
}

/// The tools/list answer.
pub fn definitions() -> Vec<Value> {
    let track = json!({"type": ["string", "integer"], "description": "A track id, or \"current\" for the playing track"});
    let sel = |extra: &str| format!("{SELECTOR}{extra}");
    let mut with_force = selector_props();
    with_force["force"] = json!({"type": "boolean", "description": "Allow an HDMI/display output (normally refused)"});
    vec![
        tool(
            "get_status",
            "What is playing now: state, position, volume, shuffle, repeat, the current track with its rating and play counts, the output device, and the queue size.",
            obj(json!({}), &[]),
        ),
        tool(
            "play",
            &sel(
                " With no arguments it resumes paused playback. Otherwise it replaces the queue with the matching tracks and starts the first.",
            ),
            obj(with_force, &[]),
        ),
        tool("pause", "Pause playback.", obj(json!({}), &[])),
        tool("resume", "Resume paused playback.", obj(json!({}), &[])),
        tool(
            "stop",
            "Stop playback and empty the queue.",
            obj(json!({}), &[]),
        ),
        tool(
            "next",
            "Skip to the next track in the queue.",
            obj(json!({}), &[]),
        ),
        tool(
            "previous",
            "Go to the start of the current track, or to the previous track if it just started.",
            obj(json!({}), &[]),
        ),
        tool(
            "seek",
            "Move within the current track. Give secs (absolute) or delta (relative, can be negative).",
            obj(
                json!({"secs": {"type": "number"}, "delta": {"type": "number"}}),
                &[],
            ),
        ),
        tool(
            "set_volume",
            "Set the volume from 0.0 (silent) to 1.0 (full).",
            obj(
                json!({"volume": {"type": "number", "minimum": 0, "maximum": 1}}),
                &["volume"],
            ),
        ),
        tool(
            "set_shuffle",
            "Turn shuffle on or off. Shuffle plays the queue in a permuted order, each track once per pass. It does not open the sound card.",
            obj(json!({"on": {"type": "boolean"}}), &["on"]),
        ),
        tool(
            "set_repeat",
            "Set repeat: off, all (replay the queue) or one (restart the current track). It does not open the sound card.",
            obj(
                json!({"mode": {"type": "string", "enum": ["off", "all", "one"]}}),
                &["mode"],
            ),
        ),
        tool(
            "get_queue",
            "List the play queue starting at the current track.",
            obj(
                json!({"offset": {"type": "integer"}, "limit": {"type": "integer"}}),
                &[],
            ),
        ),
        tool(
            "queue_add",
            &sel(" Adds the tracks to the end of the queue (starts playing if idle)."),
            obj(selector_props(), &[]),
        ),
        tool(
            "queue_clear",
            "Remove every queued track after the current one.",
            obj(json!({}), &[]),
        ),
        tool(
            "queue_play_next",
            &sel(" Inserts the tracks immediately after the current one (starts playing if idle)."),
            obj(selector_props(), &[]),
        ),
        tool(
            "queue_remove",
            "Remove the track at this queue position (0-based, as returned by get_queue).",
            obj(json!({"position": {"type": "integer"}}), &["position"]),
        ),
        tool(
            "queue_move",
            "Move a queued track from one position to another (0-based).",
            obj(
                json!({"from": {"type": "integer"}, "to": {"type": "integer"}}),
                &["from", "to"],
            ),
        ),
        tool(
            "set_replaygain",
            "Set ReplayGain: off, track or album, and optional preamp in dB.",
            obj(
                json!({
                    "mode": {"type": "string", "enum": ["off", "track", "album"]},
                    "preamp": {"type": "number"}
                }),
                &["mode"],
            ),
        ),
        tool(
            "list_problems",
            "Files the last scan skipped or only partly read. Each row has a path and a reason: unreadable or corrupt, unsupported format, wrong extension, DRM-protected, or tags salvaged or partial. Music files are never modified.",
            obj(
                json!({
                    "reason": {"type": "string", "description": "Only rows whose reason contains this phrase"},
                    "limit": {"type": "integer", "description": "Default 200, max 5000"},
                    "offset": {"type": "integer"},
                }),
                &[],
            ),
        ),
        tool(
            "search_tracks",
            "Search the library. Returns total and a page of tracks (id, title, artist, album, year, genre, stars, favorite, playCount...).",
            obj(
                json!({
            "query": {"type": "string", "description": "Search text; empty lists everything"},
            "sort": {"type": "string", "description": "Comma list of columns, '-' prefix for descending, e.g. 'genre,artist,-year'. Columns: title, artist, album, album_artist, genre, year, rating, play_count, last_played, date_added, bpm, duration..."},
            "limit": {"type": "integer", "description": "Default 25, max 200"}, "offset": {"type": "integer"},
            "full": {"type": "boolean", "description": "Return every field of each track"}}),
                &[],
            ),
        ),
        tool(
            "search_albums",
            "Search albums. Returns albumArtist and album names to use with play, queue_add and playlists.",
            obj(
                json!({
            "query": {"type": "string"}, "sort": {"type": "string", "description": "artist (default), album, year or recent"}, "limit": {"type": "integer"}, "offset": {"type": "integer"}}),
                &[],
            ),
        ),
        tool(
            "get_track",
            "One track with all its fields.",
            obj(json!({"track": track}), &["track"]),
        ),
        tool(
            "set_rating",
            "Set a track's star rating (0 to 5 in half steps), or null to clear. Stored in TuneCraft's database; music files are never changed.",
            obj(
                json!({"track": track, "stars": {"type": ["number", "null"], "minimum": 0, "maximum": 5}}),
                &["track", "stars"],
            ),
        ),
        tool(
            "set_favorite",
            "Mark or unmark a track as a favorite.",
            obj(
                json!({"track": track, "favorite": {"type": "boolean"}}),
                &["track", "favorite"],
            ),
        ),
        tool(
            "set_custom_field",
            "Set one of the four free-form custom fields (custom1 to custom4) on a track; null clears it.",
            obj(
                json!({"track": track, "slot": {"type": "integer", "minimum": 1, "maximum": 4}, "value": {"type": ["string", "null"]}}),
                &["track", "slot", "value"],
            ),
        ),
        tool(
            "list_playlists",
            "List playlists (manual and smart) with track counts and smart rules.",
            obj(json!({}), &[]),
        ),
        tool(
            "get_playlist_tracks",
            "The tracks of a playlist, in order.",
            obj(
                json!({"id": {"type": "integer"}, "limit": {"type": "integer"}, "offset": {"type": "integer"}}),
                &["id"],
            ),
        ),
        tool(
            "create_playlist",
            &format!(
                "Create a playlist. With rules it is a smart playlist that updates itself. Without rules it is a manual playlist, optionally filled from a track selector (query, ids, album, ...). {RULES}"
            ),
            obj(
                {
                    let mut p = selector_props();
                    p["name"] = json!({"type": "string"});
                    p["rules"] = json!({"type": "object", "description": "Smart playlist rules"});
                    p
                },
                &["name"],
            ),
        ),
        tool(
            "update_playlist",
            &format!("Rename a playlist and/or replace a smart playlist's rules. {RULES}"),
            obj(
                json!({"id": {"type": "integer"}, "name": {"type": "string"}, "rules": {"type": "object"}}),
                &["id"],
            ),
        ),
        tool(
            "add_to_playlist",
            &sel(" Adds the tracks to a manual playlist."),
            obj(
                {
                    let mut p = selector_props();
                    p["id"] = json!({"type": "integer", "description": "Playlist id (the 'id' key here is the playlist)"});
                    p.as_object_mut().map(|o| o.remove("playlist"));
                    p
                },
                &["id"],
            ),
        ),
        tool(
            "delete_playlist",
            "Delete a playlist (the tracks stay in the library).",
            obj(json!({"id": {"type": "integer"}}), &["id"]),
        ),
        tool(
            "list_playlist_folders",
            "List playlist folders (id, name, parentId, position).",
            obj(json!({}), &[]),
        ),
        tool(
            "create_playlist_folder",
            "Create a playlist folder. parentId nests it under another folder; omit parentId for the root.",
            obj(
                json!({"name": {"type": "string"}, "parentId": {"type": ["integer", "null"]}}),
                &["name"],
            ),
        ),
        tool(
            "update_playlist_folder",
            "Rename a playlist folder and/or move it (parentId, or null for the root).",
            obj(
                json!({
                    "id": {"type": "integer"},
                    "name": {"type": "string"},
                    "parentId": {"type": ["integer", "null"]}
                }),
                &["id"],
            ),
        ),
        tool(
            "delete_playlist_folder",
            "Delete a playlist folder. Its playlists and subfolders move to the folder's parent (or the root); no playlists are deleted.",
            obj(json!({"id": {"type": "integer"}}), &["id"]),
        ),
        tool(
            "move_playlist",
            "Move a playlist into a folder, or to the root when folderId is null.",
            obj(
                json!({"id": {"type": "integer"}, "folderId": {"type": ["integer", "null"]}}),
                &["id", "folderId"],
            ),
        ),
        tool(
            "list_output_devices",
            "List audio outputs, which one is selected and which one is playing. HDMI/display outputs are flagged.",
            obj(json!({}), &[]),
        ),
        tool(
            "select_output_device",
            "Choose the audio output by exact name (null = system default). HDMI/display outputs are refused unless force is true. Playback stops.",
            obj(
                json!({"name": {"type": ["string", "null"]}, "force": {"type": "boolean"}}),
                &["name"],
            ),
        ),
        tool(
            "list_library",
            "Configured library folders and whether each is online. An offline folder is skipped during scan and its tracks are kept.",
            obj(json!({}), &[]),
        ),
        tool(
            "add_library_folder",
            "Add a music folder to the library. Existing folders stay. Pass replace: true to keep only this folder (the old single-folder behaviour).",
            obj(
                json!({
                    "path": {"type": "string"},
                    "replace": {"type": "boolean", "description": "If true, drop other folders first"}
                }),
                &["path"],
            ),
        ),
        tool(
            "remove_library_folder",
            "Stop using a music folder. Tracks under it leave the index; ratings and counts are kept as missing-file history.",
            obj(json!({"path": {"type": "string"}}), &["path"]),
        ),
        tool(
            "scan_library",
            "Scan every online library folder. Offline folders are skipped and their tracks are not marked missing. Optional folder is added first.",
            obj(json!({"folder": {"type": "string"}}), &[]),
        ),
        tool(
            "import_playlist",
            "Import an M3U or M3U8 file as a new manual playlist. Returns matched and unmatched counts. Music files are never written.",
            obj(
                json!({"path": {"type": "string", "description": "Path to the .m3u or .m3u8 file"}}),
                &["path"],
            ),
        ),
        tool(
            "import_itunes",
            "Preview or apply an Apple Music / iTunes Library.xml import (ratings, play counts, skip counts, user playlists). apply: false (the default) only returns the preview. Music files are never written.",
            obj(
                json!({
                    "path": {"type": "string"},
                    "apply": {"type": "boolean", "description": "true to write the previewed changes to the database"}
                }),
                &["path"],
            ),
        ),
        tool(
            "plan_tags",
            "Preview tag and cover-art edits. Nothing is written. Give ids or paths, plus changes (omit a field to leave it unchanged; null clears it) and optional cover {path} or {remove:true}. Returns a plan id and a per-track before/after diff. Apply only with apply_tags and confirm:true.",
            obj(
                json!({
                    "ids": {"type": "array", "items": {"type": "integer"}},
                    "paths": {"type": "array", "items": {"type": "string"}},
                    "changes": {"type": "object", "description": "title, artist, albumArtist, album, year, trackNumber, discNumber, genre, comment. Omit to leave unchanged; null clears."},
                    "cover": {"type": "object", "properties": {"path": {"type": "string"}, "remove": {"type": "boolean"}}},
                }),
                &[],
            ),
        ),
        tool(
            "apply_tags",
            "Write a previously previewed tag plan. Requires planId from plan_tags and confirm:true. Refuses otherwise. Journals prior tags and covers so undo_tags can reverse the batch.",
            obj(
                json!({
                    "planId": {"type": "string"},
                    "confirm": {"type": "boolean", "description": "Must be true to write files"},
                }),
                &["planId", "confirm"],
            ),
        ),
        tool(
            "undo_tags",
            "Undo an applied tag-edit batch, restoring prior tags and embedded covers and re-syncing the database. Omit batchId to undo the latest applied batch.",
            obj(json!({"batchId": {"type": "string"}}), &[]),
        ),
        tool(
            "tag_history",
            "Recent tag-edit batches (applied or undone), newest first.",
            obj(json!({"limit": {"type": "integer"}}), &[]),
        ),
        tool(
            "ingest_capabilities",
            "List ingest presets and options: id, label, kind, default, description, whether each touches disk or uses the network, and whether it is implemented. Zero-touch catalog is the default.",
            obj(json!({}), &[]),
        ),
        tool(
            "ingest_plan",
            "Dry-run an ingest profile. Validates paths, counts files, and confirms touches_disk is false for read-only passes. Pass the same fields as ingest_run (preset, scope, paths, integrity_depth, ...).",
            json!({ "type": "object", "properties": {
                    "preset": {"type": "string"},
                    "scope": {"type": "string"},
                    "paths": {"type": "array", "items": {"type": "string"}},
                    "integrity_depth": {"type": "string"},
                    "file_hash": {"type": "boolean"},
                    "audio_hash": {"type": "boolean"},
                    "online_art": {"type": "boolean"}
                }, "additionalProperties": true }),
        ),
        tool(
            "ingest_run",
            "Start a read-only ingest or forensic audit job. Poll ingest_status until running is false. Music files are not written.",
            json!({ "type": "object", "properties": {
                    "preset": {"type": "string"},
                    "scope": {"type": "string"},
                    "paths": {"type": "array", "items": {"type": "string"}},
                    "integrity_depth": {"type": "string"},
                    "file_hash": {"type": "boolean"},
                    "audio_hash": {"type": "boolean"},
                    "online_art": {"type": "boolean"}
                }, "additionalProperties": true }),
        ),
        tool(
            "ingest_status",
            "Progress of the running or last ingest job, including the summary when it has finished.",
            obj(json!({}), &[]),
        ),
        tool(
            "ingest_duplicates",
            "List bit-for-bit duplicate groups (same file hash) and audio-identical groups (same audio hash).",
            obj(json!({}), &[]),
        ),
        tool(
            "ingest_export",
            "Export scan problems or duplicates as CSV or JSON text.",
            obj(
                json!({
                    "report": {"type": "string", "enum": ["problems", "duplicates"]},
                    "format": {"type": "string", "enum": ["csv", "json"]}
                }),
                &[],
            ),
        ),
        tool(
            "ingest_plan_organize",
            "Preview an organize, rename, copy or quarantine plan. Does not write music files. Modes: leave_in_place, rename_in_place, move_into_template, copy_to_managed_folder, quarantine. Apply needs the returned plan id and confirm:true.",
            json!({ "type": "object", "properties": {
                    "mode": {"type": "string"},
                    "paths": {"type": "array", "items": {"type": "string"}},
                    "ids": {"type": "array", "items": {"type": "integer"}},
                    "targetRoot": {"type": "string"},
                    "quarantineRoot": {"type": "string"},
                    "folderTemplate": {"type": "string"},
                    "filenameTemplate": {"type": "string"},
                    "collision": {"type": "string"},
                    "preserveSidecars": {"type": "boolean"},
                    "backupJournal": {"type": "boolean"},
                    "cleanupEmptyDirs": {"type": "boolean"},
                    "quarantineDuplicates": {"type": "boolean"},
                    "quarantineUnplayable": {"type": "boolean"}
                }, "additionalProperties": true }),
        ),
        tool(
            "ingest_list_organize_plans",
            "List saved organize plans, newest first.",
            obj(json!({"limit": {"type": "integer"}}), &[]),
        ),
        tool(
            "ingest_get_organize_plan",
            "Show one saved organize plan, including the before/after operations.",
            obj(json!({"planId": {"type": "string"}}), &["planId"]),
        ),
        tool(
            "ingest_apply_organize",
            "Apply a previewed organize plan. Requires planId and confirm:true. Journals every disk operation so ingest_undo_organize can reverse it. Never overwrites or permanently deletes a user file.",
            obj(
                json!({
                    "planId": {"type": "string"},
                    "confirm": {"type": "boolean", "description": "Must be true to write files"}
                }),
                &["planId", "confirm"],
            ),
        ),
        tool(
            "ingest_undo_organize",
            "Undo an applied organize plan: restore moved, renamed and quarantined files and database paths. Copied files are removed only when unchanged.",
            obj(json!({"planId": {"type": "string"}}), &["planId"]),
        ),
        tool(
            "ingest_list_quarantine",
            "List files currently in quarantine, with original path and reason.",
            obj(json!({}), &[]),
        ),
        tool(
            "ingest_fingerprint_run",
            "Compute Chromaprint-compatible fingerprints for local tracks. Optional lookup:true sends fingerprints (not audio) to AcoustID. Music files are not written.",
            obj(
                json!({"lookup": {"type": "boolean"}, "threshold": {"type": "number"}}),
                &[],
            ),
        ),
        tool(
            "ingest_fingerprint_status",
            "Progress of the fingerprint or lookup job.",
            obj(json!({}), &[]),
        ),
        tool(
            "ingest_fingerprint_results",
            "Stored fingerprints, AcoustID matches, mismatches, acoustic duplicate groups, review queue and art offers.",
            obj(json!({}), &[]),
        ),
        tool(
            "ingest_fingerprint_lookup",
            "Opt-in AcoustID and MusicBrainz lookup of stored fingerprints. Needs the user's AcoustID key. Cached; rate-limited.",
            obj(json!({"threshold": {"type": "number"}}), &[]),
        ),
        tool(
            "ingest_fingerprint_review_list",
            "List proposed metadata changes waiting for review.",
            obj(json!({}), &[]),
        ),
        tool(
            "ingest_fingerprint_review_accept",
            "Accept one review row by id, or every pending row at or above threshold.",
            obj(
                json!({"id": {"type": "integer"}, "ids": {"type": "array", "items": {"type": "integer"}}, "threshold": {"type": "number"}}),
                &[],
            ),
        ),
        tool(
            "ingest_fingerprint_review_reject",
            "Reject one review row by id.",
            obj(json!({"id": {"type": "integer"}}), &["id"]),
        ),
        tool(
            "ingest_fingerprint_plan",
            "Preview a write-back from accepted review rows. target is db (catalog only) or tags (file write plan).",
            obj(
                json!({"target": {"type": "string"}, "paths": {"type": "array", "items": {"type": "string"}}}),
                &[],
            ),
        ),
        tool(
            "ingest_fingerprint_apply",
            "Apply a fingerprint write-back plan. Tag writes need confirm:true and can be undone.",
            obj(
                json!({"planId": {"type": "string"}, "confirm": {"type": "boolean"}}),
                &["planId"],
            ),
        ),
        tool(
            "ingest_fingerprint_undo",
            "Undo an applied fingerprint write-back.",
            obj(json!({"planId": {"type": "string"}}), &["planId"]),
        ),
        tool(
            "ingest_fingerprint_art_plan",
            "Preview replacing low-resolution art with a Cover Art Archive front cover. Does not write until apply.",
            obj(json!({"path": {"type": "string"}}), &["path"]),
        ),
        tool(
            "ingest_fingerprint_art_apply",
            "Apply a previewed art upgrade. Requires planId and confirm:true. Undo uses the tag-edit journal.",
            obj(
                json!({"planId": {"type": "string"}, "confirm": {"type": "boolean"}}),
                &["planId", "confirm"],
            ),
        ),
        tool(
            "ingest_restore_quarantine",
            "Restore one quarantined file to its original path. Requires id and confirm:true. Never permanently deletes.",
            obj(
                json!({
                    "id": {"type": "integer"},
                    "confirm": {"type": "boolean"}
                }),
                &["id", "confirm"],
            ),
        ),
        tool(
            "suno_status",
            "Suno connection, clip count and sync progress. Never returns credentials.",
            obj(json!({}), &[]),
        ),
        tool(
            "suno_capabilities",
            "Lists Suno read/download actions. Generate, cover, extend, stems and mashup are coming soon and refused.",
            obj(json!({}), &[]),
        ),
        tool(
            "suno_connect",
            "Connect Suno with a user-supplied API key or suno.com token. The token is stored locally and never logged.",
            obj(
                json!({
                    "token": {"type": "string"},
                    "kind": {"type": "string", "description": "api_key or oauth"}
                }),
                &["token"],
            ),
        ),
        tool(
            "suno_disconnect",
            "Forget the stored Suno credentials. Does not delete songs on suno.com or in the TuneCraft library.",
            obj(json!({}), &[]),
        ),
        tool(
            "suno_sync",
            "Import or refresh the Suno library. Writes only the TuneCraft database and art cache, never the music folder.",
            obj(json!({"includeLiked": {"type": "boolean"}}), &[]),
        ),
        tool(
            "suno_list",
            "List Suno clips stored in the TuneCraft library.",
            obj(
                json!({"limit": {"type": "integer"}, "offset": {"type": "integer"}}),
                &[],
            ),
        ),
        tool(
            "suno_get",
            "Get one Suno clip's metadata, lineage and memberships.",
            obj(json!({"id": {"type": "string"}}), &["id"]),
        ),
        tool(
            "suno_lyrics",
            "Plain lyrics and cached word alignment for a Suno clip.",
            obj(json!({"id": {"type": "string"}}), &["id"]),
        ),
        tool(
            "suno_download_plan",
            "Preview downloading Suno clips into a folder. Does not write files.",
            obj(
                json!({
                    "ids": {"type": "array", "items": {"type": "string"}},
                    "format": {"type": "string"},
                    "folder": {"type": "string"}
                }),
                &["ids", "folder"],
            ),
        ),
        tool(
            "suno_download_apply",
            "Apply a previewed Suno download. Requires planId and confirm:true. May spend a download credit only with confirmCredit:true.",
            obj(
                json!({
                    "planId": {"type": "string"},
                    "confirm": {"type": "boolean"},
                    "confirmCredit": {"type": "boolean"}
                }),
                &["planId", "confirm"],
            ),
        ),
        tool(
            "suno_download_undo",
            "Undo an applied Suno download: delete the files that plan created.",
            obj(json!({"planId": {"type": "string"}}), &["planId"]),
        ),
        tool(
            "suno_hide",
            "Hide a track in TuneCraft only. Does not change suno.com. Rating is left alone.",
            obj(
                json!({"id": {"type": "string"}, "path": {"type": "string"}}),
                &[],
            ),
        ),
        tool(
            "suno_unhide",
            "Unhide a track in TuneCraft.",
            obj(
                json!({"id": {"type": "string"}, "path": {"type": "string"}}),
                &[],
            ),
        ),
        tool(
            "suno_generate",
            "Coming soon. Spends Suno credits and is refused in this milestone.",
            obj(json!({}), &[]),
        ),
        tool(
            "media_server_status",
            "LAN media server status: running, URL, adapters, recent clients. Never returns passwords or Suno credentials.",
            obj(json!({}), &[]),
        ),
        tool(
            "media_server_start",
            "Turn the LAN media server on. Off by default. LAN-only unless the user enabled allow-outside.",
            obj(json!({}), &[]),
        ),
        tool(
            "media_server_stop",
            "Turn the LAN media server off.",
            obj(json!({}), &[]),
        ),
        tool(
            "media_server_config",
            "Read media server settings, or apply a patch (enabled, dlna, subsonic, friendlyName, port, interface, includeHidden, includeSuno, allowOutside).",
            obj(
                json!({
                    "enabled": {"type": "boolean"},
                    "dlna": {"type": "boolean"},
                    "subsonic": {"type": "boolean"},
                    "friendlyName": {"type": "string"},
                    "port": {"type": "integer"},
                    "interface": {"type": "string"},
                    "includeHidden": {"type": "boolean"},
                    "includeSuno": {"type": "boolean"},
                    "allowOutside": {"type": "boolean"}
                }),
                &[],
            ),
        ),
        tool(
            "media_server_users",
            "List Subsonic users, or set/remove one. Passwords are stored locally like Suno credentials and never returned.",
            obj(
                json!({
                    "username": {"type": "string"},
                    "password": {"type": "string"},
                    "remove": {"type": "boolean"}
                }),
                &[],
            ),
        ),
        tool(
            "fetch_art",
            "Look up album cover art online (MusicBrainz and the Cover Art Archive). With albumArtist and album, fetches that one album now. With missing: true, starts the background search for every album that has no cover (retryNone also searches again where an earlier search found nothing). With cancel: true, stops that search after the current album. With no arguments, returns progress and how many covers are saved. Refused while Online covers is off in the app; this tool does not turn that on. Music files are never written (images stay in the app data folder). Local art still wins for display. MusicBrainz is limited to about one request per second.",
            obj(
                json!({
                    "albumArtist": {"type": "string", "description": "Album artist, together with album"},
                    "album": {"type": "string", "description": "Album name, together with albumArtist"},
                    "missing": {"type": "boolean", "description": "Start the background search for albums with no cover"},
                    "retryNone": {"type": "boolean", "description": "With missing: also search albums where nothing was found before"},
                    "cancel": {"type": "boolean", "description": "Stop the background search after the current album"},
                }),
                &[],
            ),
        ),
    ]
}

fn s(args: &Value, k: &str) -> Option<String> {
    args.get(k).and_then(Value::as_str).map(str::to_string)
}

fn need_i64(args: &Value, k: &str) -> Result<i64, String> {
    args.get(k)
        .and_then(Value::as_i64)
        .ok_or_else(|| format!("{k} is required (a number)"))
}

fn need_s(args: &Value, k: &str) -> Result<String, String> {
    s(args, k).ok_or_else(|| format!("{k} is required"))
}

fn suno_id(args: &Value) -> Result<String, String> {
    if let Some(id) = s(args, "id") {
        return Ok(id);
    }
    if let Some(n) = args.get("id").and_then(Value::as_i64) {
        return Ok(n.to_string());
    }
    Err("id is required".into())
}

fn track_arg(args: &Value) -> Result<String, String> {
    match args.get("track") {
        Some(Value::String(t)) => Ok(enc(t)),
        Some(Value::Number(n)) => Ok(n.to_string()),
        _ => Err("track is required: a track id or \"current\"".into()),
    }
}

fn query(pairs: &[(&str, Option<String>)]) -> String {
    let parts: Vec<String> = pairs
        .iter()
        .filter_map(|(k, v)| v.as_ref().map(|v| format!("{k}={}", enc(v))))
        .collect();
    if parts.is_empty() {
        String::new()
    } else {
        format!("?{}", parts.join("&"))
    }
}

fn num_s(args: &Value, k: &str) -> Option<String> {
    args.get(k).and_then(Value::as_i64).map(|n| n.to_string())
}

/// A request to send: method, path and body.
pub type Plan = (&'static str, String, Option<Value>);

/// What API call a tool makes.
pub fn plan(name: &str, args: &Value) -> Result<Plan, String> {
    let body = || Some(args.clone());
    Ok(match name {
        "get_status" => ("GET", "/v1/status".into(), None),
        "play" => ("POST", "/v1/play".into(), body()),
        "pause" | "resume" | "stop" | "next" | "previous" => ("POST", format!("/v1/{name}"), None),
        "seek" => ("POST", "/v1/seek".into(), body()),
        "set_volume" => ("POST", "/v1/volume".into(), body()),
        "set_shuffle" => ("POST", "/v1/shuffle".into(), body()),
        "set_repeat" => ("POST", "/v1/repeat".into(), body()),
        "get_queue" => (
            "GET",
            format!(
                "/v1/queue{}",
                query(&[
                    ("offset", num_s(args, "offset")),
                    ("limit", num_s(args, "limit"))
                ])
            ),
            None,
        ),
        "queue_add" => ("POST", "/v1/queue".into(), body()),
        "queue_clear" => ("DELETE", "/v1/queue".into(), None),
        "queue_play_next" => ("POST", "/v1/queue/next".into(), body()),
        "queue_remove" => (
            "DELETE",
            format!(
                "/v1/queue/{}",
                args.get("position")
                    .and_then(Value::as_u64)
                    .ok_or("position is required")?
            ),
            None,
        ),
        "queue_move" => ("POST", "/v1/queue/move".into(), body()),
        "set_replaygain" => ("POST", "/v1/replaygain".into(), body()),
        "list_problems" => (
            "GET",
            format!(
                "/v1/problems{}",
                query(&[
                    ("reason", s(args, "reason")),
                    ("limit", num_s(args, "limit")),
                    ("offset", num_s(args, "offset"))
                ])
            ),
            None,
        ),
        "search_tracks" => (
            "GET",
            format!(
                "/v1/search{}",
                query(&[
                    ("q", s(args, "query")),
                    ("sort", s(args, "sort")),
                    ("limit", num_s(args, "limit")),
                    ("offset", num_s(args, "offset"))
                ])
            ),
            None,
        ),
        "search_albums" => (
            "GET",
            format!(
                "/v1/albums{}",
                query(&[
                    ("q", s(args, "query")),
                    ("sort", s(args, "sort")),
                    ("limit", num_s(args, "limit")),
                    ("offset", num_s(args, "offset"))
                ])
            ),
            None,
        ),
        "get_track" => ("GET", format!("/v1/tracks/{}", track_arg(args)?), None),
        "set_rating" => {
            let stars = args
                .get("stars")
                .cloned()
                .ok_or("stars is required (0-5, or null)")?;
            (
                "POST",
                format!("/v1/tracks/{}/rating", track_arg(args)?),
                Some(json!({ "stars": stars })),
            )
        }
        "set_favorite" => (
            "POST",
            format!("/v1/tracks/{}/favorite", track_arg(args)?),
            Some(
                json!({ "favorite": args.get("favorite").and_then(Value::as_bool).unwrap_or(true) }),
            ),
        ),
        "set_custom_field" => {
            let slot = need_i64(args, "slot")?;
            let value = args
                .get("value")
                .cloned()
                .ok_or("value is required (text, or null)")?;
            (
                "POST",
                format!("/v1/tracks/{}/custom/{slot}", track_arg(args)?),
                Some(json!({ "value": value })),
            )
        }
        "list_playlists" => ("GET", "/v1/playlists".into(), None),
        "get_playlist_tracks" => (
            "GET",
            format!(
                "/v1/playlists/{}/tracks{}",
                need_i64(args, "id")?,
                query(&[
                    ("offset", num_s(args, "offset")),
                    ("limit", num_s(args, "limit"))
                ])
            ),
            None,
        ),
        "create_playlist" => ("POST", "/v1/playlists".into(), body()),
        "update_playlist" => {
            let id = need_i64(args, "id")?;
            let mut b = Map::new();
            for k in ["name", "rules"] {
                if let Some(v) = args.get(k) {
                    b.insert(k.into(), v.clone());
                }
            }
            (
                "PATCH",
                format!("/v1/playlists/{id}"),
                Some(Value::Object(b)),
            )
        }
        "add_to_playlist" => {
            let id = need_i64(args, "id")?;
            let mut b = args.as_object().cloned().unwrap_or_default();
            b.remove("id");
            (
                "POST",
                format!("/v1/playlists/{id}/tracks"),
                Some(Value::Object(b)),
            )
        }
        "delete_playlist" => (
            "DELETE",
            format!("/v1/playlists/{}", need_i64(args, "id")?),
            None,
        ),
        "list_playlist_folders" => ("GET", "/v1/playlist-folders".into(), None),
        "create_playlist_folder" => ("POST", "/v1/playlist-folders".into(), body()),
        "update_playlist_folder" => {
            let id = need_i64(args, "id")?;
            let mut b = Map::new();
            for k in ["name", "parentId"] {
                if let Some(v) = args.get(k) {
                    b.insert(k.into(), v.clone());
                }
            }
            (
                "PATCH",
                format!("/v1/playlist-folders/{id}"),
                Some(Value::Object(b)),
            )
        }
        "delete_playlist_folder" => (
            "DELETE",
            format!("/v1/playlist-folders/{}", need_i64(args, "id")?),
            None,
        ),
        "move_playlist" => {
            let id = need_i64(args, "id")?;
            let folder = args
                .get("folderId")
                .cloned()
                .ok_or("folderId is required (a folder id, or null for the root)")?;
            (
                "PATCH",
                format!("/v1/playlists/{id}"),
                Some(json!({ "folderId": folder })),
            )
        }
        "list_output_devices" => ("GET", "/v1/devices".into(), None),
        "select_output_device" => ("POST", "/v1/devices/select".into(), body()),
        "list_library" => ("GET", "/v1/library".into(), None),
        "add_library_folder" => ("POST", "/v1/library/folders".into(), body()),
        "remove_library_folder" => ("DELETE", "/v1/library/folders".into(), body()),
        "scan_library" => ("POST", "/v1/library/scan".into(), body()),
        "import_playlist" => ("POST", "/v1/playlists/import".into(), body()),
        "import_itunes" => ("POST", "/v1/library/itunes".into(), body()),
        "plan_tags" => ("POST", "/v1/tags/plan".into(), body()),
        "apply_tags" => ("POST", "/v1/tags/apply".into(), body()),
        "undo_tags" => ("POST", "/v1/tags/undo".into(), body()),
        "tag_history" => (
            "GET",
            format!(
                "/v1/tags/history{}",
                query(&[("limit", num_s(args, "limit"))])
            ),
            None,
        ),
        "ingest_capabilities" => ("GET", "/v1/ingest/capabilities".into(), None),
        "ingest_plan" => ("POST", "/v1/ingest/plan".into(), body()),
        "ingest_run" => ("POST", "/v1/ingest/run".into(), body()),
        "ingest_status" => ("GET", "/v1/ingest/status".into(), None),
        "ingest_duplicates" => ("GET", "/v1/ingest/duplicates".into(), None),
        "ingest_export" => (
            "GET",
            format!(
                "/v1/ingest/export{}",
                query(&[("report", s(args, "report")), ("format", s(args, "format")),])
            ),
            None,
        ),
        "ingest_plan_organize" => ("POST", "/v1/ingest/organize/plan".into(), body()),
        "ingest_list_organize_plans" => (
            "GET",
            format!(
                "/v1/ingest/organize/plans{}",
                query(&[("limit", num_s(args, "limit"))])
            ),
            None,
        ),
        "ingest_get_organize_plan" => (
            "GET",
            format!(
                "/v1/ingest/organize/plans/{}",
                enc(&need_s(args, "planId")?)
            ),
            None,
        ),
        "ingest_apply_organize" => (
            "POST",
            format!(
                "/v1/ingest/organize/plans/{}/apply",
                enc(&need_s(args, "planId")?)
            ),
            Some(
                json!({ "confirm": args.get("confirm").and_then(Value::as_bool).unwrap_or(false) }),
            ),
        ),
        "ingest_undo_organize" => (
            "POST",
            format!(
                "/v1/ingest/organize/plans/{}/undo",
                enc(&need_s(args, "planId")?)
            ),
            Some(json!({})),
        ),
        "ingest_list_quarantine" => ("GET", "/v1/ingest/quarantine".into(), None),
        "ingest_fingerprint_run" => ("POST", "/v1/ingest/fingerprint/run".into(), body()),
        "ingest_fingerprint_status" => ("GET", "/v1/ingest/fingerprint/status".into(), None),
        "ingest_fingerprint_results" => ("GET", "/v1/ingest/fingerprint/results".into(), None),
        "ingest_fingerprint_lookup" => ("POST", "/v1/ingest/fingerprint/lookup".into(), body()),
        "ingest_fingerprint_review_list" => ("GET", "/v1/ingest/fingerprint/review".into(), None),
        "ingest_fingerprint_review_accept" => (
            "POST",
            "/v1/ingest/fingerprint/review/accept".into(),
            body(),
        ),
        "ingest_fingerprint_review_reject" => (
            "POST",
            "/v1/ingest/fingerprint/review/reject".into(),
            body(),
        ),
        "ingest_fingerprint_plan" => ("POST", "/v1/ingest/fingerprint/plan".into(), body()),
        "ingest_fingerprint_apply" => ("POST", "/v1/ingest/fingerprint/apply".into(), body()),
        "ingest_fingerprint_undo" => ("POST", "/v1/ingest/fingerprint/undo".into(), body()),
        "ingest_fingerprint_art_plan" => (
            "POST",
            "/v1/ingest/fingerprint/art-upgrade/plan".into(),
            body(),
        ),
        "ingest_fingerprint_art_apply" => (
            "POST",
            "/v1/ingest/fingerprint/art-upgrade/apply".into(),
            body(),
        ),
        "suno_status" => ("GET", "/v1/suno/status".into(), None),
        "suno_capabilities" => ("GET", "/v1/suno/capabilities".into(), None),
        "suno_connect" => ("POST", "/v1/suno/connect".into(), body()),
        "suno_disconnect" => ("POST", "/v1/suno/disconnect".into(), Some(json!({}))),
        "suno_sync" => ("POST", "/v1/suno/sync".into(), body()),
        "suno_list" => (
            "GET",
            format!(
                "/v1/suno/clips{}",
                query(&[
                    ("limit", num_s(args, "limit")),
                    ("offset", num_s(args, "offset"))
                ])
            ),
            None,
        ),
        "suno_get" => (
            "GET",
            format!("/v1/suno/clips/{}", enc(&suno_id(args)?)),
            None,
        ),
        "suno_lyrics" => (
            "GET",
            format!("/v1/suno/clips/{}/lyrics", enc(&suno_id(args)?)),
            None,
        ),
        "suno_download_plan" => ("POST", "/v1/suno/download/plan".into(), body()),
        "suno_download_apply" => ("POST", "/v1/suno/download/apply".into(), body()),
        "suno_download_undo" => ("POST", "/v1/suno/download/undo".into(), body()),
        "suno_hide" => ("POST", "/v1/suno/hide".into(), body()),
        "suno_unhide" => ("POST", "/v1/suno/unhide".into(), body()),
        "suno_generate" => ("POST", "/v1/suno/generate".into(), Some(json!({}))),
        "ingest_restore_quarantine" => (
            "POST",
            format!("/v1/ingest/quarantine/{}/restore", need_i64(args, "id")?),
            Some(
                json!({ "confirm": args.get("confirm").and_then(Value::as_bool).unwrap_or(false) }),
            ),
        ),
        "media_server_status" => ("GET", "/v1/media-server/status".into(), None),
        "media_server_start" => ("POST", "/v1/media-server/start".into(), Some(json!({}))),
        "media_server_stop" => ("POST", "/v1/media-server/stop".into(), Some(json!({}))),
        "media_server_config" => {
            if args.as_object().is_some_and(|o| !o.is_empty()) {
                ("POST", "/v1/media-server/config".into(), body())
            } else {
                ("GET", "/v1/media-server/config".into(), None)
            }
        }
        "media_server_users" => {
            if args.get("remove").and_then(Value::as_bool) == Some(true) {
                let name = need_s(args, "username")?;
                (
                    "DELETE",
                    format!("/v1/media-server/users/{}", enc(&name)),
                    None,
                )
            } else if args.get("username").is_some() && args.get("password").is_some() {
                ("POST", "/v1/media-server/users".into(), body())
            } else {
                ("GET", "/v1/media-server/users".into(), None)
            }
        }
        "fetch_art" => {
            if args.get("cancel").and_then(Value::as_bool).unwrap_or(false) {
                ("POST", "/v1/art/cancel".into(), None)
            } else if args
                .get("missing")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                (
                    "POST",
                    "/v1/art/fetch".into(),
                    Some(json!({
                        "missing": true,
                        "retryNone": args.get("retryNone").and_then(Value::as_bool).unwrap_or(false),
                    })),
                )
            } else if args.get("album").is_some() || args.get("albumArtist").is_some() {
                let album = s(args, "album").ok_or("album is required with albumArtist")?;
                let artist = s(args, "albumArtist").ok_or("albumArtist is required with album")?;
                (
                    "POST",
                    "/v1/art/fetch".into(),
                    Some(json!({ "album": album, "albumArtist": artist })),
                )
            } else {
                ("GET", "/v1/art".into(), None)
            }
        }
        other => return Err(format!("unknown tool: {other}")),
    })
}

/// Cuts a full track record down to the fields an agent needs.
fn slim(v: &Value) -> Value {
    match v {
        Value::Array(a) => Value::Array(a.iter().map(slim).collect()),
        Value::Object(o) if o.contains_key("path") && o.contains_key("durationMs") => {
            let mut out = Map::new();
            for k in [
                "id",
                "title",
                "artist",
                "album",
                "albumArtist",
                "year",
                "genre",
                "trackNo",
                "bpm",
                "favorite",
                "playCount",
                "skipCount",
                "lastPlayed",
                "custom1",
                "custom2",
                "custom3",
                "custom4",
                "position",
            ] {
                if let Some(x) = o.get(k).filter(|x| !x.is_null()) {
                    out.insert(k.into(), x.clone());
                }
            }
            if let Some(ms) = o.get("durationMs").and_then(Value::as_i64) {
                out.insert("seconds".into(), json!(ms / 1000));
            }
            if let Some(r) = o.get("rating").and_then(Value::as_i64) {
                out.insert("stars".into(), json!(r as f64 / 20.0));
            }
            out.insert("path".into(), o["path"].clone());
            Value::Object(out)
        }
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), slim(x))).collect()),
        other => other.clone(),
    }
}

/// Runs a tool. Ok is the JSON to show the agent; Err is an error message (the tool failed).
pub fn call(api: &dyn Api, name: &str, args: &Value) -> Result<Value, String> {
    let args = if args.is_null() {
        json!({})
    } else {
        args.clone()
    };
    let (method, path, body) = plan(name, &args)?;
    let (status, value) = api.call(method, &path, body.as_ref())?;
    if status >= 400 {
        return Err(value["error"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| format!("HTTP {status}")));
    }
    let full = args.get("full").and_then(Value::as_bool).unwrap_or(false);
    Ok(if full { value } else { slim(&value) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_has_a_schema_and_a_plan() {
        let defs = definitions();
        assert!(defs.len() >= 25);
        for d in &defs {
            let name = d["name"].as_str().unwrap();
            assert_eq!(d["inputSchema"]["type"], "object", "{name}");
            assert!(!d["description"].as_str().unwrap().is_empty());
            let mut args = json!({"id": 1, "track": "current", "stars": 3, "slot": 1, "value": "x", "favorite": true, "planId": "p", "confirm": true, "position": 0, "from": 0, "to": 1, "mode": "off", "on": true, "volume": 0.5, "folderId": 1, "parentId": 1, "path": "/music/a.flac"});
            args["name"] = json!("n");
            assert!(plan(name, &args).is_ok(), "{name} has no plan");
        }
        assert!(plan("nope", &json!({})).is_err());
    }

    #[test]
    fn plans_map_to_the_api() {
        let (m, p, _) = plan(
            "search_tracks",
            &json!({"query": "dark side", "sort": "-year", "limit": 5}),
        )
        .unwrap();
        assert_eq!(
            (m, p.as_str()),
            ("GET", "/v1/search?q=dark%20side&sort=-year&limit=5")
        );
        let (m, p, b) = plan("set_rating", &json!({"track": "current", "stars": 4.5})).unwrap();
        assert_eq!(
            (m, p.as_str(), b),
            (
                "POST",
                "/v1/tracks/current/rating",
                Some(json!({"stars": 4.5}))
            )
        );
        let (_, p, b) = plan("add_to_playlist", &json!({"id": 3, "query": "x"})).unwrap();
        assert_eq!(
            (p.as_str(), b),
            ("/v1/playlists/3/tracks", Some(json!({"query": "x"})))
        );
        assert!(plan("set_rating", &json!({"stars": 3})).is_err());
        let (m, p, b) = plan(
            "fetch_art",
            &json!({"albumArtist": "Miles Davis", "album": "Kind of Blue"}),
        )
        .unwrap();
        assert_eq!(
            (m, p.as_str(), b),
            (
                "POST",
                "/v1/art/fetch",
                Some(json!({"album": "Kind of Blue", "albumArtist": "Miles Davis"}))
            )
        );
        let (m, p, b) = plan("fetch_art", &json!({"missing": true, "retryNone": true})).unwrap();
        assert_eq!(
            (m, p.as_str(), b),
            (
                "POST",
                "/v1/art/fetch",
                Some(json!({"missing": true, "retryNone": true}))
            )
        );
        assert_eq!(
            plan("fetch_art", &json!({"cancel": true}))
                .unwrap()
                .1
                .as_str(),
            "/v1/art/cancel"
        );
        assert_eq!(plan("fetch_art", &json!({})).unwrap().1.as_str(), "/v1/art");
        assert!(plan("fetch_art", &json!({"album": "Only"})).is_err());
    }

    #[test]
    fn slims_track_records() {
        let t = json!({"id": 1, "path": "/m/a.mp3", "title": "A", "artist": null, "durationMs": 61000, "rating": 90, "size": 5, "custom1": null});
        let s = slim(&json!({"tracks": [t]}));
        assert_eq!(s["tracks"][0]["stars"], 4.5);
        assert_eq!(s["tracks"][0]["seconds"], 61);
        assert!(s["tracks"][0].get("size").is_none() && s["tracks"][0].get("artist").is_none());
    }
}
