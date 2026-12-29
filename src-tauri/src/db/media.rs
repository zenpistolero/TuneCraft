//! Library queries used by the media server. Hidden tracks and Suno tracks can be left out.
//! Nothing here writes to music files.

use rusqlite::params;

use super::{COLS, Db, TrackRow, row_to_track};

fn es(e: rusqlite::Error) -> String {
    e.to_string()
}

/// album artist, album, track count, year
pub type MediaAlbum = (String, String, i64, Option<i64>);

/// Filters shared by every media-server listing.
#[derive(Debug, Clone, Copy)]
pub struct MediaFilter {
    pub include_hidden: bool,
    pub include_suno: bool,
}

impl MediaFilter {
    fn sql(self) -> String {
        let mut parts = Vec::new();
        if !self.include_hidden {
            parts.push("COALESCE(u.hidden, 0) = 0");
        }
        if !self.include_suno {
            parts.push("COALESCE(t.source, 'local') != 'suno'");
        }
        if parts.is_empty() {
            "1=1".into()
        } else {
            parts.join(" AND ")
        }
    }
}

impl Db {
    /// One track by id, or None when it is missing or filtered out.
    pub fn media_track(&self, id: i64, filter: MediaFilter) -> Result<Option<TrackRow>, String> {
        let sql = format!(
            "SELECT {COLS} FROM tracks t LEFT JOIN user_data u ON u.path = t.path
             WHERE t.id = ?1 AND {}",
            filter.sql()
        );
        let mut stmt = self.conn.prepare(&sql).map_err(es)?;
        let mut rows = stmt.query_map([id], row_to_track).map_err(es)?;
        match rows.next() {
            Some(r) => Ok(Some(r.map_err(es)?)),
            None => Ok(None),
        }
    }

