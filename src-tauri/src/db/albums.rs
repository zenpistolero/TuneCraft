//! Albums: tracks grouped by album artist (or the artist when there is none) plus album name,
//! compared without regard to case. Tracks without an album name are not part of any album.

use rusqlite::params_from_iter;
use serde::Serialize;

use super::{Db, from_clause};

/// SQL for the artist half of an album's identity.
/// Album identity: album artist, else artist, else empty. A generated column (see the migration
/// that adds `album_key`) so lookups can use `tracks_album_lookup` instead of an expression.
pub(super) const ALBUM_KEY: &str = "t.album_key";

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AlbumRow {
    /// Album artist, else artist; empty when the files have neither.
    pub album_artist: String,
    pub album: String,
    pub tracks: i64,
    pub year: Option<i64>,
    pub duration_ms: i64,
    /// Some track has an embedded picture (a folder image may still exist when this is false).
    pub has_art: bool,
    /// When the newest track was first seen.
    pub date_added: Option<i64>,
}

/// What the cover finder needs to know about one track of an album.
#[derive(Debug, Clone, PartialEq)]
pub struct ArtSource {
    pub path: String,
    pub mtime: i64,
    pub size: i64,
    pub has_art: bool,
}

fn es(e: rusqlite::Error) -> String {
    e.to_string()
}

fn albums_from(search: &str) -> (String, Vec<String>) {
    let (from, args) = from_clause(search);
    let has_album = "t.album IS NOT NULL AND t.album <> ''";
    let clause = if from.contains(" WHERE ") {
        format!("{from} AND {has_album}")
    } else {
        format!("{from} WHERE {has_album}")
    };
    (clause, args)
}

fn group_by() -> String {
    format!("GROUP BY {ALBUM_KEY} COLLATE NOCASE, t.album COLLATE NOCASE")
}

impl Db {
    /// Number of albums with a track matching "search" (all albums when empty).
    pub fn album_count(&self, search: &str) -> Result<i64, String> {
        let (from, args) = albums_from(search);
        self.conn
            .query_row(
                &format!("SELECT COUNT(*) FROM (SELECT 1 {from} {})", group_by()),
                params_from_iter(args),
                |r| r.get(0),
            )
            .map_err(es)
    }

