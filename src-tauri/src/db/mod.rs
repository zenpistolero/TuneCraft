//! SQLite storage: the track index, user data and full-text search.
//!
//! The database is a rebuildable cache of the music files (see docs/FORMATS.md), plus a separate
//! `user_data` table for things the files do not hold here (ratings, favorites, play counts, custom
//! fields). `user_data` is keyed by path and is never deleted with the file index, so it survives
//! rescans and index rebuilds. The database lives in the app data directory, never in the music
//! folder, and nothing here writes to music files. Schema changes are numbered migrations tracked
//! with `PRAGMA user_version`. Playlists (manual and smart) are in the same user-data side and keyed
//! by path, so they survive rebuilds too.

use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, Row, params, params_from_iter};
use serde::{Deserialize, Serialize};

mod agent;
mod albums;
mod browser;
mod fingerprint;
mod forensic;
mod media;
mod onlineart;
mod organize;
mod playlists;
mod problems;
mod relink;
mod source;
mod suno;
mod tags;

pub use albums::{AlbumRow, ArtSource};
pub use browser::BrowserFilter;
pub use fingerprint::{
    AcoustidCacheRow, ArtOfferRow, FingerprintRow, FingerprintTarget, FpMatchRow, FpPlanRow,
    ReviewRow,
};
pub use forensic::{DupFile, DupGroup, DuplicateReport, duplicates_csv, problems_csv};
pub use media::{MediaAlbum, MediaFilter};
pub use onlineart::{JobAlbum, OnlineArt};
pub use organize::{OrganizeOpRow, OrganizePlanRow, OrganizeTrack, QuarantineRow};
pub use playlists::{
    Op, PlaylistFolder, PlaylistInfo, Rule, SmartRules, export_destination, export_destination_in,
    to_m3u8,
};
pub use problems::{ProblemSync, ScanProblem};
pub use relink::{PendingHash, Relink, RelinkLogRow};
pub use source::Source;
pub use suno::{SunoClip, SunoMatchReview, cloud_path, id_from_path};
pub use tags::TagBatchRow;

