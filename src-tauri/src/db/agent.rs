//! Single-track lookups for the local API and the command-line tool.

use rusqlite::OptionalExtension;

use super::{COLS, Db, TrackRow, row_to_track};

impl Db {
    /// One track by its id, with the user's data.
    pub fn track_by_id(&self, id: i64) -> Result<Option<TrackRow>, String> {
        self.one_track("t.id = ?1", rusqlite::params![id])
    }

    /// One track by its file path, with the user's data.
    pub fn track_by_path(&self, path: &str) -> Result<Option<TrackRow>, String> {
        self.one_track("t.path = ?1", rusqlite::params![path])
    }

    /// The tracks for these paths, in the same order (None where a path is not in the library).
    pub fn tracks_by_paths(&self, paths: &[String]) -> Result<Vec<Option<TrackRow>>, String> {
        paths.iter().map(|p| self.track_by_path(p)).collect()
    }

    fn one_track(
        &self,
        filter: &str,
        params: &[&dyn rusqlite::ToSql],
    ) -> Result<Option<TrackRow>, String> {
        let sql = format!(
            "SELECT {COLS} FROM tracks t LEFT JOIN user_data u ON u.path = t.path WHERE {filter}"
        );
        self.conn
            .query_row(&sql, params, row_to_track)
            .optional()
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use crate::db::{Db, Track};

    #[test]
    fn finds_tracks_by_id_and_path() {
        let mut db = Db::open_memory().unwrap();
        db.apply(
            &[Track {
                path: "/m/a.mp3".into(),
                title: Some("A".into()),
                ..Track::default()
            }],
            &[],
        )
        .unwrap();
        let by_path = db.track_by_path("/m/a.mp3").unwrap().unwrap();
        assert_eq!(by_path.title.as_deref(), Some("A"));
        assert_eq!(
            db.track_by_id(by_path.id).unwrap().unwrap().path,
            "/m/a.mp3"
        );
        assert!(db.track_by_id(999).unwrap().is_none());
        let rows = db
            .tracks_by_paths(&["/m/a.mp3".into(), "/nope".into()])
            .unwrap();
        assert!(rows[0].is_some() && rows[1].is_none());
    }
}
