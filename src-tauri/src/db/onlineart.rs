//! Online cover art records. One row per album (same identity as the albums view: album artist
//! else artist, plus album, ignoring case). Like user data it is not part of the file index, so it
//! survives rescans and index rebuilds; the downloaded images are in the app data directory.

use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use super::albums::ALBUM_KEY;
use super::{Db, now_ms};

/// What is known about an album's online cover.
/// Status: "applied" (shown, when the album has no local art), "review" (a likely match waiting
/// for the user), "none" (searched, nothing usable) or "rejected" (the user said no).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OnlineArt {
    pub album_artist: String,
    pub album: String,
    pub provider: String,
    pub status: String,
    /// MusicBrainz release id of the match.
    pub release_id: Option<String>,
    /// MusicBrainz release group id (the image may come from any release in the group).
    pub group_id: Option<String>,
    /// How well the match fits the album, 0 to 1.
    pub confidence: Option<f64>,
    /// Cached image file name inside the "onlineart" folder of the app data directory.
    pub image_file: Option<String>,
    /// JSON text of the match details (the coverart module reads and writes it).
    pub candidates: Option<String>,
    /// "auto" (background job) or "manual" (the user chose it).
    pub source: String,
    pub updated_at: i64,
}

/// An album as the background job sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct JobAlbum {
    pub album_artist: String,
    pub album: String,
    pub year: Option<i64>,
    pub tracks: i64,
    /// Two of its file paths (first and last by name), to look for folder images.
    pub first_path: String,
    pub last_path: String,
}

fn es(e: rusqlite::Error) -> String {
    e.to_string()
}

const COLS: &str = "album_artist, album, provider, status, release_id, group_id, confidence, image_file, candidates, source, updated_at";

fn row(r: &Row) -> rusqlite::Result<OnlineArt> {
    Ok(OnlineArt {
        album_artist: r.get(0)?,
        album: r.get(1)?,
        provider: r.get(2)?,
        status: r.get(3)?,
        release_id: r.get(4)?,
        group_id: r.get(5)?,
        confidence: r.get(6)?,
        image_file: r.get(7)?,
        candidates: r.get(8)?,
        source: r.get(9)?,
        updated_at: r.get(10)?,
    })
}

impl Db {
    pub fn online_art(&self, album_artist: &str, album: &str) -> Result<Option<OnlineArt>, String> {
        self.conn
            .query_row(
                &format!("SELECT {COLS} FROM online_art WHERE album_artist = ?1 AND album = ?2"),
                [album_artist, album],
                row,
            )
            .optional()
            .map_err(es)
    }