/// Migration N (0-based) upgrades the schema from version N to N+1. Never edit one that has
/// shipped; add a new one.
pub(crate) const MIGRATIONS: &[&str] = &[
    "CREATE TABLE tracks (
        id INTEGER PRIMARY KEY,
        path TEXT NOT NULL UNIQUE,
        mtime INTEGER NOT NULL,
        size INTEGER NOT NULL,
        title TEXT, artist TEXT, album_artist TEXT, album TEXT,
        track_no INTEGER, disc_no INTEGER, year INTEGER, genre TEXT,
        duration_ms INTEGER, codec TEXT, sample_rate INTEGER, bitrate INTEGER,
        has_art INTEGER NOT NULL DEFAULT 0
    );
    CREATE VIRTUAL TABLE tracks_fts USING fts5(
        title, artist, album_artist, album, genre,
        content='tracks', content_rowid='id', prefix='2 3'
    );
    CREATE TRIGGER tracks_ai AFTER INSERT ON tracks BEGIN
        INSERT INTO tracks_fts(rowid, title, artist, album_artist, album, genre)
        VALUES (new.id, new.title, new.artist, new.album_artist, new.album, new.genre);
    END;
    CREATE TRIGGER tracks_ad AFTER DELETE ON tracks BEGIN
        INSERT INTO tracks_fts(tracks_fts, rowid, title, artist, album_artist, album, genre)
        VALUES ('delete', old.id, old.title, old.artist, old.album_artist, old.album, old.genre);
    END;
    CREATE TRIGGER tracks_au AFTER UPDATE ON tracks BEGIN
        INSERT INTO tracks_fts(tracks_fts, rowid, title, artist, album_artist, album, genre)
        VALUES ('delete', old.id, old.title, old.artist, old.album_artist, old.album, old.genre);
        INSERT INTO tracks_fts(rowid, title, artist, album_artist, album, genre)
        VALUES (new.id, new.title, new.artist, new.album_artist, new.album, new.genre);
    END;",
    "ALTER TABLE tracks ADD COLUMN composer TEXT;
    ALTER TABLE tracks ADD COLUMN comment TEXT;
    ALTER TABLE tracks ADD COLUMN grouping TEXT;
    ALTER TABLE tracks ADD COLUMN bpm INTEGER;
    ALTER TABLE tracks ADD COLUMN bit_depth INTEGER;
    ALTER TABLE tracks ADD COLUMN channels INTEGER;
    -- Things only the user knows. Keyed by path and never deleted with the file index, so they
    -- survive rescans and index rebuilds.
    CREATE TABLE user_data (
        path TEXT PRIMARY KEY,
        date_added INTEGER NOT NULL,
        rating INTEGER CHECK (rating IS NULL OR rating BETWEEN 0 AND 100),
        favorite INTEGER NOT NULL DEFAULT 0,
        play_count INTEGER NOT NULL DEFAULT 0,
        skip_count INTEGER NOT NULL DEFAULT 0,
        last_played INTEGER,
        custom1 TEXT, custom2 TEXT, custom3 TEXT, custom4 TEXT,
        tag_seeded INTEGER NOT NULL DEFAULT 0
    );
    INSERT INTO user_data (path, date_added)
        SELECT path, CAST(strftime('%s', 'now') AS INTEGER) * 1000 FROM tracks;
    DROP TRIGGER tracks_ai;
    DROP TRIGGER tracks_ad;
    DROP TRIGGER tracks_au;
    DROP TABLE tracks_fts;
    -- Force one re-read of every file so the new fields (and tag ratings) get filled in.
    UPDATE tracks SET mtime = 0;
    CREATE VIRTUAL TABLE tracks_fts USING fts5(
        title, artist, album_artist, album, genre, composer, comment, grouping, custom1, custom2, custom3, custom4, prefix='2 3'
    );
    INSERT INTO tracks_fts(rowid, title, artist, album_artist, album, genre, composer, comment, grouping, custom1, custom2, custom3, custom4)
        SELECT t.id, t.title, t.artist, t.album_artist, t.album, t.genre, t.composer, t.comment, t.grouping, u.custom1, u.custom2, u.custom3, u.custom4
        FROM tracks t LEFT JOIN user_data u ON u.path = t.path;
    CREATE TRIGGER tracks_ai AFTER INSERT ON tracks BEGIN
        INSERT INTO tracks_fts(rowid, title, artist, album_artist, album, genre, composer, comment, grouping, custom1, custom2, custom3, custom4)
        SELECT new.id, new.title, new.artist, new.album_artist, new.album, new.genre, new.composer, new.comment, new.grouping, u.custom1, u.custom2, u.custom3, u.custom4
        FROM (SELECT 1) LEFT JOIN user_data u ON u.path = new.path;
    END;
    CREATE TRIGGER tracks_ad AFTER DELETE ON tracks BEGIN
        DELETE FROM tracks_fts WHERE rowid = old.id;
    END;
    CREATE TRIGGER tracks_au AFTER UPDATE ON tracks BEGIN
        DELETE FROM tracks_fts WHERE rowid = old.id;
        INSERT INTO tracks_fts(rowid, title, artist, album_artist, album, genre, composer, comment, grouping, custom1, custom2, custom3, custom4)
        SELECT new.id, new.title, new.artist, new.album_artist, new.album, new.genre, new.composer, new.comment, new.grouping, u.custom1, u.custom2, u.custom3, u.custom4
        FROM (SELECT 1) LEFT JOIN user_data u ON u.path = new.path;
    END;
    CREATE TRIGGER user_data_au AFTER UPDATE OF custom1, custom2, custom3, custom4 ON user_data BEGIN
        DELETE FROM tracks_fts WHERE rowid IN (SELECT id FROM tracks WHERE path = new.path);
        INSERT INTO tracks_fts(rowid, title, artist, album_artist, album, genre, composer, comment, grouping, custom1, custom2, custom3, custom4)
        SELECT t.id, t.title, t.artist, t.album_artist, t.album, t.genre, t.composer, t.comment, t.grouping, new.custom1, new.custom2, new.custom3, new.custom4
        FROM tracks t WHERE t.path = new.path;
    END;",
    "CREATE TABLE playlists (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL,
        -- NULL for a manual playlist; the saved rules (JSON) for a smart one.
        rules TEXT,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL
    );
    -- Manual playlist entries are keyed by path (like user_data), not by track id, so they
    -- survive rescans and index rebuilds. Positions are 0..n with no gaps.
    CREATE TABLE playlist_items (
        playlist_id INTEGER NOT NULL,
        position INTEGER NOT NULL,
        path TEXT NOT NULL,
        PRIMARY KEY (playlist_id, position)
    );
    CREATE INDEX playlist_items_path ON playlist_items (path);",
    "-- Audio-content hashes (see the hash module): one per path, recomputed when mtime or size change.
    -- A NULL hash marks a file that is not readable audio. Rows of removed files are kept so an
    -- orphaned user_data row can be matched to a new path with the same audio.
    CREATE TABLE audio_hash (
        path TEXT PRIMARY KEY,
        mtime INTEGER NOT NULL,
        size INTEGER NOT NULL,
        hash TEXT
    );
    CREATE INDEX audio_hash_hash ON audio_hash (hash);
    -- orphaned_at: when the file went away (NULL while it exists). inherit_ok: this file is new
    -- enough to inherit history on its first hash; files already in the library never do.
    ALTER TABLE user_data ADD COLUMN orphaned_at INTEGER;
    ALTER TABLE user_data ADD COLUMN inherit_ok INTEGER NOT NULL DEFAULT 1;
    UPDATE user_data SET inherit_ok = 0;
    UPDATE user_data SET orphaned_at = CAST(strftime('%s', 'now') AS INTEGER) * 1000
        WHERE path NOT IN (SELECT path FROM tracks);
    CREATE TABLE relink_log (
        id INTEGER PRIMARY KEY,
        at INTEGER NOT NULL,
        kind TEXT NOT NULL,
        from_path TEXT NOT NULL,
        to_path TEXT NOT NULL,
        hash TEXT NOT NULL
    );",
    "-- Online cover art (see the coverart module): one record per album, kept on the user-data side so
    -- it survives rescans and index rebuilds. The images are files in the app data directory.
    CREATE TABLE online_art (
        album_artist TEXT NOT NULL COLLATE NOCASE,
        album TEXT NOT NULL COLLATE NOCASE,
        provider TEXT NOT NULL,
        status TEXT NOT NULL CHECK (status IN ('applied', 'review', 'none', 'rejected')),
        release_id TEXT,
        group_id TEXT,
        confidence REAL,
        image_file TEXT,
        candidates TEXT,
        source TEXT NOT NULL DEFAULT 'auto',
        updated_at INTEGER NOT NULL,
        PRIMARY KEY (album_artist, album)
    );",
    "-- Album identity as a real column so cover lookups can use an index. VIRTUAL is computed
    -- from the artist columns, so existing libraries pick it up with no rescan. The index matches
    -- the album queries (case-insensitive artist key, then album).
    ALTER TABLE tracks ADD COLUMN album_key TEXT
        GENERATED ALWAYS AS (COALESCE(NULLIF(album_artist, ''), NULLIF(artist, ''), '')) VIRTUAL;
    CREATE INDEX tracks_album_lookup ON tracks (album_key COLLATE NOCASE, album COLLATE NOCASE);
    -- Files the scanner skipped or only partly read. One row per path.
    CREATE TABLE scan_problems (
        path TEXT PRIMARY KEY,
        reason TEXT NOT NULL,
        detail TEXT NOT NULL DEFAULT ''
    );
    -- WMA/ASF already in the library is re-read once so DRM protection is recorded. Other files
    -- are left alone (an unchanged rescan stays a rescan). Files that failed before were never
    -- inserted, so the next scan reads them anyway.
    UPDATE tracks SET mtime = 0
        WHERE path LIKE '%.wma' OR path LIKE '%.asf';",
    "-- Column browser (Genre / Artist / Album) and filtered song lists. Case-insensitive so the
    -- DISTINCT queries can use the indexes on a 75k-150k track library.
    CREATE INDEX tracks_genre_nocase ON tracks (genre COLLATE NOCASE);
    CREATE INDEX tracks_artist_nocase ON tracks (artist COLLATE NOCASE);
    CREATE INDEX tracks_album_nocase ON tracks (album COLLATE NOCASE);",
    "-- ReplayGain (track/album gain in dB, peaks as linear sample values). Existing files are
    -- re-read once so a library scanned before this change picks the tags up.
    ALTER TABLE tracks ADD COLUMN rg_track_gain REAL;
    ALTER TABLE tracks ADD COLUMN rg_track_peak REAL;
    ALTER TABLE tracks ADD COLUMN rg_album_gain REAL;
    ALTER TABLE tracks ADD COLUMN rg_album_peak REAL;
    UPDATE tracks SET mtime = 0;",
    "-- Tag and cover-art edits: a plan is the preview, a batch is an applied write, and the
    -- undo rows keep the prior tags and embedded pictures so the batch can be reversed.
    CREATE TABLE tag_plans (
        id TEXT PRIMARY KEY,
        created_at INTEGER NOT NULL,
        plan_json TEXT NOT NULL,
        applied INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE tag_batches (
        id TEXT PRIMARY KEY,
        plan_id TEXT,
        created_at INTEGER NOT NULL,
        summary TEXT NOT NULL,
        status TEXT NOT NULL CHECK (status IN ('applied', 'undone')),
        track_count INTEGER NOT NULL
    );
    CREATE TABLE tag_undo (
        batch_id TEXT NOT NULL,
        path TEXT NOT NULL,
        prior_json TEXT NOT NULL,
        prior_pictures BLOB,
        prior_pictures_hash TEXT,
        PRIMARY KEY (batch_id, path)
    );
    CREATE INDEX tag_batches_created ON tag_batches (created_at DESC);",
    "-- Playlist folders: a tree in the sidebar. Playlists keep their rows when a folder is
    -- deleted; they move to the folder's parent (or the root).
    CREATE TABLE playlist_folders (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL,
        parent_id INTEGER,
        position INTEGER NOT NULL,
        created_at INTEGER NOT NULL
    );
    CREATE INDEX playlist_folders_parent ON playlist_folders (parent_id, position);
    ALTER TABLE playlists ADD COLUMN folder_id INTEGER;
    CREATE INDEX playlists_folder ON playlists (folder_id);",
    "-- Forensic ingest (read-only): full-file SHA-256 for bit-for-bit duplicates, plus a health
    -- mark from the optional deep-decode pass. file_hash sits beside audio_hash; neither writes
    -- to music files.
    CREATE TABLE file_hash (
        path TEXT PRIMARY KEY,
        mtime INTEGER NOT NULL,
        size INTEGER NOT NULL,
        hash TEXT
    );
    CREATE INDEX file_hash_hash ON file_hash (hash);
    ALTER TABLE tracks ADD COLUMN health TEXT;",
    "-- File organizer, renamer and quarantine: a plan is the preview, ops are the per-file
    -- journal, and quarantine_items records files moved aside. Nothing is permanently deleted.
    CREATE TABLE organize_plans (
        id TEXT PRIMARY KEY,
        created_at INTEGER NOT NULL,
        plan_json TEXT NOT NULL,
        options_json TEXT NOT NULL,
        status TEXT NOT NULL CHECK (status IN ('planned', 'applied', 'undone', 'partial')),
        applied_at INTEGER,
        undone_at INTEGER
    );
    CREATE INDEX organize_plans_created ON organize_plans (created_at DESC);
    CREATE TABLE organize_ops (
        id INTEGER PRIMARY KEY,
        plan_id TEXT NOT NULL,
        seq INTEGER NOT NULL,
        op_type TEXT NOT NULL,
        src_path TEXT,
        dst_path TEXT,
        file_hash TEXT,
        backup_path TEXT,
        reason TEXT,
        collision_action TEXT,
        status TEXT NOT NULL DEFAULT 'planned',
        error TEXT,
        UNIQUE (plan_id, seq)
    );
    CREATE INDEX organize_ops_plan ON organize_ops (plan_id, seq);
    CREATE TABLE quarantine_items (
        id INTEGER PRIMARY KEY,
        plan_id TEXT,
        original_path TEXT NOT NULL,
        quarantine_path TEXT NOT NULL,
        reason TEXT NOT NULL,
        file_hash TEXT,
        sidecar_json TEXT,
        quarantined_at INTEGER NOT NULL,
        restored_at INTEGER
    );
    CREATE INDEX quarantine_items_open ON quarantine_items (restored_at, quarantined_at DESC);",
    "-- Suno cloud library: every generation is a streamable track. Hidden is user data, separate
    -- from rating (0 = unrated). Local ratings, hidden, play counts and custom fields survive re-syncs.
    ALTER TABLE tracks ADD COLUMN source TEXT NOT NULL DEFAULT 'local';
    ALTER TABLE tracks ADD COLUMN suno_id TEXT;
    CREATE UNIQUE INDEX tracks_suno_id ON tracks (suno_id) WHERE suno_id IS NOT NULL;
    ALTER TABLE user_data ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0;
    CREATE TABLE suno_clips (
        id TEXT PRIMARY KEY,
        title TEXT,
        created_at TEXT,
        duration REAL,
        model TEXT,
        style TEXT,
        negative_style TEXT,
        controls_json TEXT,
        vocal_gender TEXT,
        lyrics TEXT,
        aligned_lyrics_json TEXT,
        cover_image_url TEXT,
        cover_image_large_url TEXT,
        song_url TEXT,
        cover_audio_id TEXT,
        extend_audio_id TEXT,
        mashup_clip_ids TEXT,
        reference_audio_ids TEXT,
        play_count INTEGER,
        like_count INTEGER,
        comment_count INTEGER,
        workspace_id TEXT,
        workspace_name TEXT,
        status TEXT,
        handle TEXT,
        owned INTEGER NOT NULL DEFAULT 1,
        local_path TEXT,
        last_synced_at INTEGER,
        visibility TEXT,
        clip_type TEXT,
        description TEXT,
        error TEXT,
        liked INTEGER,
        art_file TEXT
    );
    CREATE TABLE suno_membership (
        clip_id TEXT NOT NULL,
        kind TEXT NOT NULL,
        container_id TEXT NOT NULL,
        container_name TEXT NOT NULL DEFAULT '',
        position INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (clip_id, kind, container_id)
    );
    CREATE TABLE suno_state (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
    CREATE TABLE suno_download_plans (
        id TEXT PRIMARY KEY,
        created_at INTEGER NOT NULL,
        plan_json TEXT NOT NULL,
        status TEXT NOT NULL CHECK (status IN ('planned', 'applied', 'undone', 'partial')),
        applied_at INTEGER,
        undone_at INTEGER
    );
    CREATE TABLE suno_download_ops (
        id INTEGER PRIMARY KEY,
        plan_id TEXT NOT NULL,
        seq INTEGER NOT NULL,
        clip_id TEXT NOT NULL,
        dest_path TEXT NOT NULL,
        sidecar_path TEXT,
        format TEXT NOT NULL,
        status TEXT NOT NULL DEFAULT 'planned',
        error TEXT,
        file_hash TEXT,
        UNIQUE (plan_id, seq)
    );
    ALTER TABLE playlists ADD COLUMN suno_kind TEXT;
    ALTER TABLE playlists ADD COLUMN suno_id TEXT;
    ALTER TABLE playlists ADD COLUMN readonly INTEGER NOT NULL DEFAULT 0;",
    "-- Acoustic fingerprints (Chromaprint-compatible), AcoustID / MusicBrainz lookup cache,
    -- mismatch flags, review queue and write-back plans. Lookups write only to this database
    -- unless the user confirms a tag or art write-back.
    CREATE TABLE fingerprints (
        path TEXT PRIMARY KEY,
        mtime INTEGER NOT NULL,
        size INTEGER NOT NULL,
        hash TEXT,
        duration_ms INTEGER NOT NULL,
        duration_sec INTEGER NOT NULL,
        fingerprint TEXT NOT NULL,
        raw BLOB NOT NULL,
        computed_at INTEGER NOT NULL,
        error TEXT
    );
    CREATE TABLE acoustid_cache (
        cache_key TEXT PRIMARY KEY,
        response_json TEXT NOT NULL,
        fetched_at INTEGER NOT NULL
    );
    CREATE TABLE mb_cache (
        kind TEXT NOT NULL,
        mbid TEXT NOT NULL,
        response_json TEXT NOT NULL,
        fetched_at INTEGER NOT NULL,
        PRIMARY KEY (kind, mbid)
    );
    CREATE TABLE fp_matches (
        path TEXT PRIMARY KEY,
        acoustid TEXT,
        score REAL,
        recording_mbid TEXT,
        release_mbid TEXT,
        candidates_json TEXT NOT NULL,
        metadata_json TEXT,
        mismatch_json TEXT,
        looked_up_at INTEGER
    );
    CREATE TABLE fp_review (
        id INTEGER PRIMARY KEY,
        path TEXT NOT NULL,
        field TEXT NOT NULL,
        current_value TEXT,
        proposed_value TEXT,
        source TEXT,
        confidence REAL,
        reason TEXT,
        status TEXT NOT NULL DEFAULT 'pending',
        UNIQUE (path, field)
    );
    CREATE TABLE fp_plans (
        id TEXT PRIMARY KEY,
        created_at INTEGER NOT NULL,
        kind TEXT NOT NULL,
        plan_json TEXT NOT NULL,
        status TEXT NOT NULL CHECK (status IN ('planned', 'applied', 'undone', 'partial')),
        tag_plan_id TEXT,
        batch_id TEXT,
        applied_at INTEGER,
        undone_at INTEGER
    );
    CREATE TABLE fp_art_offers (
        path TEXT PRIMARY KEY,
        width INTEGER,
        height INTEGER,
        release_mbid TEXT,
        available INTEGER NOT NULL DEFAULT 0,
        preview_path TEXT,
        status TEXT NOT NULL DEFAULT 'pending'
    );",
];

/// One track as read from a file (what the scanner stores).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Track {
    pub path: String,
    pub mtime: i64,
    pub size: i64,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub track_no: Option<i64>,
    pub disc_no: Option<i64>,
    pub year: Option<i64>,
    pub genre: Option<String>,
    pub composer: Option<String>,
    pub comment: Option<String>,
    pub grouping: Option<String>,
    pub bpm: Option<i64>,
    pub duration_ms: Option<i64>,
    pub codec: Option<String>,
    pub sample_rate: Option<i64>,
    pub bitrate: Option<i64>,
    pub bit_depth: Option<i64>,
    pub channels: Option<i64>,
    pub has_art: bool,
    /// Rating found in the file's tags (0-100); used once to seed the user's rating.
    pub seed_rating: Option<i64>,
    /// ReplayGain track gain in dB.
    pub rg_track_gain: Option<f64>,
    pub rg_track_peak: Option<f64>,
    pub rg_album_gain: Option<f64>,
    pub rg_album_peak: Option<f64>,
}