    /// One page of albums. Sort: "artist" (default), "album", "year" or "recent" (newest first).
    pub fn albums(
        &self,
        search: &str,
        sort: &str,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<AlbumRow>, String> {
        let (from, args) = albums_from(search);
        let order = match sort {
            "album" => format!("t.album COLLATE NOCASE, {ALBUM_KEY} COLLATE NOCASE"),
            "year" => format!(
                "MIN(t.year) IS NULL, MIN(t.year), {ALBUM_KEY} COLLATE NOCASE, t.album COLLATE NOCASE"
            ),
            "recent" => "MAX(u.date_added) DESC, t.album COLLATE NOCASE".to_string(),
            _ => format!("{ALBUM_KEY} COLLATE NOCASE, MIN(t.year), t.album COLLATE NOCASE"),
        };
        let sql = format!(
            "SELECT {ALBUM_KEY}, t.album, COUNT(*), MIN(t.year), COALESCE(SUM(t.duration_ms), 0),
                    MAX(t.has_art), MAX(u.date_added)
             {from} {} ORDER BY {order} LIMIT {limit} OFFSET {offset}",
            group_by()
        );
        let mut stmt = self.conn.prepare(&sql).map_err(es)?;
        let rows = stmt
            .query_map(params_from_iter(args), |r| {
                Ok(AlbumRow {
                    album_artist: r.get(0)?,
                    album: r.get(1)?,
                    tracks: r.get(2)?,
                    year: r.get(3)?,
                    duration_ms: r.get(4)?,
                    has_art: r.get::<_, i64>(5)? != 0,
                    date_added: r.get(6)?,
                })
            })
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    /// The tracks of one album in disc and track order, for finding its cover.
    pub fn album_art_sources(
        &self,
        album_artist: &str,
        album: &str,
    ) -> Result<Vec<ArtSource>, String> {
        let sql = format!(
            "SELECT t.path, t.mtime, t.size, t.has_art FROM tracks t
             WHERE {ALBUM_KEY} = ?1 COLLATE NOCASE AND t.album = ?2 COLLATE NOCASE
             ORDER BY COALESCE(t.disc_no, 1), COALESCE(t.track_no, 9999), t.path COLLATE NOCASE"
        );
        let mut stmt = self.conn.prepare(&sql).map_err(es)?;
        let rows = stmt
            .query_map([album_artist, album], |r| {
                Ok(ArtSource {
                    path: r.get(0)?,
                    mtime: r.get(1)?,
                    size: r.get(2)?,
                    has_art: r.get::<_, i64>(3)? != 0,
                })
            })
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    /// Every album's tracks in play order, from one query. The groups match
    /// [`Db::album_art_sources`] (same rows, same order) so a full art pass does not look each
    /// album up on its own.
    pub fn all_album_art_sources(&self) -> Result<Vec<(String, String, Vec<ArtSource>)>, String> {
        let sql = format!(
            "SELECT {ALBUM_KEY}, t.album, t.path, t.mtime, t.size, t.has_art FROM tracks t
             WHERE t.album IS NOT NULL AND t.album <> ''
             ORDER BY {ALBUM_KEY} COLLATE NOCASE, t.album COLLATE NOCASE,
                      COALESCE(t.disc_no, 1), COALESCE(t.track_no, 9999), t.path COLLATE NOCASE"
        );
        let mut stmt = self.conn.prepare(&sql).map_err(es)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    ArtSource {
                        path: r.get(2)?,
                        mtime: r.get(3)?,
                        size: r.get(4)?,
                        has_art: r.get::<_, i64>(5)? != 0,
                    },
                ))
            })
            .map_err(es)?;
        let mut out: Vec<(String, String, Vec<ArtSource>)> = Vec::new();
        for row in rows {
            let (artist, album, source) = row.map_err(es)?;
            if out.last().is_some_and(|(a, b, _)| {
                a.eq_ignore_ascii_case(&artist) && b.eq_ignore_ascii_case(&album)
            }) {
                out.last_mut().unwrap().2.push(source);
            } else {
                out.push((artist, album, vec![source]));
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{SortKey, Source, Track};

    fn t(
        path: &str,
        artist: &str,
        album_artist: Option<&str>,
        album: Option<&str>,
        disc: i64,
        no: i64,
        year: i64,
    ) -> Track {
        Track {
            path: path.into(),
            mtime: 1,
            size: 1,
            title: Some(path.into()),
            artist: Some(artist.into()),
            album_artist: album_artist.map(Into::into),
            album: album.map(Into::into),
            disc_no: Some(disc),
            track_no: Some(no),
            year: Some(year),
            has_art: path.ends_with("art.mp3"),
            duration_ms: Some(1000),
            ..Track::default()
        }
    }

    #[test]
    fn albums_group_by_album_artist_then_artist_and_ignore_case() {
        let mut db = Db::open_memory().unwrap();
        db.apply(
            &[
                // A compilation: different artists, one album artist.
                t(
                    "/m/c2.mp3",
                    "Band B",
                    Some("Various"),
                    Some("Mix"),
                    1,
                    2,
                    2001,
                ),
                t(
                    "/m/c1.mp3",
                    "Band A",
                    Some("Various"),
                    Some("Mix"),
                    1,
                    1,
                    2001,
                ),
                // No album artist: falls back to the artist; case differences do not split it.
                t("/m/s2.mp3", "Solo", None, Some("one"), 1, 2, 1999),
                t("/m/s1art.mp3", "SOLO", None, Some("One"), 1, 1, 1999),
                // Two discs: disc order comes before track order.
                t(
                    "/m/d2t1.mp3",
                    "Duo",
                    Some("Duo"),
                    Some("Double"),
                    2,
                    1,
                    2010,
                ),
                t(
                    "/m/d1t9.mp3",
                    "Duo",
                    Some("Duo"),
                    Some("Double"),
                    1,
                    9,
                    2010,
                ),
                // No album: not part of any album.
                t("/m/loose.mp3", "Loner", None, None, 1, 1, 2020),
            ],
            &[],
        )
        .unwrap();
        assert_eq!(db.album_count("").unwrap(), 3);
        let albums = db.albums("", "artist", 0, 10).unwrap();
        let names: Vec<_> = albums
            .iter()
            .map(|a| (a.album_artist.to_lowercase(), a.tracks))
            .collect();
        assert_eq!(
            names,
            [
                ("duo".to_string(), 2),
                ("solo".to_string(), 2),
                ("various".to_string(), 2)
            ]
        );
        assert!(
            albums[1].has_art,
            "one of Solo's tracks has an embedded picture"
        );
        assert!(!albums[0].has_art);
        assert_eq!(albums[1].duration_ms, 2000);

        // Search narrows the albums to those with matching tracks.
        assert_eq!(db.album_count("band a").unwrap(), 1);
        assert_eq!(
            db.albums("double", "album", 0, 10).unwrap()[0].album,
            "Double"
        );
        assert_eq!(
            db.albums("", "year", 0, 10).unwrap()[0]
                .album
                .to_lowercase(),
            "one",
            "oldest first"
        );

        // The album as a source: disc then track order, matched without regard to case.
        let source = Source::Album {
            album_artist: "duo".into(),
            album: "DOUBLE".into(),
        };
        assert_eq!(db.source_count(&source).unwrap(), 2);
        let rows = db.source_page(&source, 0, 10).unwrap();
        assert_eq!(rows[0].path, "/m/d1t9.mp3");
        assert_eq!(rows[1].path, "/m/d2t1.mp3");
        assert_eq!(db.source_paths_from(&source, 1).unwrap(), ["/m/d2t1.mp3"]);

        // Cover art sources come in play order.
        let art = db.album_art_sources("Solo", "One").unwrap();
        assert_eq!(art.len(), 2);
        assert!(art[0].has_art, "track 1 has the picture");

        // The library source still works with sorts (and gives no playlist position).
        let lib = Source::Library {
            search: String::new(),
            sorts: vec![SortKey {
                key: "path".into(),
                desc: false,
            }],
            genres: vec![],
            artists: vec![],
            albums: vec![],
            show_hidden: false,
            hidden_only: false,
            source: String::new(),
        };
        assert_eq!(db.source_count(&lib).unwrap(), 7);
        assert_eq!(db.source_page(&lib, 0, 1).unwrap()[0].position, None);

        // One grouped query matches the per-album lookup.
        let bulk = db.all_album_art_sources().unwrap();
        assert_eq!(bulk.len(), 3);
        let solo = bulk
            .iter()
            .find(|(a, _, _)| a.eq_ignore_ascii_case("solo"))
            .unwrap();
        assert_eq!(solo.2.len(), art.len());
        assert_eq!(solo.2[0].path, art[0].path);
    }

    #[test]
    fn album_lookups_use_the_index() {
        let db = Db::open_memory().unwrap();
        let sql = format!(
            "EXPLAIN QUERY PLAN
             SELECT t.path FROM tracks t
             WHERE {ALBUM_KEY} = ?1 COLLATE NOCASE AND t.album = ?2 COLLATE NOCASE"
        );
        let mut stmt = db.conn.prepare(&sql).unwrap();
        let plan: Vec<String> = stmt
            .query_map(["Solo", "One"], |r| r.get(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let plan = plan.join("\n");
        assert!(
            plan.contains("tracks_album_lookup"),
            "album lookup should use the index, plan was: {plan}"
        );
    }

    #[test]
    fn many_album_lookups_stay_quick() {
        let mut db = Db::open_memory().unwrap();
        let albums = 300;
        let per = 6;
        let mut tracks = Vec::with_capacity(albums * per);
        for album in 0..albums {
            for track in 0..per {
                tracks.push(Track {
                    path: format!("/music/{album}/{track}.mp3"),
                    mtime: 1,
                    size: 1,
                    artist: Some(format!("Artist {album}")),
                    album: Some(format!("Album {album}")),
                    track_no: Some(track as i64),
                    has_art: track == 0,
                    ..Track::default()
                });
            }
        }
        db.apply(&tracks, &[]).unwrap();
        let started = std::time::Instant::now();
        for album in 0..albums {
            let rows = db
                .album_art_sources(&format!("Artist {album}"), &format!("Album {album}"))
                .unwrap();
            assert_eq!(rows.len(), per);
        }
        let elapsed = started.elapsed();
        assert!(
            elapsed.as_millis() < 2_000,
            "{albums} album lookups took {elapsed:?}; an unindexed scan of the whole table each time is much slower"
        );
        let bulk = db.all_album_art_sources().unwrap();
        assert_eq!(bulk.len(), albums);
    }
}