    /// Tracks matching the filter, ordered by title.
    pub fn media_tracks(
        &self,
        filter: MediaFilter,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<TrackRow>, String> {
        let sql = format!(
            "SELECT {COLS} FROM tracks t LEFT JOIN user_data u ON u.path = t.path
             WHERE {} ORDER BY t.title COLLATE NOCASE, t.id LIMIT {limit} OFFSET {offset}",
            filter.sql()
        );
        self.media_query(&sql, [])
    }

    pub fn media_track_count(&self, filter: MediaFilter) -> Result<i64, String> {
        let sql = format!(
            "SELECT COUNT(*) FROM tracks t LEFT JOIN user_data u ON u.path = t.path WHERE {}",
            filter.sql()
        );
        self.conn.query_row(&sql, [], |r| r.get(0)).map_err(es)
    }

    pub fn media_search(
        &self,
        filter: MediaFilter,
        query: &str,
        limit: i64,
    ) -> Result<Vec<TrackRow>, String> {
        let like = format!("%{}%", query.replace(['%', '_'], ""));
        let sql = format!(
            "SELECT {COLS} FROM tracks t LEFT JOIN user_data u ON u.path = t.path
             WHERE {} AND (
                t.title LIKE ?1 COLLATE NOCASE OR t.artist LIKE ?1 COLLATE NOCASE
                OR t.album LIKE ?1 COLLATE NOCASE OR t.genre LIKE ?1 COLLATE NOCASE
             )
             ORDER BY t.title COLLATE NOCASE, t.id LIMIT {limit}",
            filter.sql()
        );
        self.media_query(&sql, params![like])
    }

    pub fn media_artists(&self, filter: MediaFilter) -> Result<Vec<(String, i64)>, String> {
        let sql = format!(
            "SELECT COALESCE(NULLIF(t.album_artist, ''), NULLIF(t.artist, ''), ''), COUNT(*)
             FROM tracks t LEFT JOIN user_data u ON u.path = t.path
             WHERE {}
             GROUP BY 1 COLLATE NOCASE
             ORDER BY 1 COLLATE NOCASE",
            filter.sql()
        );
        let mut stmt = self.conn.prepare(&sql).map_err(es)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    pub fn media_albums(&self, filter: MediaFilter) -> Result<Vec<MediaAlbum>, String> {
        let sql = format!(
            "SELECT COALESCE(NULLIF(t.album_artist, ''), NULLIF(t.artist, ''), ''),
                    COALESCE(t.album, ''), COUNT(*), MIN(t.year)
             FROM tracks t LEFT JOIN user_data u ON u.path = t.path
             WHERE {} AND t.album IS NOT NULL AND t.album <> ''
             GROUP BY 1 COLLATE NOCASE, 2 COLLATE NOCASE
             ORDER BY 1 COLLATE NOCASE, 2 COLLATE NOCASE",
            filter.sql()
        );
        let mut stmt = self.conn.prepare(&sql).map_err(es)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                ))
            })
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    pub fn media_genres(&self, filter: MediaFilter) -> Result<Vec<(String, i64)>, String> {
        let sql = format!(
            "SELECT COALESCE(t.genre, ''), COUNT(*)
             FROM tracks t LEFT JOIN user_data u ON u.path = t.path
             WHERE {}
             GROUP BY 1 COLLATE NOCASE
             ORDER BY 1 COLLATE NOCASE",
            filter.sql()
        );
        let mut stmt = self.conn.prepare(&sql).map_err(es)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    pub fn media_artist_tracks(
        &self,
        filter: MediaFilter,
        artist: &str,
    ) -> Result<Vec<TrackRow>, String> {
        let sql = format!(
            "SELECT {COLS} FROM tracks t LEFT JOIN user_data u ON u.path = t.path
             WHERE {} AND COALESCE(NULLIF(t.album_artist, ''), NULLIF(t.artist, ''), '') = ?1 COLLATE NOCASE
             ORDER BY t.album COLLATE NOCASE, COALESCE(t.disc_no, 1), COALESCE(t.track_no, 9999), t.id",
            filter.sql()
        );
        self.media_query(&sql, params![artist])
    }

    pub fn media_album_tracks(
        &self,
        filter: MediaFilter,
        album_artist: &str,
        album: &str,
    ) -> Result<Vec<TrackRow>, String> {
        let sql = format!(
            "SELECT {COLS} FROM tracks t LEFT JOIN user_data u ON u.path = t.path
             WHERE {} AND COALESCE(NULLIF(t.album_artist, ''), NULLIF(t.artist, ''), '') = ?1 COLLATE NOCASE
               AND COALESCE(t.album, '') = ?2 COLLATE NOCASE
             ORDER BY COALESCE(t.disc_no, 1), COALESCE(t.track_no, 9999), t.id",
            filter.sql()
        );
        self.media_query(&sql, params![album_artist, album])
    }

    pub fn media_genre_tracks(
        &self,
        filter: MediaFilter,
        genre: &str,
    ) -> Result<Vec<TrackRow>, String> {
        let sql = format!(
            "SELECT {COLS} FROM tracks t LEFT JOIN user_data u ON u.path = t.path
             WHERE {} AND COALESCE(t.genre, '') = ?1 COLLATE NOCASE
             ORDER BY t.album COLLATE NOCASE, COALESCE(t.track_no, 9999), t.id",
            filter.sql()
        );
        self.media_query(&sql, params![genre])
    }

    pub fn media_recent(&self, filter: MediaFilter, limit: i64) -> Result<Vec<TrackRow>, String> {
        let sql = format!(
            "SELECT {COLS} FROM tracks t LEFT JOIN user_data u ON u.path = t.path
             WHERE {} ORDER BY COALESCE(u.date_added, 0) DESC, t.id DESC LIMIT {limit}",
            filter.sql()
        );
        self.media_query(&sql, [])
    }

    pub fn media_top_rated(
        &self,
        filter: MediaFilter,
        limit: i64,
    ) -> Result<Vec<TrackRow>, String> {
        let sql = format!(
            "SELECT {COLS} FROM tracks t LEFT JOIN user_data u ON u.path = t.path
             WHERE {} AND u.rating IS NOT NULL AND u.rating > 0
             ORDER BY u.rating DESC, t.title COLLATE NOCASE LIMIT {limit}",
            filter.sql()
        );
        self.media_query(&sql, [])
    }

    pub fn media_random(&self, filter: MediaFilter, limit: i64) -> Result<Vec<TrackRow>, String> {
        let sql = format!(
            "SELECT {COLS} FROM tracks t LEFT JOIN user_data u ON u.path = t.path
             WHERE {} ORDER BY RANDOM() LIMIT {limit}",
            filter.sql()
        );
        self.media_query(&sql, [])
    }

    pub fn media_starred(&self, filter: MediaFilter) -> Result<Vec<TrackRow>, String> {
        let sql = format!(
            "SELECT {COLS} FROM tracks t LEFT JOIN user_data u ON u.path = t.path
             WHERE {} AND COALESCE(u.favorite, 0) = 1
             ORDER BY t.title COLLATE NOCASE, t.id",
            filter.sql()
        );
        self.media_query(&sql, [])
    }

    pub fn media_suno_tracks(&self, filter: MediaFilter) -> Result<Vec<TrackRow>, String> {
        if !filter.include_suno {
            return Ok(Vec::new());
        }
        let sql = format!(
            "SELECT {COLS} FROM tracks t LEFT JOIN user_data u ON u.path = t.path
             WHERE {} AND COALESCE(t.source, 'local') = 'suno'
             ORDER BY t.title COLLATE NOCASE, t.id",
            filter.sql()
        );
        self.media_query(&sql, [])
    }

    pub fn media_playlist_tracks(
        &self,
        filter: MediaFilter,
        playlist_id: i64,
    ) -> Result<Vec<TrackRow>, String> {
        let rows = self.source_page(&super::Source::Playlist { id: playlist_id }, 0, 100_000)?;
        Ok(rows
            .into_iter()
            .filter(|t| self.media_keep(t, filter))
            .collect())
    }

    fn media_keep(&self, t: &TrackRow, filter: MediaFilter) -> bool {
        if !filter.include_hidden && t.hidden {
            return false;
        }
        if !filter.include_suno && t.source == "suno" {
            return false;
        }
        true
    }

    fn media_query(&self, sql: &str, args: impl rusqlite::Params) -> Result<Vec<TrackRow>, String> {
        let mut stmt = self.conn.prepare(sql).map_err(es)?;
        let rows = stmt.query_map(args, row_to_track).map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }
}