/// A stored track joined with the user's data, as shown in the songs table.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TrackRow {
    pub id: i64,
    pub path: String,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub composer: Option<String>,
    pub comment: Option<String>,
    pub grouping: Option<String>,
    pub year: Option<i64>,
    pub track_no: Option<i64>,
    pub disc_no: Option<i64>,
    pub bpm: Option<i64>,
    pub duration_ms: Option<i64>,
    pub bitrate: Option<i64>,
    pub sample_rate: Option<i64>,
    pub bit_depth: Option<i64>,
    pub channels: Option<i64>,
    pub codec: Option<String>,
    pub size: i64,
    pub mtime: i64,
    pub has_art: bool,
    /// 0-100 (20 per star, 10 per half star); None = unrated.
    pub rating: Option<i64>,
    pub favorite: bool,
    pub play_count: i64,
    pub skip_count: i64,
    pub last_played: Option<i64>,
    pub custom1: Option<String>,
    pub custom2: Option<String>,
    pub custom3: Option<String>,
    pub custom4: Option<String>,
    /// When the file was first seen (ms since the epoch); kept across rescans.
    pub date_added: Option<i64>,
    /// Position in the playlist (playlist lists only).
    pub position: Option<i64>,
    /// `local` or `suno` (extensible).
    pub source: String,
    /// Hidden tracks stay out of normal views; rating 0 is still unrated.
    pub hidden: bool,
    pub suno_id: Option<String>,
    /// True when a Suno track has a downloaded local file.
    pub downloaded: bool,
}