    /// Inserts or replaces the record (the "updated_at" field is set here).
    pub fn put_online_art(&self, a: &OnlineArt) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO online_art (album_artist, album, provider, status, release_id, group_id,
                    confidence, image_file, candidates, source, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    a.album_artist,
                    a.album,
                    a.provider,
                    a.status,
                    a.release_id,
                    a.group_id,
                    a.confidence,
                    a.image_file,
                    a.candidates,
                    a.source,
                    now_ms()
                ],
            )
            .map(|_| ())
            .map_err(es)
    }

    /// Changes only the status of an existing record. Returns false when there is none.
    pub fn set_online_art_status(
        &self,
        album_artist: &str,
        album: &str,
        status: &str,
    ) -> Result<bool, String> {
        self.conn
            .execute(
                "UPDATE online_art SET status = ?3, updated_at = ?4 WHERE album_artist = ?1 AND album = ?2",
                params![album_artist, album, status, now_ms()],
            )
            .map(|n| n > 0)
            .map_err(es)
    }

    /// All records with this status, newest first.
    pub fn online_art_with_status(&self, status: &str) -> Result<Vec<OnlineArt>, String> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {COLS} FROM online_art WHERE status = ?1 ORDER BY updated_at DESC, album COLLATE NOCASE"
            ))
            .map_err(es)?;
        let rows = stmt.query_map([status], row).map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    /// Number of records per status: (applied, review, none, rejected).
    pub fn online_art_counts(&self) -> Result<(i64, i64, i64, i64), String> {
        let count = |s: &str| -> Result<i64, String> {
            self.conn
                .query_row(
                    "SELECT COUNT(*) FROM online_art WHERE status = ?1",
                    [s],
                    |r| r.get(0),
                )
                .map_err(es)
        };
        Ok((
            count("applied")?,
            count("review")?,
            count("none")?,
            count("rejected")?,
        ))
    }

    /// Albums that have no embedded picture and no online record yet (or, with "retry_none",
    /// whose earlier search found nothing), in artist order. The caller still has to check for
    /// folder images on disk.
    pub fn albums_for_art_job(&self, retry_none: bool) -> Result<Vec<JobAlbum>, String> {
        let skip = if retry_none {
            "o.status IS NULL OR o.status = 'none'"
        } else {
            "o.status IS NULL"
        };
        let sql = format!(
            "SELECT {ALBUM_KEY}, t.album, MIN(t.year), COUNT(*), MIN(t.path), MAX(t.path)
             FROM tracks t
             LEFT JOIN online_art o ON o.album_artist = {ALBUM_KEY} AND o.album = t.album
             WHERE t.album IS NOT NULL AND t.album <> '' AND ({skip})
             GROUP BY {ALBUM_KEY} COLLATE NOCASE, t.album COLLATE NOCASE
             HAVING MAX(t.has_art) = 0
             ORDER BY {ALBUM_KEY} COLLATE NOCASE, t.album COLLATE NOCASE"
        );
        let mut stmt = self.conn.prepare(&sql).map_err(es)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(JobAlbum {
                    album_artist: r.get(0)?,
                    album: r.get(1)?,
                    year: r.get(2)?,
                    tracks: r.get(3)?,
                    first_path: r.get(4)?,
                    last_path: r.get(5)?,
                })
            })
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    /// Earliest year and number of tracks of an album (for matching it online).
    pub fn album_year_and_tracks(
        &self,
        album_artist: &str,
        album: &str,
    ) -> Result<(Option<i64>, i64), String> {
        self.conn
            .query_row(
                &format!(
                    "SELECT MIN(t.year), COUNT(*) FROM tracks t
                     WHERE {ALBUM_KEY} = ?1 COLLATE NOCASE AND t.album = ?2 COLLATE NOCASE"
                ),
                [album_artist, album],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(es)
    }

    /// Cached image file name of the album's applied online cover, if it has one.
    pub fn applied_online_art_file(
        &self,
        album_artist: &str,
        album: &str,
    ) -> Result<Option<String>, String> {
        self.conn
            .query_row(
                "SELECT image_file FROM online_art WHERE album_artist = ?1 AND album = ?2 AND status = 'applied'",
                [album_artist, album],
                |r| r.get(0),
            )
            .optional()
            .map(Option::flatten)
            .map_err(es)
    }
    /// Album artist (else artist) and album of the track at "path"; None when it is not indexed or
    /// has no album.
    pub fn album_of_path(&self, path: &str) -> Result<Option<(String, String)>, String> {
        self.conn
            .query_row(
                &format!(
                    "SELECT {ALBUM_KEY}, t.album FROM tracks t
                     WHERE t.path = ?1 AND t.album IS NOT NULL AND t.album <> ''"
                ),
                [path],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(es)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Track;

    fn track(path: &str, artist: &str, album: &str, art: bool) -> Track {
        Track {
            path: path.into(),
            mtime: 1,
            size: 1,
            artist: Some(artist.into()),
            album: Some(album.into()),
            year: Some(1999),
            has_art: art,
            ..Track::default()
        }
    }

    fn rec(artist: &str, album: &str, status: &str) -> OnlineArt {
        OnlineArt {
            album_artist: artist.into(),
            album: album.into(),
            provider: "musicbrainz".into(),
            status: status.into(),
            release_id: Some("rel".into()),
            group_id: Some("grp".into()),
            confidence: Some(0.9),
            image_file: Some("mb-grp.jpg".into()),
            candidates: None,
            source: "auto".into(),
            updated_at: 0,
        }
    }

    #[test]
    fn records_round_trip_ignore_case_and_drive_the_job_list() {
        let mut db = Db::open_memory().unwrap();
        db.apply(
            &[
                track("/m/a1.mp3", "Alpha", "One", false),
                track("/m/a2.mp3", "ALPHA", "one", false),
                track("/m/b1.mp3", "Beta", "Two", true),
                track("/m/c1.mp3", "Gamma", "Three", false),
                track("/m/d1.mp3", "Delta", "Four", false),
            ],
            &[],
        )
        .unwrap();
        // Albums with an embedded picture are never listed; the others are, in artist order.
        let all = db.albums_for_art_job(false).unwrap();
        let names: Vec<_> = all.iter().map(|a| a.album.to_lowercase()).collect();
        assert_eq!(names, ["one", "four", "three"]);
        assert_eq!(all[0].tracks, 2);

        // A record (matched without regard to case) takes the album out of the list.
        db.put_online_art(&rec("Gamma", "Three", "applied"))
            .unwrap();
        db.put_online_art(&rec("delta", "FOUR", "none")).unwrap();
        let left: Vec<_> = db
            .albums_for_art_job(false)
            .unwrap()
            .into_iter()
            .map(|a| a.album.to_lowercase())
            .collect();
        assert_eq!(left, ["one"]);
        // "Retry unmatched" brings back the ones that found nothing, and only those.
        let retry: Vec<_> = db
            .albums_for_art_job(true)
            .unwrap()
            .into_iter()
            .map(|a| a.album.to_lowercase())
            .collect();
        assert_eq!(retry, ["one", "four"]);

        assert_eq!(
            db.applied_online_art_file("GAMMA", "three").unwrap(),
            Some("mb-grp.jpg".to_string())
        );
        assert_eq!(db.applied_online_art_file("Delta", "Four").unwrap(), None);
        assert!(
            db.set_online_art_status("Gamma", "Three", "rejected")
                .unwrap()
        );
        assert_eq!(db.applied_online_art_file("Gamma", "Three").unwrap(), None);
        assert!(
            !db.set_online_art_status("Nobody", "Nothing", "rejected")
                .unwrap()
        );
        assert_eq!(db.online_art_counts().unwrap(), (0, 0, 1, 1));
        assert_eq!(db.online_art_with_status("rejected").unwrap().len(), 1);

        // Online records are not part of the file index: a rescan that removes the tracks keeps them.
        db.apply(&[], &["/m/c1.mp3".to_string()]).unwrap();
        assert!(db.online_art("Gamma", "Three").unwrap().is_some());
    }
}
