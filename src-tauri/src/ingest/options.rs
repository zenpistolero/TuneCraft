//! Ingest presets and options. A catalog pass is read-only on music files.
//! Organize, rename, copy and quarantine are implemented as a separate confirmed plan.
//! Tag write-back stays a separate confirmed flow. Fingerprinting is a local pass;
//! AcoustID lookups are opt-in and refused until a key is set.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// One preset card or advanced control.
#[derive(Debug, Clone, Serialize)]
pub struct Capability {
    pub id: String,
    pub label: String,
    pub kind: String,
    pub default: Value,
    pub description: String,
    pub does: String,
    pub does_not: String,
    pub touches_disk: bool,
    pub uses_network: bool,
    pub implemented: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
}

/// Chosen ingest profile. Missing fields take the zero-touch defaults.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct IngestOptions {
    pub preset: String,
    /// `folder`, `library`, or `drive`.
    pub scope: String,
    pub paths: Vec<String>,
    pub recursive: bool,
    pub skip_offline: bool,
    pub ignore_hidden: bool,
    pub follow_symlinks: bool,
    pub watch_folders: bool,
    pub import_library_xml: bool,
    pub import_m3u: bool,
    /// Always `zero_touch` in this version. Other values are refused.
    pub file_touch: String,
    pub read_tags: bool,
    pub filename_salvage: bool,
    pub replaygain: bool,
    pub local_art: bool,
    pub online_art: bool,
    /// `fast` or `deep`.
    pub integrity_depth: String,
    pub audio_hash: bool,
    pub file_hash: bool,
    pub flag_drm: bool,
    pub flag_unsupported: bool,
    pub export_reports: bool,
    pub write_tags: bool,
    pub organize: bool,
    pub fingerprint: bool,
    /// Opt-in AcoustID / MusicBrainz lookup after fingerprinting.
    pub fingerprint_lookup: bool,
}

impl Default for IngestOptions {
    fn default() -> Self {
        Self {
            preset: "zero_touch".into(),
            scope: "library".into(),
            paths: Vec::new(),
            recursive: true,
            skip_offline: true,
            ignore_hidden: true,
            follow_symlinks: false,
            watch_folders: true,
            import_library_xml: false,
            import_m3u: false,
            file_touch: "zero_touch".into(),
            read_tags: true,
            filename_salvage: true,
            replaygain: true,
            local_art: true,
            online_art: false,
            integrity_depth: "fast".into(),
            audio_hash: true,
            file_hash: false,
            flag_drm: true,
            flag_unsupported: true,
            export_reports: false,
            write_tags: false,
            organize: false,
            fingerprint: false,
            fingerprint_lookup: false,
        }
    }
}

impl IngestOptions {
    /// Fills a preset, then overlays any explicit fields from `value`.
    pub fn from_value(value: &Value) -> Result<Self, String> {
        let mut opts = Self::default();
        if let Some(preset) = str_field(value, "preset") {
            opts.apply_preset(&preset)?;
        }
        overlay(&mut opts, value)?;
        opts.normalize()?;
        Ok(opts)
    }

    pub fn apply_preset(&mut self, preset: &str) -> Result<(), String> {
        *self = Self::default();
        self.preset = preset.to_string();
        match preset {
            "zero_touch" | "zero-touch" | "catalog" => {
                self.preset = "zero_touch".into();
            }
            "health_audit" | "health" | "duplicates" => {
                self.preset = "health_audit".into();
                self.integrity_depth = "deep".into();
                self.file_hash = true;
                self.audio_hash = true;
                self.export_reports = true;
            }
            "catalog_online_art" | "online_art" => {
                self.preset = "catalog_online_art".into();
                self.online_art = true;
            }
            "organize" | "copy_organize" | "copy" => {
                self.preset = if preset == "organize" {
                    "organize".into()
                } else {
                    "copy_organize".into()
                };
                self.organize = true;
                self.file_touch = if preset == "organize" {
                    "organize".into()
                } else {
                    "copy".into()
                };
            }
            "audit_quarantine" | "quarantine" => {
                self.preset = "audit_quarantine".into();
                self.integrity_depth = "deep".into();
                self.file_hash = true;
                self.audio_hash = true;
            }
            "fingerprint" | "identify" => {
                self.preset = "fingerprint".into();
                self.fingerprint = true;
            }
            other => return Err(format!("unknown ingest preset: {other}")),
        }
        Ok(())
    }