/// One column of a (possibly multi-column) sort.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SortKey {
    pub key: String,
    #[serde(default)]
    pub desc: bool,
}

const COLS: &str = "t.id, t.path, t.title, t.artist, t.album_artist, t.album, t.genre, t.composer,
    t.comment, t.grouping, t.year, t.track_no, t.disc_no, t.bpm, t.duration_ms, t.bitrate,
    t.sample_rate, t.bit_depth, t.channels, t.codec, t.size, t.mtime, t.has_art, u.rating,
    COALESCE(u.favorite, 0), COALESCE(u.play_count, 0), COALESCE(u.skip_count, 0), u.last_played,
    u.custom1, u.custom2, u.custom3, u.custom4, u.date_added,
    COALESCE(t.source, 'local'), COALESCE(u.hidden, 0), t.suno_id,
    CASE WHEN t.source = 'suno' AND EXISTS (
        SELECT 1 FROM suno_clips c WHERE c.id = t.suno_id AND c.local_path IS NOT NULL AND c.local_path != ''
    ) THEN 1 ELSE 0 END";

pub struct Db {
    conn: Connection,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

impl Db {
    /// Opens (creating and migrating if needed) the database file.
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let conn = Connection::open(path).map_err(|e| e.to_string())?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| e.to_string())?;
        conn.pragma_update(None, "synchronous", "NORMAL")
            .map_err(|e| e.to_string())?;
        Self::migrate(conn)
    }

    /// A throwaway in-memory database (tests).
    pub fn open_memory() -> Result<Self, String> {
        Self::migrate(Connection::open_in_memory().map_err(|e| e.to_string())?)
    }

    /// Run a statement in tests. Never used on a user library.
    #[cfg(test)]
    pub fn exec_for_test(&self, sql: &str) -> Result<(), String> {
        self.conn.execute_batch(sql).map_err(|e| e.to_string())
    }

    fn migrate(conn: Connection) -> Result<Self, String> {
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(|e| e.to_string())?;
        let version = version as usize;
        if version > MIGRATIONS.len() {
            return Err(format!(
                "database is from a newer TuneCraft (schema {version})"
            ));
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version) {
            let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
            tx.execute_batch(sql)
                .map_err(|e| format!("migration {}: {e}", i + 1))?;
            tx.pragma_update(None, "user_version", (i + 1) as i64)
                .map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
        }
        Ok(Self { conn })
    }

    /// Path -> (mtime, size) for every stored local file, used to skip unchanged files.
    /// Cloud Suno rows (`suno://…`) are not files and are left out so a folder scan cannot drop them.
    pub fn known_files(&self) -> Result<HashMap<String, (i64, i64)>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT path, mtime, size FROM tracks WHERE COALESCE(source, 'local') = 'local'",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?))))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
    }

    /// Inserts or updates tracks and deletes the given paths from the file index, in one
    /// transaction. User data is never touched, except that a track's first import creates its
    /// `user_data` row (first-seen time, rating seeded from the file's tags once).
    pub fn apply(&mut self, upserts: &[Track], remove: &[String]) -> Result<(), String> {
        self.apply_inner(upserts, remove, None)
    }

    /// [`Db::apply`] plus a replacement of the scan's problem-file list, in the same transaction.
    pub fn apply_with_problems(
        &mut self,
        upserts: &[Track],
        remove: &[String],
        problems: &ProblemSync,
    ) -> Result<(), String> {
        self.apply_inner(upserts, remove, Some(problems))
    }

    fn apply_inner(
        &mut self,
        upserts: &[Track],
        remove: &[String],
        problems: Option<&ProblemSync>,
    ) -> Result<(), String> {
        let now = now_ms();
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut up = tx
                .prepare_cached(
                    "INSERT INTO tracks (path, mtime, size, title, artist, album_artist, album,
                        track_no, disc_no, year, genre, composer, comment, grouping, bpm,
                        duration_ms, codec, sample_rate, bitrate, bit_depth, channels, has_art,
                        rg_track_gain, rg_track_peak, rg_album_gain, rg_album_peak)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26)
                     ON CONFLICT(path) DO UPDATE SET
                        mtime=?2, size=?3, title=?4, artist=?5, album_artist=?6, album=?7,
                        track_no=?8, disc_no=?9, year=?10, genre=?11, composer=?12, comment=?13,
                        grouping=?14, bpm=?15, duration_ms=?16, codec=?17, sample_rate=?18,
                        bitrate=?19, bit_depth=?20, channels=?21, has_art=?22,
                        rg_track_gain=?23, rg_track_peak=?24, rg_album_gain=?25, rg_album_peak=?26",
                )
                .map_err(|e| e.to_string())?;
            let mut seed = tx
                .prepare_cached(
                    "INSERT INTO user_data (path, date_added, rating, tag_seeded) VALUES (?1, ?2, ?3, 1)
                     ON CONFLICT(path) DO UPDATE SET
                        rating = COALESCE(rating, excluded.rating), tag_seeded = 1
                     WHERE tag_seeded = 0",
                )
                .map_err(|e| e.to_string())?;
            let mut back = tx
                .prepare_cached("UPDATE user_data SET orphaned_at = NULL WHERE path = ?1 AND orphaned_at IS NOT NULL")
                .map_err(|e| e.to_string())?;
            for t in upserts {
                seed.execute(params![t.path, now, t.seed_rating])
                    .map_err(|e| e.to_string())?;
                back.execute([&t.path]).map_err(|e| e.to_string())?;
                up.execute(params![
                    t.path,
                    t.mtime,
                    t.size,
                    t.title,
                    t.artist,
                    t.album_artist,
                    t.album,
                    t.track_no,
                    t.disc_no,
                    t.year,
                    t.genre,
                    t.composer,
                    t.comment,
                    t.grouping,
                    t.bpm,
                    t.duration_ms,
                    t.codec,
                    t.sample_rate,
                    t.bitrate,
                    t.bit_depth,
                    t.channels,
                    t.has_art,
                    t.rg_track_gain,
                    t.rg_track_peak,
                    t.rg_album_gain,
                    t.rg_album_peak
                ])
                .map_err(|e| e.to_string())?;
            }
            let mut del = tx
                .prepare_cached("DELETE FROM tracks WHERE path = ?1")
                .map_err(|e| e.to_string())?;
            // The file index forgets removed files; their user data stays, marked as orphaned
            // so a new file with the same audio can take it over.
            let mut orphan = tx
                .prepare_cached(
                    "UPDATE user_data SET orphaned_at = ?2 WHERE path = ?1 AND orphaned_at IS NULL",
                )
                .map_err(|e| e.to_string())?;
            for p in remove {
                del.execute([p]).map_err(|e| e.to_string())?;
                orphan.execute(params![p, now]).map_err(|e| e.to_string())?;
            }
        }
        if let Some(problems) = problems {
            Self::sync_problems(&tx, problems)?;
        }
        tx.commit().map_err(|e| e.to_string())
    }

    /// Empties the file index so the next scan rebuilds it. User data is kept.
    /// Suno cloud rows stay: they are not rebuilt from disk.
    pub fn rebuild_index(&mut self) -> Result<(), String> {
        self.conn
            .execute(
                "DELETE FROM tracks WHERE COALESCE(source, 'local') = 'local'",
                [],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Drops index rows whose path is inside `root`. User data is kept and marked orphaned.
    pub fn drop_tracks_under(&mut self, root: &str) -> Result<usize, String> {
        let paths: Vec<String> = self
            .known_files()?
            .into_keys()
            .filter(|p| crate::library::path_under(p, root))
            .collect();
        let n = paths.len();
        if n > 0 {
            self.apply(&[], &paths)?;
        }
        Ok(n)
    }

    /// Every stored path, used to match imported playlists.
    pub fn all_paths(&self) -> Result<Vec<String>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT path FROM tracks")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
    }

    /// Tracks as (path, title, artist, album) for import matching.
    pub fn match_index(&self) -> Result<Vec<crate::import::MatchRow>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT path, title, artist, album FROM tracks")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
    }

    /// Sets play and skip counts (used by library import). Never writes to a music file.
    pub fn set_play_counts(&self, path: &str, play: i64, skip: i64) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT OR IGNORE INTO user_data (path, date_added) VALUES (?1, ?2)",
                params![path, now_ms()],
            )
            .map_err(|e| e.to_string())?;
        self.conn
            .execute(
                "UPDATE user_data SET play_count = ?2, skip_count = ?3 WHERE path = ?1",
                params![path, play.max(0), skip.max(0)],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Sets the rating (0-100; `None` clears it).
    pub fn set_rating(&self, path: &str, rating: Option<i64>) -> Result<(), String> {
        if rating.is_some_and(|r| !(0..=100).contains(&r)) {
            return Err("rating must be between 0 and 100".into());
        }
        self.set_user_column(path, "rating", rating)
    }

    pub fn set_favorite(&self, path: &str, favorite: bool) -> Result<(), String> {
        self.set_user_column(path, "favorite", favorite)
    }

    /// Sets free-text custom field 1 to 4 (`None` or empty clears it).
    pub fn set_custom(&self, path: &str, slot: u8, value: Option<&str>) -> Result<(), String> {
        let column = match slot {
            1 => "custom1",
            2 => "custom2",
            3 => "custom3",
            4 => "custom4",
            _ => return Err("custom field must be 1 to 4".into()),
        };
        let value = value.map(str::trim).filter(|v| !v.is_empty());
        self.set_user_column(path, column, value)
    }

    fn set_user_column(
        &self,
        path: &str,
        column: &str,
        value: impl rusqlite::ToSql,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT OR IGNORE INTO user_data (path, date_added) VALUES (?1, ?2)",
                params![path, now_ms()],
            )
            .map_err(|e| e.to_string())?;
        self.conn
            .execute(
                &format!("UPDATE user_data SET {column} = ?1 WHERE path = ?2"),
                params![value, path],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Counts one play: play count up by one and last played set to now.
    pub fn record_play(&self, path: &str) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT OR IGNORE INTO user_data (path, date_added) VALUES (?1, ?2)",
                params![path, now_ms()],
            )
            .map_err(|e| e.to_string())?;
        self.conn
            .execute(
                "UPDATE user_data SET play_count = play_count + 1, last_played = ?2 WHERE path = ?1",
                params![path, now_ms()],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Counts one skip.
    pub fn record_skip(&self, path: &str) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE user_data SET skip_count = skip_count + 1 WHERE path = ?1",
                params![path],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Number of tracks matching `search` (all tracks when empty).
    pub fn count(&self, search: &str) -> Result<i64, String> {
        let (from, args) = from_clause(search);
        self.conn
            .query_row(
                &format!("SELECT COUNT(*) {from}"),
                params_from_iter(args),
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())
    }

    /// One page of the songs table.
    pub fn page(
        &self,
        search: &str,
        sorts: &[SortKey],
        offset: i64,
        limit: i64,
    ) -> Result<Vec<TrackRow>, String> {
        let (from, args) = from_clause(search);
        let sql = format!(
            "SELECT {COLS} {from} {} LIMIT {limit} OFFSET {offset}",
            order_by(sorts)
        );
        let mut stmt = self.conn.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(args), row_to_track)
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
    }

    /// File paths from row `offset` to the end, in table order (for "play from here").
    pub fn paths_from(
        &self,
        search: &str,
        sorts: &[SortKey],
        offset: i64,
    ) -> Result<Vec<String>, String> {
        let (from, args) = from_clause(search);
        let sql = format!(
            "SELECT t.path {from} {} LIMIT -1 OFFSET {offset}",
            order_by(sorts)
        );
        let mut stmt = self.conn.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_from_iter(args), |r| r.get(0))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
    }
}

