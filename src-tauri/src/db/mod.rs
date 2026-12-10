//! SQLite storage: the track index and its full-text search.
//!
//! The database is a rebuildable cache of the music files (see docs/FORMATS.md). It lives in the
//! app data directory, never in the music folder. Schema changes are numbered migrations tracked
//! with `PRAGMA user_version`.

use std::collections::HashMap;
use std::path::Path;

use rusqlite::{Connection, Row, params, params_from_iter};
use serde::Serialize;

/// Migration N (0-based) upgrades the schema from version N to N+1. Never edit one that has
/// shipped; add a new one.
const MIGRATIONS: &[&str] = &["CREATE TABLE tracks (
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
    END;"];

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
    pub duration_ms: Option<i64>,
    pub codec: Option<String>,
    pub sample_rate: Option<i64>,
    pub bitrate: Option<i64>,
    pub has_art: bool,
}

/// A stored track as shown in the songs table.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TrackRow {
    pub id: i64,
    pub path: String,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub duration_ms: Option<i64>,
}

pub struct Db {
    conn: Connection,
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

    /// Path -> (mtime, size) for every stored track, used to skip unchanged files.
    pub fn known_files(&self) -> Result<HashMap<String, (i64, i64)>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT path, mtime, size FROM tracks")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?))))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
    }

    /// Inserts or updates tracks and deletes the given paths, in one transaction.
    pub fn apply(&mut self, upserts: &[Track], remove: &[String]) -> Result<(), String> {
        let tx = self.conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut up = tx
                .prepare_cached(
                    "INSERT INTO tracks (path, mtime, size, title, artist, album_artist, album,
                        track_no, disc_no, year, genre, duration_ms, codec, sample_rate, bitrate, has_art)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)
                     ON CONFLICT(path) DO UPDATE SET
                        mtime=?2, size=?3, title=?4, artist=?5, album_artist=?6, album=?7,
                        track_no=?8, disc_no=?9, year=?10, genre=?11, duration_ms=?12,
                        codec=?13, sample_rate=?14, bitrate=?15, has_art=?16",
                )
                .map_err(|e| e.to_string())?;
            for t in upserts {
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
                    t.duration_ms,
                    t.codec,
                    t.sample_rate,
                    t.bitrate,
                    t.has_art
                ])
                .map_err(|e| e.to_string())?;
            }
            let mut del = tx
                .prepare_cached("DELETE FROM tracks WHERE path = ?1")
                .map_err(|e| e.to_string())?;
            for p in remove {
                del.execute([p]).map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())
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
        sort: &str,
        desc: bool,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<TrackRow>, String> {
        let (from, args) = from_clause(search);
        let sql = format!(
            "SELECT t.id, t.path, t.title, t.artist, t.album, t.genre, t.duration_ms {from}
             {} LIMIT {limit} OFFSET {offset}",
            order_by(sort, desc)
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
        sort: &str,
        desc: bool,
        offset: i64,
    ) -> Result<Vec<String>, String> {
        let (from, args) = from_clause(search);
        let sql = format!(
            "SELECT t.path {from} {} LIMIT -1 OFFSET {offset}",
            order_by(sort, desc)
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
        album: r.get(4)?,
        genre: r.get(5)?,
        duration_ms: r.get(6)?,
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

fn from_clause(search: &str) -> (&'static str, Vec<String>) {
    match fts_query(search) {
        Some(q) => (
            "FROM tracks t JOIN tracks_fts ON tracks_fts.rowid = t.id WHERE tracks_fts MATCH ?1",
            vec![q],
        ),
        None => ("FROM tracks t", vec![]),
    }
}

fn order_by(sort: &str, desc: bool) -> String {
    let col = match sort {
        "title" => "t.title COLLATE NOCASE",
        "artist" => "t.artist COLLATE NOCASE",
        "album" => "t.album COLLATE NOCASE",
        "genre" => "t.genre COLLATE NOCASE",
        "duration" => "t.duration_ms",
        _ => "t.path COLLATE NOCASE",
    };
    let dir = if desc { "DESC" } else { "ASC" };
    format!(
        "ORDER BY {col} {dir}, t.artist COLLATE NOCASE, t.album COLLATE NOCASE, t.disc_no, t.track_no, t.id"
    )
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

        let asc = db.page("", "title", false, 0, 10).unwrap();
        let titles: Vec<_> = asc.iter().map(|t| t.title.clone().unwrap()).collect();
        assert_eq!(titles, ["Alpha Song", "Alphabet Soup", "Beta Tune"]);
        let desc = db.page("", "title", true, 1, 10).unwrap();
        assert_eq!(desc[0].title.as_deref(), Some("Alphabet Soup"));
        assert_eq!(
            db.paths_from("", "title", false, 1).unwrap(),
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
}
