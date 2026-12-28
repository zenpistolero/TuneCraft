//! Organize / rename / quarantine plans and the undo journal.
//!
//! A plan is stored so apply can require its id. Each disk operation is a row so undo can
//! reverse the batch. User files are never permanently deleted.

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::Db;

fn es(e: rusqlite::Error) -> String {
    e.to_string()
}

/// One library track as the organizer needs it.
#[derive(Debug, Clone)]
pub struct OrganizeTrack {
    pub id: i64,
    pub path: String,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub track_no: Option<i64>,
    pub disc_no: Option<i64>,
    pub year: Option<i64>,
    pub genre: Option<String>,
    pub mtime: i64,
    pub size: i64,
    pub health: Option<String>,
    pub bitrate: Option<i64>,
    pub file_hash: Option<String>,
}

/// Saved organize plan summary.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OrganizePlanRow {
    pub id: String,
    pub created_at: i64,
    pub status: String,
    pub applied_at: Option<i64>,
    pub undone_at: Option<i64>,
}

/// One journaled disk operation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OrganizeOpRow {
    pub seq: i64,
    pub op_type: String,
    pub src_path: Option<String>,
    pub dst_path: Option<String>,
    pub file_hash: Option<String>,
    pub backup_path: Option<String>,
    pub reason: Option<String>,
    pub collision_action: Option<String>,
    pub status: String,
    pub error: Option<String>,
}

/// One quarantined file that has not been restored.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct QuarantineRow {
    pub id: i64,
    pub plan_id: Option<String>,
    pub original_path: String,
    pub quarantine_path: String,
    pub reason: String,
    pub file_hash: Option<String>,
    pub sidecar_json: Option<String>,
    pub quarantined_at: i64,
}