fn row_to_track(r: &Row) -> rusqlite::Result<TrackRow> {
    Ok(TrackRow {
        id: r.get(0)?,
        path: r.get(1)?,
        title: r.get(2)?,
        artist: r.get(3)?,
        album_artist: r.get(4)?,
        album: r.get(5)?,
        genre: r.get(6)?,
        composer: r.get(7)?,
        comment: r.get(8)?,
        grouping: r.get(9)?,
        year: r.get(10)?,
        track_no: r.get(11)?,
        disc_no: r.get(12)?,
        bpm: r.get(13)?,
        duration_ms: r.get(14)?,
        bitrate: r.get(15)?,
        sample_rate: r.get(16)?,
        bit_depth: r.get(17)?,
        channels: r.get(18)?,
        codec: r.get(19)?,
        size: r.get(20)?,
        mtime: r.get(21)?,
        has_art: r.get(22)?,
        rating: r.get(23)?,
        favorite: r.get::<_, i64>(24)? != 0,
        play_count: r.get(25)?,
        skip_count: r.get(26)?,
        last_played: r.get(27)?,
        custom1: r.get(28)?,
        custom2: r.get(29)?,
        custom3: r.get(30)?,
        custom4: r.get(31)?,
        date_added: r.get(32)?,
        position: if r.as_ref().column_count() > 37 {
            r.get::<_, Option<i64>>(37).ok().flatten()
        } else {
            None
        },
        source: r
            .get::<_, Option<String>>(33)
            .ok()
            .flatten()
            .unwrap_or_else(|| "local".into()),
        hidden: r.get::<_, i64>(34).unwrap_or(0) != 0,
        suno_id: r.get::<_, Option<String>>(35).ok().flatten(),
        downloaded: r.get::<_, i64>(36).unwrap_or(0) != 0,
    })
}