    fn normalize(&mut self) -> Result<(), String> {
        self.scope = match self.scope.as_str() {
            "folder" | "single" | "single_folder" => "folder".into(),
            "library" | "folders" | "multiple" => "library".into(),
            "drive" | "whole_drive" | "whole-drive" => "drive".into(),
            other => return Err(format!("unknown scan scope: {other}")),
        };
        self.integrity_depth = match self.integrity_depth.as_str() {
            "fast" | "header" => "fast".into(),
            "deep" | "full" | "decode" => "deep".into(),
            other => return Err(format!("unknown integrity depth: {other}")),
        };
        if self.file_touch.is_empty() {
            self.file_touch = "zero_touch".into();
        }
        Ok(())
    }

    pub fn touches_disk(&self) -> bool {
        self.write_tags || self.organize || self.file_touch != "zero_touch"
    }

    pub fn uses_network(&self) -> bool {
        self.online_art || self.fingerprint_lookup
    }

    pub fn unimplemented_writers(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.write_tags || self.file_touch == "write_tags" {
            out.push("write tags in place");
        }
        if self.organize || self.file_touch == "organize" {
            out.push("organize / rename files (use ingest organize plan, then confirm)");
        }
        if self.file_touch == "copy" {
            out.push("copy into a library folder (use ingest organize plan, then confirm)");
        }
        out
    }
}

fn str_field(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            value
                .get(camel(key))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
}