impl Db {
    /// Tracks the organizer can plan, with health and file hash when known.
    pub fn organize_tracks(&self) -> Result<Vec<OrganizeTrack>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT t.id, t.path, t.title, t.artist, t.album_artist, t.album,
                        t.track_no, t.disc_no, t.year, t.genre, t.mtime, t.size, t.health,
                        t.bitrate, h.hash
                 FROM tracks t
                 LEFT JOIN file_hash h ON h.path = t.path
                 ORDER BY t.path",
            )
            .map_err(es)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(OrganizeTrack {
                    id: r.get(0)?,
                    path: r.get(1)?,
                    title: r.get(2)?,
                    artist: r.get(3)?,
                    album_artist: r.get(4)?,
                    album: r.get(5)?,
                    track_no: r.get(6)?,
                    disc_no: r.get(7)?,
                    year: r.get(8)?,
                    genre: r.get(9)?,
                    mtime: r.get(10)?,
                    size: r.get(11)?,
                    health: r.get(12)?,
                    bitrate: r.get(13)?,
                    file_hash: r.get(14)?,
                })
            })
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    pub fn file_hash_of(&self, path: &str) -> Result<Option<String>, String> {
        self.conn
            .query_row("SELECT hash FROM file_hash WHERE path = ?1", [path], |r| {
                r.get(0)
            })
            .optional()
            .map_err(es)
            .map(|v| v.flatten())
    }

    pub fn save_organize_plan(
        &self,
        id: &str,
        created_at: i64,
        plan_json: &str,
        options_json: &str,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO organize_plans (id, created_at, plan_json, options_json, status)
                 VALUES (?1, ?2, ?3, ?4, 'planned')",
                params![id, created_at, plan_json, options_json],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn load_organize_plan(&self, id: &str) -> Result<Option<(String, String, String)>, String> {
        self.conn
            .query_row(
                "SELECT plan_json, options_json, status FROM organize_plans WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(es)
    }

    pub fn list_organize_plans(&self, limit: i64) -> Result<Vec<OrganizePlanRow>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, created_at, status, applied_at, undone_at FROM organize_plans
                 ORDER BY created_at DESC, id DESC LIMIT ?1",
            )
            .map_err(es)?;
        let rows = stmt
            .query_map([limit], |r| {
                Ok(OrganizePlanRow {
                    id: r.get(0)?,
                    created_at: r.get(1)?,
                    status: r.get(2)?,
                    applied_at: r.get(3)?,
                    undone_at: r.get(4)?,
                })
            })
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    pub fn set_organize_plan_status(
        &self,
        id: &str,
        status: &str,
        applied_at: Option<i64>,
        undone_at: Option<i64>,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE organize_plans SET status = ?2,
                    applied_at = COALESCE(?3, applied_at),
                    undone_at = COALESCE(?4, undone_at)
                 WHERE id = ?1",
                params![id, status, applied_at, undone_at],
            )
            .map(|_| ())
            .map_err(es)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn insert_organize_op(
        &self,
        plan_id: &str,
        seq: i64,
        op_type: &str,
        src_path: Option<&str>,
        dst_path: Option<&str>,
        file_hash: Option<&str>,
        reason: Option<&str>,
        collision_action: Option<&str>,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO organize_ops
                    (plan_id, seq, op_type, src_path, dst_path, file_hash, reason, collision_action, status)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'planned')",
                params![
                    plan_id,
                    seq,
                    op_type,
                    src_path,
                    dst_path,
                    file_hash,
                    reason,
                    collision_action
                ],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn organize_ops(&self, plan_id: &str) -> Result<Vec<OrganizeOpRow>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT seq, op_type, src_path, dst_path, file_hash, backup_path, reason,
                        collision_action, status, error
                 FROM organize_ops WHERE plan_id = ?1 ORDER BY seq",
            )
            .map_err(es)?;
        let rows = stmt
            .query_map([plan_id], |r| {
                Ok(OrganizeOpRow {
                    seq: r.get(0)?,
                    op_type: r.get(1)?,
                    src_path: r.get(2)?,
                    dst_path: r.get(3)?,
                    file_hash: r.get(4)?,
                    backup_path: r.get(5)?,
                    reason: r.get(6)?,
                    collision_action: r.get(7)?,
                    status: r.get(8)?,
                    error: r.get(9)?,
                })
            })
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    pub fn update_organize_op(
        &self,
        plan_id: &str,
        seq: i64,
        status: &str,
        backup_path: Option<&str>,
        error: Option<&str>,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE organize_ops SET status = ?3, backup_path = COALESCE(?4, backup_path),
                    error = ?5
                 WHERE plan_id = ?1 AND seq = ?2",
                params![plan_id, seq, status, backup_path, error],
            )
            .map(|_| ())
            .map_err(es)
    }

    /// Moves a track and its path-keyed history from `from` to `to`.
    pub fn remap_track_path(&mut self, from: &str, to: &str) -> Result<(), String> {
        if from == to {
            return Ok(());
        }
        let tx = self.conn.transaction().map_err(es)?;
        let dest_taken: i64 = tx
            .query_row("SELECT COUNT(*) FROM tracks WHERE path = ?1", [to], |r| {
                r.get(0)
            })
            .map_err(es)?;
        if dest_taken > 0 {
            return Err(format!("destination already in the library: {to}"));
        }
        tx.execute(
            "UPDATE tracks SET path = ?2 WHERE path = ?1",
            params![from, to],
        )
        .map_err(es)?;
        tx.execute(
            "UPDATE user_data SET path = ?2 WHERE path = ?1",
            params![from, to],
        )
        .map_err(es)?;
        tx.execute(
            "UPDATE playlist_items SET path = ?2 WHERE path = ?1",
            params![from, to],
        )
        .map_err(es)?;
        tx.execute(
            "UPDATE audio_hash SET path = ?2 WHERE path = ?1",
            params![from, to],
        )
        .map_err(es)?;
        tx.execute(
            "UPDATE file_hash SET path = ?2 WHERE path = ?1",
            params![from, to],
        )
        .map_err(es)?;
        tx.execute(
            "UPDATE scan_problems SET path = ?2 WHERE path = ?1",
            params![from, to],
        )
        .map_err(es)?;
        tx.commit().map_err(es)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn insert_quarantine_item(
        &self,
        plan_id: &str,
        original_path: &str,
        quarantine_path: &str,
        reason: &str,
        file_hash: Option<&str>,
        sidecar_json: Option<&str>,
        quarantined_at: i64,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO quarantine_items
                    (plan_id, original_path, quarantine_path, reason, file_hash, sidecar_json, quarantined_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    plan_id,
                    original_path,
                    quarantine_path,
                    reason,
                    file_hash,
                    sidecar_json,
                    quarantined_at
                ],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn list_quarantine(&self) -> Result<Vec<QuarantineRow>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, plan_id, original_path, quarantine_path, reason, file_hash,
                        sidecar_json, quarantined_at
                 FROM quarantine_items WHERE restored_at IS NULL
                 ORDER BY quarantined_at DESC, id DESC",
            )
            .map_err(es)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(QuarantineRow {
                    id: r.get(0)?,
                    plan_id: r.get(1)?,
                    original_path: r.get(2)?,
                    quarantine_path: r.get(3)?,
                    reason: r.get(4)?,
                    file_hash: r.get(5)?,
                    sidecar_json: r.get(6)?,
                    quarantined_at: r.get(7)?,
                })
            })
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    pub fn quarantine_item(&self, id: i64) -> Result<Option<QuarantineRow>, String> {
        self.conn
            .query_row(
                "SELECT id, plan_id, original_path, quarantine_path, reason, file_hash,
                        sidecar_json, quarantined_at
                 FROM quarantine_items WHERE id = ?1 AND restored_at IS NULL",
                [id],
                |r| {
                    Ok(QuarantineRow {
                        id: r.get(0)?,
                        plan_id: r.get(1)?,
                        original_path: r.get(2)?,
                        quarantine_path: r.get(3)?,
                        reason: r.get(4)?,
                        file_hash: r.get(5)?,
                        sidecar_json: r.get(6)?,
                        quarantined_at: r.get(7)?,
                    })
                },
            )
            .optional()
            .map_err(es)
    }

    pub fn mark_quarantine_restored(&self, id: i64, at: i64) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE quarantine_items SET restored_at = ?2 WHERE id = ?1",
                params![id, at],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn mark_quarantine_restored_path(
        &self,
        quarantine_path: &str,
        at: i64,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE quarantine_items SET restored_at = ?2
                 WHERE quarantine_path = ?1 AND restored_at IS NULL",
                params![quarantine_path, at],
            )
            .map(|_| ())
            .map_err(es)
    }
}