/// Turns what the user typed into an FTS5 query where every word is a prefix match, or `None`
/// when it has no searchable words.
pub fn fts_query(search: &str) -> Option<String> {
    let words: Vec<String> = search
        .split_whitespace()
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
        })
        .filter(|w| !w.is_empty())
        .map(|w| format!("\"{w}\"*"))
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

fn from_clause(search: &str) -> (String, Vec<String>) {
    crate::db::browser::library_from_search(search)
}

/// SQL for a sortable column; unknown keys are ignored (the key comes from the UI).
fn sort_expr(key: &str) -> Option<&'static str> {
    Some(match key {
        "title" => "t.title COLLATE NOCASE",
        "artist" => "t.artist COLLATE NOCASE",
        "album_artist" => "t.album_artist COLLATE NOCASE",
        "album" => "t.album COLLATE NOCASE",
        "genre" => "t.genre COLLATE NOCASE",
        "composer" => "t.composer COLLATE NOCASE",
        "comment" => "t.comment COLLATE NOCASE",
        "grouping" => "t.grouping COLLATE NOCASE",
        "year" => "t.year",
        "track_no" => "t.track_no",
        "disc_no" => "t.disc_no",
        "bpm" => "t.bpm",
        "duration" => "t.duration_ms",
        "bitrate" => "t.bitrate",
        "sample_rate" => "t.sample_rate",
        "bit_depth" => "t.bit_depth",
        "channels" => "t.channels",
        "codec" => "t.codec COLLATE NOCASE",
        "size" => "t.size",
        "mtime" => "t.mtime",
        "path" => "t.path COLLATE NOCASE",
        "rating" => "u.rating",
        "favorite" => "COALESCE(u.favorite, 0)",
        "play_count" => "COALESCE(u.play_count, 0)",
        "skip_count" => "COALESCE(u.skip_count, 0)",
        "last_played" => "u.last_played",
        "date_added" => "u.date_added",
        "custom1" => "u.custom1 COLLATE NOCASE",
        "custom2" => "u.custom2 COLLATE NOCASE",
        "custom3" => "u.custom3 COLLATE NOCASE",
        "custom4" => "u.custom4 COLLATE NOCASE",
        _ => return None,
    })
}