fn camel(key: &str) -> String {
    let mut out = String::new();
    let mut up = false;
    for c in key.chars() {
        if c == '_' {
            up = true;
        } else if up {
            out.extend(c.to_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}

fn overlay(opts: &mut IngestOptions, value: &Value) -> Result<(), String> {
    if value.is_null() || value.as_object().is_some_and(|o| o.is_empty()) {
        return Ok(());
    }
    // Accept both snake_case (spec) and camelCase (the rest of the API).
    let mut merged = serde_json::to_value(&*opts).map_err(|e| e.to_string())?;
    if let (Some(dst), Some(src)) = (merged.as_object_mut(), value.as_object()) {
        for (k, v) in src {
            let key = if dst.contains_key(k) {
                k.clone()
            } else {
                snake(k)
            };
            if key == "preset" {
                continue;
            }
            dst.insert(key, v.clone());
        }
    }
    *opts = serde_json::from_value(merged).map_err(|e| format!("bad ingest options: {e}"))?;
    Ok(())
}

fn snake(key: &str) -> String {
    let mut out = String::new();
    for (i, c) in key.chars().enumerate() {
        if c.is_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn cap(
    id: &str,
    label: &str,
    kind: &str,
    default: Value,
    description: &str,
    does: &str,
    does_not: &str,
    touches_disk: bool,
    uses_network: bool,
    implemented: bool,
    section: Option<&str>,
) -> Capability {
    Capability {
        id: id.into(),
        label: label.into(),
        kind: kind.into(),
        default,
        description: description.into(),
        does: does.into(),
        does_not: does_not.into(),
        touches_disk,
        uses_network,
        implemented,
        section: section.map(str::to_string),
    }
}

/// Structured capabilities for the UI, CLI, HTTP API and MCP.
pub fn capabilities_json(ffmpeg: bool) -> Value {
    json!({
        "philosophy": "TuneCraft catalogs and audits your library without changing music files. A zero-touch pass is the safe starting point. Organize, rename, copy and quarantine are a separate plan, preview, confirm and undo flow.",
        "touches_disk": false,
        "presets": presets(),
        "options": options(),
        "runtime": {
            "ffmpeg": ffmpeg,
            "os": std::env::consts::OS,
            "system_exclusions": crate::library::exclude::system_exclusions(),
            "drive_roots": crate::library::exclude::drive_roots()
                .into_iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
        }
    })
}

pub fn presets() -> Vec<Capability> {
    vec![
        cap(
            "zero_touch",
            "Zero-Touch Catalog",
            "preset",
            json!(true),
            "Read tags and build the library database. The default, safe starting point.",
            "Walks the chosen folders, reads tags, and stores a catalog in TuneCraft's database.",
            "Does not write tags, rename files, or use the network. You can run repairs later without re-importing.",
            false,
            false,
            true,
            None,
        ),
        cap(
            "health_audit",
            "Health & Duplicate Audit",
            "preset",
            json!(false),
            "Zero-touch catalog plus deep-decode integrity, hashes, and a duplicate report.",
            "Decodes each stream, hashes files, and lists exact and audio-identical duplicates.",
            "Does not delete duplicates or repair files. Export is a report you save yourself.",
            false,
            false,
            true,
            None,
        ),
        cap(
            "catalog_online_art",
            "Catalog + Online Art (Cache Only)",
            "preset",
            json!(false),
            "Catalog, then look up missing covers from the Cover Art Archive into the app cache.",
            "Uses the network for album art lookups. Images stay in the app data folder.",
            "Does not write covers into music files or folders.",
            false,
            true,
            true,
            None,
        ),
        cap(
            "copy_organize",
            "Copy & Organize into Managed Folder",
            "preset",
            json!(false),
            "Copy tracks into a managed folder using a path template, after a preview.",
            "Copies files into the folder you choose. Originals stay untouched. Sidecars can travel with the copies.",
            "Does not move, rename or delete the original files. Nothing is written until you confirm the preview.",
            true,
            false,
            true,
            None,
        ),
        cap(
            "organize",
            "Organize / Rename (preview, then confirm)",
            "preset",
            json!(false),
            "Rename or move files from a template after a before/after preview.",
            "Proposes new paths from tags. Apply runs only after you confirm. Undo restores paths.",
            "Does not write tags. Does not run as part of a zero-touch catalog.",
            true,
            false,
            true,
            None,
        ),
        cap(
            "audit_quarantine",
            "Audit & Quarantine Duplicates",
            "preset",
            json!(false),
            "Find exact duplicates and optionally unplayable files, then quarantine extras after a preview.",
            "Moves flagged files into a quarantine folder you choose, with a JSON note for each file.",
            "Never permanently deletes a file. One canonical copy of each exact duplicate stays in the library.",
            true,
            false,
            true,
            None,
        ),
        cap(
            "fingerprint",
            "Identify & verify my songs",
            "preset",
            json!(false),
            "Compute acoustic fingerprints locally, then optionally look them up on AcoustID.",
            "Decodes each local file and stores a Chromaprint-compatible fingerprint in the database. Lookups send fingerprints, not audio, and only run when you opt in.",
            "Does not write tags or rename files. Does not send audio. Suno cloud tracks with no local file are skipped.",
            false,
            false,
            true,
            None,
        ),
    ]
}

pub fn options() -> Vec<Capability> {
    let s = |section: &'static str| Some(section);
    vec![
        cap(
            "scope_folder",
            "Single folder",
            "radio",
            json!(false),
            "Scan one folder you pick.",
            "Walks that folder (and subfolders if recursive is on).",
            "Does not scan other library folders.",
            false,
            false,
            true,
            s("Scope & Discovery"),
        ),
        cap(
            "scope_library",
            "Multiple library folders",
            "radio",
            json!(true),
            "Scan every configured library folder.",
            "Uses the folders already in the library list.",
            "Does not add a whole drive.",
            false,
            false,
            true,
            s("Scope & Discovery"),
        ),
        cap(
            "scope_drive",
            "Whole drive",
            "radio",
            json!(false),
            "Scan a drive root, skipping OS and system folders.",
            "Walks the drive and skips Windows, Program Files, /proc, /usr and similar trees.",
            "Does not scan operating-system files. Hidden folders stay skipped unless you turn that off.",
            false,
            false,
            true,
            s("Scope & Discovery"),
        ),
        cap(
            "recursive",
            "Recursive subfolders",
            "checkbox",
            json!(true),
            "Include files in subfolders.",
            "Walks nested folders.",
            "Does not follow shortcuts unless Follow symlinks is on.",
            false,
            false,
            true,
            s("Scope & Discovery"),
        ),
        cap(
            "skip_offline",
            "Skip offline drives",
            "checkbox",
            json!(true),
            "Leave tracks on an unplugged drive in the library.",
            "Skips a root that cannot be listed right now.",
            "Does not mark those tracks missing.",
            false,
            false,
            true,
            s("Scope & Discovery"),
        ),
        cap(
            "ignore_hidden",
            "Ignore hidden / dot and system folders",
            "checkbox",
            json!(true),
            "Skip names that start with a dot, and hidden/system folders on Windows.",
            "Keeps .git, .Trash and similar trees out of the catalog.",
            "Does not hide ordinary music folders.",
            false,
            false,
            true,
            s("Scope & Discovery"),
        ),
        cap(
            "follow_symlinks",
            "Follow symlinks",
            "checkbox",
            json!(false),
            "Walk into folders that are symbolic links.",
            "Follows links to the real files.",
            "Off by default so a link cannot escape into a system tree.",
            false,
            false,
            true,
            s("Scope & Discovery"),
        ),
        cap(
            "watch_folders",
            "Watch folders",
            "checkbox",
            json!(true),
            "Keep watching library folders after the scan.",
            "Picks up new, changed and removed files.",
            "Does not watch a one-off whole-drive audit unless that drive is a library folder.",
            false,
            false,
            true,
            s("Scope & Discovery"),
        ),
        cap(
            "import_library_xml",
            "Import Apple Library.xml",
            "checkbox",
            json!(false),
            "After the catalog, preview-apply ratings and playlists from Library.xml files found in the scan roots.",
            "Reads Library.xml and writes ratings and playlists to the database only.",
            "Does not change music files. Built-in Apple playlists are skipped.",
            false,
            false,
            true,
            s("Scope & Discovery"),
        ),
        cap(
            "import_m3u",
            "Import .m3u / .m3u8",
            "checkbox",
            json!(false),
            "Import playlist files found in the scan roots.",
            "Creates manual playlists from matched paths.",
            "Does not move or rewrite the playlist files.",
            false,
            false,
            true,
            s("Scope & Discovery"),
        ),
        cap(
            "file_touch_zero",
            "Zero-touch catalog (database only)",
            "radio",
            json!(true),
            "The default file-touch policy.",
            "Reads files and writes only TuneCraft's database.",
            "Does not write tags, sidecars, or rename files.",
            false,
            false,
            true,
            s("File Touch Policy"),
        ),
        cap(
            "file_touch_tags",
            "Write tags in place (coming soon)",
            "radio",
            json!(false),
            "Future: write catalog data back into file tags after a preview.",
            "Not built as an ingest pass. Single-track tag edit already exists separately.",
            "This ingest pass will not write tags.",
            true,
            false,
            false,
            s("File Touch Policy"),
        ),
        cap(
            "file_touch_organize",
            "Organize / rename (preview, then confirm)",
            "radio",
            json!(false),
            "Move or rename by a template after a preview.",
            "Builds an organize plan. Files change only after you confirm. Undo restores paths.",
            "Does not run inside a zero-touch catalog. Does not write tags.",
            true,
            false,
            true,
            s("File Touch Policy"),
        ),
        cap(
            "file_touch_copy",
            "Copy into library (preview, then confirm)",
            "radio",
            json!(false),
            "Copy files into a managed library folder after a preview.",
            "Copies into the target folder. Originals stay where they are.",
            "Does not move or delete the source files.",
            true,
            false,
            true,
            s("File Touch Policy"),
        ),
        cap(
            "file_touch_rename",
            "Rename in place (preview, then confirm)",
            "radio",
            json!(false),
            "Rename files inside their current folder using the filename template.",
            "Renames after a preview and confirm. Matching sidecars can follow.",
            "Does not move files into a new folder tree.",
            true,
            false,
            true,
            s("File Touch Policy"),
        ),
        cap(
            "read_tags",
            "Read embedded tags",
            "checkbox",
            json!(true),
            "Read title, artist, album and the other tags stored in the file.",
            "Uses lofty (and the WMA reader) to fill the catalog.",
            "Does not write tags.",
            false,
            false,
            true,
            s("Metadata & Art"),
        ),
        cap(
            "filename_salvage",
            "Filename track / title salvage",
            "checkbox",
            json!(true),
            "When tags are missing, take title, artist and album from the file and folder names.",
            "Fills gaps in the database only.",
            "Does not rename the file.",
            false,
            false,
            true,
            s("Metadata & Art"),
        ),
        cap(
            "replaygain",
            "ReplayGain scan",
            "checkbox",
            json!(true),
            "Read ReplayGain tags already stored in the files.",
            "Stores track and album gain in the database for playback.",
            "Does not analyse loudness or write ReplayGain tags.",
            false,
            false,
            true,
            s("Metadata & Art"),
        ),
        cap(
            "local_art",
            "Embedded / folder / split-disc art",
            "checkbox",
            json!(true),
            "Find covers already on disk: embedded pictures, cover.jpg, and Disc 1 / Disc 2 folders.",
            "Looks up art when an album is shown. The music folder is not written.",
            "Does not download art.",
            false,
            false,
            true,
            s("Metadata & Art"),
        ),
        cap(
            "online_art",
            "Online Cover Art Archive (cache only)",
            "checkbox",
            json!(false),
            "Look up missing covers online after the catalog.",
            "Downloads thumbnails into the app cache. Needs the network.",
            "Does not embed art or write cover.jpg next to the tracks.",
            false,
            true,
            true,
            s("Metadata & Art"),
        ),
        cap(
            "integrity_fast",
            "Fast integrity (header + magic bytes)",
            "radio",
            json!(true),
            "Check that the header and container match a real audio file.",
            "Catches empty files, wrong contents and unreadable headers.",
            "Does not decode the whole stream, so a truncated file can still pass.",
            false,
            false,
            true,
            s("Integrity & Deduplication"),
        ),
        cap(
            "integrity_deep",
            "Deep integrity (full-stream decode)",
            "radio",
            json!(false),
            "Decode every audio frame with symphonia.",
            "Catches truncated and corrupt streams that pass a header check.",
            "Does not repair files. DRM and unsupported formats are flagged and skipped.",
            false,
            false,
            true,
            s("Integrity & Deduplication"),
        ),
        cap(
            "audio_hash",
            "Audio-content hash",
            "checkbox",
            json!(true),
            "Hash the audio data only, ignoring tags.",
            "Finds copies of the same recording after a tag edit or rename.",
            "Does not hash artwork or tags. Not an acoustic fingerprint of a re-encode.",
            false,
            false,
            true,
            s("Integrity & Deduplication"),
        ),
        cap(
            "file_hash",
            "Bit-for-bit full-file SHA-256",
            "checkbox",
            json!(false),
            "Hash every byte of the file.",
            "Finds exact copies, including identical tags.",
            "Does not find the same song with different tags; use the audio-content hash for that.",
            false,
            false,
            true,
            s("Integrity & Deduplication"),
        ),
        cap(
            "flag_drm",
            "Flag DRM",
            "checkbox",
            json!(true),
            "Mark DRM-protected files.",
            "Records them in Scan Problems. They stay in the catalog.",
            "Does not unlock DRM.",
            false,
            false,
            true,
            s("Integrity & Deduplication"),
        ),
        cap(
            "flag_unsupported",
            "Flag unsupported and zero-byte files",
            "checkbox",
            json!(true),
            "List files TuneCraft cannot play, and empty files.",
            "Adds them to Scan Problems.",
            "Does not delete them.",
            false,
            false,
            true,
            s("Integrity & Deduplication"),
        ),
        cap(
            "export_reports",
            "CSV / JSON report export",
            "checkbox",
            json!(false),
            "After the pass, write problem and duplicate reports into the app data folder.",
            "Creates files you can open elsewhere.",
            "Does not write reports into the music folder.",
            false,
            false,
            true,
            s("Integrity & Deduplication"),
        ),
        cap(
            "folder_template",
            "Folder template",
            "text",
            json!("{album_artist}/{year} - {album}"),
            "Folder layout under the target root. Tokens: {album_artist} {artist} {album} {year} {genre}.",
            "Builds destination folders from tags, with fallbacks such as Unknown Artist.",
            "Does not write until you confirm an organize preview.",
            true,
            false,
            true,
            s("Organize & Quarantine"),
        ),
        cap(
            "filename_template",
            "Filename template",
            "text",
            json!("{track2} - {title}.{ext}"),
            "File name pattern. Tokens: {track} {track2} {disc} {disc2} {title} {ext}.",
            "Renames the file stem from tags. Missing track numbers become 00.",
            "Does not change tags inside the file.",
            true,
            false,
            true,
            s("Organize & Quarantine"),
        ),
        cap(
            "collision",
            "Collision policy",
            "select",
            json!("skip"),
            "What to do when the destination path already exists: skip, append_number, or quarantine_duplicate.",
            "Never overwrites a file. Skip leaves the source; append_number adds (2); quarantine moves the incoming file aside.",
            "Does not silently replace an existing file.",
            true,
            false,
            true,
            s("Organize & Quarantine"),
        ),
        cap(
            "preserve_sidecars",
            "Preserve sidecar files",
            "checkbox",
            json!(true),
            "Carry .lrc, .cue, cover.jpg and similar files with the tracks they belong to.",
            "Moves or copies matching sidecars and lists them in the preview and undo journal.",
            "Does not invent sidecar files that are not already on disk.",
            true,
            false,
            true,
            s("Organize & Quarantine"),
        ),
        cap(
            "backup_journal",
            "Backup journal before mutating",
            "checkbox",
            json!(false),
            "Copy or hardlink each file into the app data backup folder before a move or rename.",
            "Records SHA-256 and keeps a backup copy for the undo journal.",
            "Does not replace Undo. Copies still leave originals untouched.",
            true,
            false,
            true,
            s("Organize & Quarantine"),
        ),
        cap(
            "cleanup_empty_dirs",
            "Remove empty folders after moves",
            "checkbox",
            json!(false),
            "After a move, remove folders that became empty.",
            "Removes only empty folders, never a library root. Undo recreates them.",
            "Does not delete folders that still contain files.",
            true,
            false,
            true,
            s("Organize & Quarantine"),
        ),
        cap(
            "quarantine_duplicates",
            "Quarantine exact duplicates",
            "checkbox",
            json!(false),
            "Keep one canonical copy of each bit-for-bit duplicate group and quarantine the extras.",
            "Moves extras into the quarantine folder with a JSON note. Undo puts them back.",
            "Never permanently deletes a duplicate.",
            true,
            false,
            true,
            s("Organize & Quarantine"),
        ),
        cap(
            "quarantine_unplayable",
            "Quarantine unplayable / corrupt / DRM files",
            "checkbox",
            json!(false),
            "Move files the forensic audit marked corrupt, truncated, DRM or unsupported.",
            "Moves them to quarantine with a reason. They stay recoverable.",
            "Does not repair or unlock the files.",
            true,
            false,
            true,
            s("Organize & Quarantine"),
        ),
        cap(
            "fingerprint",
            "Acoustic fingerprint (local)",
            "checkbox",
            json!(false),
            "Compute a Chromaprint-compatible fingerprint and duration for each local file.",
            "Reads audio, stores the fingerprint in the database, and skips unchanged files by size, mtime and hash.",
            "Does not use the network. Does not write music files. Skips Suno cloud tracks with no local file.",
            false,
            false,
            true,
            s("Identify & Verify"),
        ),
        cap(
            "fingerprint_lookup",
            "AcoustID + MusicBrainz lookup (opt-in)",
            "checkbox",
            json!(false),
            "Look up stored fingerprints on AcoustID and fetch MusicBrainz metadata.",
            "Sends audio fingerprints, not audio, to acoustid.org. Needs your AcoustID key. Results stay in the database.",
            "Does not write tags. Does not run unless you turn it on. Rate-limited and cached.",
            false,
            true,
            true,
            s("Identify & Verify"),
        ),
        cap(
            "fingerprint_mismatch",
            "Flag misnamed / mis-tagged files",
            "checkbox",
            json!(false),
            "Compare tags and filenames against the best match above a confidence threshold.",
            "Flags wrong title, artist or album, and swapped track numbers, with a reason.",
            "Does not change files. Low-confidence matches are ignored.",
            false,
            false,
            true,
            s("Identify & Verify"),
        ),
        cap(
            "acoustic_duplicates",
            "Find acoustic duplicates",
            "checkbox",
            json!(false),
            "Group the same recording across encodes or bitrates.",
            "Uses AcoustID ids or fingerprint similarity. Distinct from bit-exact SHA-256 groups. Shows the best-quality copy.",
            "Does not delete or quarantine until you preview and confirm.",
            false,
            false,
            true,
            s("Identify & Verify"),
        ),
        cap(
            "fingerprint_review",
            "Metadata review queue",
            "checkbox",
            json!(false),
            "Queue proposed metadata changes with per-field accept or reject.",
            "Applies conflict rules such as never overwrite non-empty fields. Output is database-only or a tag write-back plan.",
            "Does not write tags until you preview, confirm, and can undo.",
            false,
            false,
            true,
            s("Identify & Verify"),
        ),
        cap(
            "art_upgrade",
            "Offer higher-resolution covers",
            "checkbox",
            json!(false),
            "Find embedded or folder art below 500 px and offer a Cover Art Archive front cover.",
            "Shows current and proposed art side by side. Applying uses the existing art-edit undo flow.",
            "Does not replace art until you confirm. Needs a matched MusicBrainz release.",
            true,
            true,
            true,
            s("Identify & Verify"),
        ),
    ]
}
