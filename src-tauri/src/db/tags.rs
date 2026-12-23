//! Tag-edit plans, applied batches and the undo journal.
//!
//! A plan is stored so apply can require its id. Before a file is changed, the prior tags and
//! embedded pictures are written here. User data (ratings, counts, playlists, audio hashes) is
//! never stored in this journal because tag writes do not touch it.

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::Db;

fn es(e: rusqlite::Error) -> String {
    e.to_string()
}

/// One row of the tag-edit history.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TagBatchRow {
    pub id: String,
    pub plan_id: Option<String>,
    pub created_at: i64,
    pub summary: String,
    pub status: String,
    pub track_count: i64,
}

/// Prior file state kept so a batch can be undone.
#[derive(Debug, Clone)]
pub struct UndoRow {
    pub path: String,
    pub prior_json: String,
    pub prior_pictures: Option<Vec<u8>>,
}

impl Db {
    /// Scan-problem reason for a path, if the last scan recorded one.
    pub fn scan_problem_reason(&self, path: &str) -> Result<Option<String>, String> {
        self.conn
            .query_row(
                "SELECT reason FROM scan_problems WHERE path = ?1",
                [path],
                |r| r.get(0),
            )
            .optional()
            .map_err(es)
    }

    /// Tracks for these ids, in the given order. Missing ids are an error.
    pub fn tracks_by_ids(&self, ids: &[i64]) -> Result<Vec<super::TrackRow>, String> {
        ids.iter()
            .map(|id| {
                self.track_by_id(*id)?
                    .ok_or_else(|| format!("no track with id {id}"))
            })
            .collect()
    }

    /// After a tag write the file's mtime and size change, but the audio hash does not. Keep the
    /// stored hash and only refresh the stamp so the background pass does not rehash.
    pub fn touch_audio_hash(&self, path: &str, mtime: i64, size: i64) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE audio_hash SET mtime = ?2, size = ?3 WHERE path = ?1",
                params![path, mtime, size],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn save_tag_plan(&self, id: &str, created_at: i64, plan_json: &str) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO tag_plans (id, created_at, plan_json, applied) VALUES (?1, ?2, ?3, 0)",
                params![id, created_at, plan_json],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn load_tag_plan(&self, id: &str) -> Result<Option<(String, bool)>, String> {
        self.conn
            .query_row(
                "SELECT plan_json, applied FROM tag_plans WHERE id = ?1",
                [id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? != 0)),
            )
            .optional()
            .map_err(es)
    }

    pub fn mark_tag_plan_applied(&self, id: &str) -> Result<(), String> {
        self.conn
            .execute("UPDATE tag_plans SET applied = 1 WHERE id = ?1", [id])
            .map(|_| ())
            .map_err(es)
    }

    pub fn insert_tag_batch(
        &self,
        id: &str,
        plan_id: &str,
        created_at: i64,
        summary: &str,
        track_count: i64,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO tag_batches (id, plan_id, created_at, summary, status, track_count)
                 VALUES (?1, ?2, ?3, ?4, 'applied', ?5)",
                params![id, plan_id, created_at, summary, track_count],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn insert_tag_undo(
        &self,
        batch_id: &str,
        path: &str,
        prior_json: &str,
        pictures: Option<&[u8]>,
        pictures_hash: Option<&str>,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO tag_undo (batch_id, path, prior_json, prior_pictures, prior_pictures_hash)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![batch_id, path, prior_json, pictures, pictures_hash],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn tag_batch(&self, id: &str) -> Result<Option<TagBatchRow>, String> {
        self.conn
            .query_row(
                "SELECT id, plan_id, created_at, summary, status, track_count FROM tag_batches WHERE id = ?1",
                [id],
                row_batch,
            )
            .optional()
            .map_err(es)
    }

    pub fn latest_applied_batch(&self) -> Result<Option<TagBatchRow>, String> {
        self.conn
            .query_row(
                "SELECT id, plan_id, created_at, summary, status, track_count FROM tag_batches
                 WHERE status = 'applied' ORDER BY created_at DESC, id DESC LIMIT 1",
                [],
                row_batch,
            )
            .optional()
            .map_err(es)
    }

    pub fn tag_history(&self, limit: i64) -> Result<Vec<TagBatchRow>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, plan_id, created_at, summary, status, track_count FROM tag_batches
                 ORDER BY created_at DESC, id DESC LIMIT ?1",
            )
            .map_err(es)?;
        let rows = stmt.query_map([limit], row_batch).map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    pub fn tag_undo_rows(&self, batch_id: &str) -> Result<Vec<UndoRow>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT path, prior_json, prior_pictures FROM tag_undo WHERE batch_id = ?1 ORDER BY path",
            )
            .map_err(es)?;
        let rows = stmt
            .query_map([batch_id], |r| {
                Ok(UndoRow {
                    path: r.get(0)?,
                    prior_json: r.get(1)?,
                    prior_pictures: r.get(2)?,
                })
            })
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    pub fn update_tag_batch(
        &self,
        id: &str,
        summary: &str,
        track_count: i64,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE tag_batches SET summary = ?2, track_count = ?3 WHERE id = ?1",
                params![id, summary, track_count],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn mark_tag_batch_undone(&self, id: &str) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE tag_batches SET status = 'undone' WHERE id = ?1",
                [id],
            )
            .map(|_| ())
            .map_err(es)
    }
}

fn row_batch(r: &rusqlite::Row) -> rusqlite::Result<TagBatchRow> {
    Ok(TagBatchRow {
        id: r.get(0)?,
        plan_id: r.get(1)?,
        created_at: r.get(2)?,
        summary: r.get(3)?,
        status: r.get(4)?,
        track_count: r.get(5)?,
    })
}