/// ORDER BY for the chosen sort keys, then a stable artist/album/disc/track order.
fn order_by(sorts: &[SortKey]) -> String {
    let mut parts: Vec<String> = sorts
        .iter()
        .filter_map(|s| {
            sort_expr(&s.key).map(|e| format!("{e} {}", if s.desc { "DESC" } else { "ASC" }))
        })
        .collect();
    parts.push(
        "t.artist COLLATE NOCASE, t.album COLLATE NOCASE, t.disc_no, t.track_no, t.id".into(),
    );
    format!("ORDER BY {}", parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(path: &str, title: &str, artist: &str, album: &str) -> Track {
        Track {
            path: path.into(),
            mtime: 1,
            size: 1,
            title: Some(title.into()),
            artist: Some(artist.into()),
            album: Some(album.into()),
            genre: Some("Rock".into()),
            ..Track::default()
        }
    }

    fn by(key: &str, desc: bool) -> Vec<SortKey> {
        vec![SortKey {
            key: key.into(),
            desc,
        }]
    }

    fn all(db: &Db) -> Vec<TrackRow> {
        db.page("", &by("path", false), 0, 100).unwrap()
    }

    #[test]
    fn fts_prefix_search_sort_and_updates() {
        let mut db = Db::open_memory().unwrap();
        db.apply(
            &[
                track("/m/1.mp3", "Alpha Song", "The Testers", "First Album"),
                track("/m/2.mp3", "Beta Tune", "Other Band", "Second Album"),
                track("/m/3.mp3", "Alphabet Soup", "Other Band", "Third Album"),
            ],
            &[],
        )
        .unwrap();
        assert_eq!(db.count("").unwrap(), 3);
        assert_eq!(db.count("alph").unwrap(), 2, "prefix match on title");
        assert_eq!(
            db.count("other ban").unwrap(),
            2,
            "all words must match, as prefixes"
        );
        assert_eq!(db.count("testers alp").unwrap(), 1);
        assert_eq!(db.count("zzz").unwrap(), 0);
        assert_eq!(
            db.count("!!!").unwrap(),
            3,
            "no searchable words means no filter"
        );

        let asc = db.page("", &by("title", false), 0, 10).unwrap();
        let titles: Vec<_> = asc.iter().map(|t| t.title.clone().unwrap()).collect();
        assert_eq!(titles, ["Alpha Song", "Alphabet Soup", "Beta Tune"]);
        let desc = db.page("", &by("title", true), 1, 10).unwrap();
        assert_eq!(desc[0].title.as_deref(), Some("Alphabet Soup"));
        assert_eq!(
            db.paths_from("", &by("title", false), 1).unwrap(),
            ["/m/3.mp3", "/m/2.mp3"]
        );

        // An update must re-index, and a delete must drop the track from search.
        db.apply(
            &[track(
                "/m/2.mp3",
                "Gamma Tune",
                "Other Band",
                "Second Album",
            )],
            &[],
        )
        .unwrap();
        assert_eq!(db.count("beta").unwrap(), 0);
        assert_eq!(db.count("gamma").unwrap(), 1);
        db.apply(&[], &["/m/2.mp3".to_string()]).unwrap();
        assert_eq!(db.count("gamma").unwrap(), 0);
        assert_eq!(db.count("").unwrap(), 2);
    }

    #[test]
    fn multi_column_sort() {
        let mut db = Db::open_memory().unwrap();
        let mut a = track("/m/a", "A", "Zed", "One");
        a.genre = Some("Jazz".into());
        let mut b = track("/m/b", "B", "Abe", "Two");
        b.genre = Some("Rock".into());
        let mut c = track("/m/c", "C", "Abe", "One");
        c.genre = Some("Rock".into());
        db.apply(&[a, b, c], &[]).unwrap();
        let sorts = vec![
            SortKey {
                key: "genre".into(),
                desc: true,
            },
            SortKey {
                key: "artist".into(),
                desc: false,
            },
            SortKey {
                key: "album".into(),
                desc: false,
            },
            SortKey {
                key: "nonsense".into(),
                desc: false,
            },
        ];
        let titles: Vec<_> = db
            .page("", &sorts, 0, 10)
            .unwrap()
            .into_iter()
            .map(|t| t.title.unwrap())
            .collect();
        assert_eq!(
            titles,
            ["C", "B", "A"],
            "genre desc, then artist, then album; bad keys ignored"
        );
    }

    #[test]
    fn migrations_are_versioned_and_reopen_cleanly() {
        let path = std::env::temp_dir().join(format!("tunecraft-db-{}.sqlite", std::process::id()));
        {
            let db = Db::open(&path).unwrap();
            let v: i64 = db
                .conn
                .pragma_query_value(None, "user_version", |r| r.get(0))
                .unwrap();
            assert_eq!(v as usize, MIGRATIONS.len());
        }
        Db::open(&path).unwrap(); // reopening must not re-run migrations
        for ext in ["", "-wal", "-shm"] {
            std::fs::remove_file(format!("{}{ext}", path.display())).ok();
        }
    }

    /// A version-1 database (as shipped before) upgrades without losing tracks or search.
    #[test]
    fn migration_2_upgrades_a_v1_database() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap();
        conn.pragma_update(None, "user_version", 1i64).unwrap();
        conn.execute(
            "INSERT INTO tracks (path, mtime, size, title, artist, album) VALUES ('/m/old.mp3', 99, 5, 'Old Song', 'Old Artist', 'Old Album')",
            [],
        )
        .unwrap();

        let db = Db::migrate(conn).unwrap();
        let v: i64 = db
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(v as usize, MIGRATIONS.len());
        assert_eq!(
            db.count("old").unwrap(),
            1,
            "existing track still searchable"
        );
        let row = &all(&db)[0];
        assert_eq!(row.title.as_deref(), Some("Old Song"));
        assert_eq!(row.composer, None);
        assert_eq!((row.rating, row.favorite, row.play_count), (None, false, 0));
        assert!(row.date_added.unwrap() > 0, "first-seen time was recorded");
        assert_eq!(
            row.mtime, 0,
            "files are re-read once to fill the new fields"
        );
        assert_eq!(db.known_files().unwrap()["/m/old.mp3"], (0, 5));

        db.set_custom("/m/old.mp3", 2, Some("secret tag")).unwrap();
        assert_eq!(
            db.count("secret").unwrap(),
            1,
            "custom fields are searchable"
        );
    }

    /// Ratings, favorites, counts and custom fields live outside the file index.
    #[test]
    fn user_data_survives_rescans_and_index_rebuilds() {
        let mut db = Db::open_memory().unwrap();
        let p = "/m/one.mp3";
        let mut t = track(p, "First Title", "Artist", "Album");
        t.seed_rating = Some(80);
        db.apply(&[t.clone()], &[]).unwrap();
        let first = all(&db).remove(0);
        assert_eq!(
            first.rating,
            Some(80),
            "seeded from the file's tag on first import"
        );
        assert!(first.date_added.is_some());

        db.set_rating(p, Some(50)).unwrap(); // user override, half-star capable
        db.set_favorite(p, true).unwrap();
        db.set_custom(p, 1, Some("Road Trip")).unwrap();
        assert_eq!(db.count("road").unwrap(), 1);
        assert!(db.set_rating(p, Some(101)).is_err());
        assert!(db.set_custom(p, 5, Some("x")).is_err());

        let check = |db: &Db, title: &str| {
            let r = all(db).remove(0);
            assert_eq!(r.title.as_deref(), Some(title));
            assert_eq!(r.rating, Some(50), "rating kept");
            assert!(r.favorite, "favorite kept");
            assert_eq!(r.custom1.as_deref(), Some("Road Trip"));
            assert_eq!(r.date_added, first.date_added, "first-seen time kept");
            assert_eq!(
                db.count("road").unwrap(),
                1,
                "custom field still searchable"
            );
        };

        // Rescan: the file changed and its tag now says 100, which must not override the user.
        t.title = Some("Renamed Title".into());
        t.seed_rating = Some(100);
        t.mtime = 2;
        db.apply(&[t.clone()], &[]).unwrap();
        check(&db, "Renamed Title");

        // File removed from disk, then back again.
        db.apply(&[], &[p.to_string()]).unwrap();
        assert_eq!(db.count("").unwrap(), 0);
        db.apply(&[t.clone()], &[]).unwrap();
        check(&db, "Renamed Title");

        // Whole index rebuilt from scratch.
        db.rebuild_index().unwrap();
        assert_eq!(db.count("").unwrap(), 0);
        t.title = Some("Rebuilt Title".into());
        db.apply(&[t], &[]).unwrap();
        check(&db, "Rebuilt Title");
    }

    #[test]
    fn untagged_files_stay_unrated() {
        let mut db = Db::open_memory().unwrap();
        db.apply(&[track("/m/x.mp3", "X", "A", "B")], &[]).unwrap();
        assert_eq!(all(&db)[0].rating, None);
    }
}
