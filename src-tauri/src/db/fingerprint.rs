//! Acoustic fingerprint rows, lookup cache, review queue and write-back plans.
//!
//! Nothing here writes to a music file. Fingerprints and lookup results live in SQLite so a
//! re-run can skip unchanged files and skip cached AcoustID / MusicBrainz answers.

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::{Db, now_ms};

fn es(e: rusqlite::Error) -> String {
    e.to_string()
}

/// One stored fingerprint.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FingerprintRow {
    pub path: String,
    pub mtime: i64,
    pub size: i64,
    pub hash: Option<String>,
    pub duration_ms: i64,
    pub duration_sec: i64,
    pub fingerprint: String,
    #[serde(skip)]
    pub raw: Vec<u8>,
    pub computed_at: i64,
    pub error: Option<String>,
}

/// Cached AcoustID answer.
#[derive(Debug, Clone)]
pub struct AcoustidCacheRow {
    pub cache_key: String,
    pub response_json: String,
    pub fetched_at: i64,
}

/// Best match and candidates for one path.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FpMatchRow {
    pub path: String,
    pub acoustid: Option<String>,
    pub score: Option<f64>,
    pub recording_mbid: Option<String>,
    pub release_mbid: Option<String>,
    pub candidates_json: String,
    pub metadata_json: Option<String>,
    pub mismatch_json: Option<String>,
    pub looked_up_at: Option<i64>,
}

/// One proposed metadata field.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReviewRow {
    pub id: i64,
    pub path: String,
    pub field: String,
    pub current_value: Option<String>,
    pub proposed_value: Option<String>,
    pub source: Option<String>,
    pub confidence: Option<f64>,
    pub reason: Option<String>,
    pub status: String,
}

/// Saved write-back or art-upgrade plan.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FpPlanRow {
    pub id: String,
    pub created_at: i64,
    pub kind: String,
    pub plan_json: String,
    pub status: String,
    pub tag_plan_id: Option<String>,
    pub batch_id: Option<String>,
}

/// Low-resolution art upgrade offer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ArtOfferRow {
    pub path: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub release_mbid: Option<String>,
    pub available: bool,
    pub preview_path: Option<String>,
    pub status: String,
}

/// Local track that still needs a fingerprint (or whose file changed).
#[derive(Debug, Clone)]
pub struct FingerprintTarget {
    pub path: String,
    pub mtime: i64,
    pub size: i64,
    pub duration_ms: Option<i64>,
}

impl Db {
    /// Local files that have no current fingerprint. Suno cloud rows are skipped.
    pub fn pending_fingerprints(&self) -> Result<Vec<FingerprintTarget>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT t.path, t.mtime, t.size, t.duration_ms
                 FROM tracks t
                 LEFT JOIN fingerprints f ON f.path = t.path
                 WHERE COALESCE(t.source, 'local') = 'local'
                   AND t.path NOT LIKE 'suno://%'
                   AND (f.path IS NULL OR f.mtime != t.mtime OR f.size != t.size)",
            )
            .map_err(es)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(FingerprintTarget {
                    path: r.get(0)?,
                    mtime: r.get(1)?,
                    size: r.get(2)?,
                    duration_ms: r.get(3)?,
                })
            })
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    pub fn fingerprint_of(&self, path: &str) -> Result<Option<FingerprintRow>, String> {
        self.conn
            .query_row(
                "SELECT path, mtime, size, hash, duration_ms, duration_sec, fingerprint, raw,
                        computed_at, error
                 FROM fingerprints WHERE path = ?1",
                [path],
                fingerprint_from_row,
            )
            .optional()
            .map_err(es)
    }

    pub fn list_fingerprints(&self) -> Result<Vec<FingerprintRow>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT path, mtime, size, hash, duration_ms, duration_sec, fingerprint, raw,
                        computed_at, error
                 FROM fingerprints ORDER BY path",
            )
            .map_err(es)?;
        let rows = stmt.query_map([], fingerprint_from_row).map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    pub fn store_fingerprint(&self, row: &FingerprintRow) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO fingerprints
                    (path, mtime, size, hash, duration_ms, duration_sec, fingerprint, raw,
                     computed_at, error)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(path) DO UPDATE SET
                    mtime = ?2, size = ?3, hash = ?4, duration_ms = ?5, duration_sec = ?6,
                    fingerprint = ?7, raw = ?8, computed_at = ?9, error = ?10",
                params![
                    row.path,
                    row.mtime,
                    row.size,
                    row.hash,
                    row.duration_ms,
                    row.duration_sec,
                    row.fingerprint,
                    row.raw,
                    row.computed_at,
                    row.error
                ],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn acoustid_cache_get(&self, key: &str) -> Result<Option<String>, String> {
        self.conn
            .query_row(
                "SELECT response_json FROM acoustid_cache WHERE cache_key = ?1",
                [key],
                |r| r.get(0),
            )
            .optional()
            .map_err(es)
    }

    pub fn acoustid_cache_put(&self, key: &str, json: &str) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO acoustid_cache (cache_key, response_json, fetched_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(cache_key) DO UPDATE SET response_json = ?2, fetched_at = ?3",
                params![key, json, now_ms()],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn mb_cache_get(&self, kind: &str, mbid: &str) -> Result<Option<String>, String> {
        self.conn
            .query_row(
                "SELECT response_json FROM mb_cache WHERE kind = ?1 AND mbid = ?2",
                params![kind, mbid],
                |r| r.get(0),
            )
            .optional()
            .map_err(es)
    }

    pub fn mb_cache_put(&self, kind: &str, mbid: &str, json: &str) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO mb_cache (kind, mbid, response_json, fetched_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(kind, mbid) DO UPDATE SET response_json = ?3, fetched_at = ?4",
                params![kind, mbid, json, now_ms()],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn store_fp_match(&self, row: &FpMatchRow) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO fp_matches
                    (path, acoustid, score, recording_mbid, release_mbid, candidates_json,
                     metadata_json, mismatch_json, looked_up_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(path) DO UPDATE SET
                    acoustid = ?2, score = ?3, recording_mbid = ?4, release_mbid = ?5,
                    candidates_json = ?6, metadata_json = ?7, mismatch_json = ?8, looked_up_at = ?9",
                params![
                    row.path,
                    row.acoustid,
                    row.score,
                    row.recording_mbid,
                    row.release_mbid,
                    row.candidates_json,
                    row.metadata_json,
                    row.mismatch_json,
                    row.looked_up_at
                ],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn fp_match_of(&self, path: &str) -> Result<Option<FpMatchRow>, String> {
        self.conn
            .query_row(
                "SELECT path, acoustid, score, recording_mbid, release_mbid, candidates_json,
                        metadata_json, mismatch_json, looked_up_at
                 FROM fp_matches WHERE path = ?1",
                [path],
                match_from_row,
            )
            .optional()
            .map_err(es)
    }

    pub fn list_fp_matches(&self) -> Result<Vec<FpMatchRow>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT path, acoustid, score, recording_mbid, release_mbid, candidates_json,
                        metadata_json, mismatch_json, looked_up_at
                 FROM fp_matches ORDER BY path",
            )
            .map_err(es)?;
        let rows = stmt.query_map([], match_from_row).map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    pub fn clear_pending_review(&self) -> Result<(), String> {
        self.conn
            .execute("DELETE FROM fp_review WHERE status = 'pending'", [])
            .map(|_| ())
            .map_err(es)
    }

    pub fn upsert_review(&self, row: &ReviewRow) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO fp_review
                    (path, field, current_value, proposed_value, source, confidence, reason, status)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(path, field) DO UPDATE SET
                    current_value = ?3, proposed_value = ?4, source = ?5, confidence = ?6,
                    reason = ?7, status = CASE WHEN fp_review.status = 'pending' THEN ?8 ELSE fp_review.status END",
                params![
                    row.path,
                    row.field,
                    row.current_value,
                    row.proposed_value,
                    row.source,
                    row.confidence,
                    row.reason,
                    row.status
                ],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn list_review(&self, status: Option<&str>) -> Result<Vec<ReviewRow>, String> {
        let sql = if status.is_some() {
            "SELECT id, path, field, current_value, proposed_value, source, confidence, reason, status
             FROM fp_review WHERE status = ?1 ORDER BY path, field"
        } else {
            "SELECT id, path, field, current_value, proposed_value, source, confidence, reason, status
             FROM fp_review ORDER BY path, field"
        };
        let mut stmt = self.conn.prepare(sql).map_err(es)?;
        let map = |r: &rusqlite::Row| {
            Ok(ReviewRow {
                id: r.get(0)?,
                path: r.get(1)?,
                field: r.get(2)?,
                current_value: r.get(3)?,
                proposed_value: r.get(4)?,
                source: r.get(5)?,
                confidence: r.get(6)?,
                reason: r.get(7)?,
                status: r.get(8)?,
            })
        };
        let rows = if let Some(st) = status {
            stmt.query_map([st], map).map_err(es)?
        } else {
            stmt.query_map([], map).map_err(es)?
        };
        rows.collect::<Result<_, _>>().map_err(es)
    }

    pub fn set_review_status(&self, id: i64, status: &str) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE fp_review SET status = ?2 WHERE id = ?1",
                params![id, status],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn accept_review_above(&self, threshold: f64) -> Result<usize, String> {
        self.conn
            .execute(
                "UPDATE fp_review SET status = 'accepted'
                 WHERE status = 'pending' AND COALESCE(confidence, 0) >= ?1",
                [threshold],
            )
            .map_err(es)
    }

    pub fn save_fp_plan(
        &self,
        id: &str,
        kind: &str,
        plan_json: &str,
        tag_plan_id: Option<&str>,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO fp_plans (id, created_at, kind, plan_json, status, tag_plan_id)
                 VALUES (?1, ?2, ?3, ?4, 'planned', ?5)",
                params![id, now_ms(), kind, plan_json, tag_plan_id],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn load_fp_plan(&self, id: &str) -> Result<Option<FpPlanRow>, String> {
        self.conn
            .query_row(
                "SELECT id, created_at, kind, plan_json, status, tag_plan_id, batch_id
                 FROM fp_plans WHERE id = ?1",
                [id],
                |r| {
                    Ok(FpPlanRow {
                        id: r.get(0)?,
                        created_at: r.get(1)?,
                        kind: r.get(2)?,
                        plan_json: r.get(3)?,
                        status: r.get(4)?,
                        tag_plan_id: r.get(5)?,
                        batch_id: r.get(6)?,
                    })
                },
            )
            .optional()
            .map_err(es)
    }

    pub fn mark_fp_plan(
        &self,
        id: &str,
        status: &str,
        batch_id: Option<&str>,
    ) -> Result<(), String> {
        let now = now_ms();
        match status {
            "applied" | "partial" => self.conn.execute(
                "UPDATE fp_plans SET status = ?2, batch_id = ?3, applied_at = ?4 WHERE id = ?1",
                params![id, status, batch_id, now],
            ),
            "undone" => self.conn.execute(
                "UPDATE fp_plans SET status = 'undone', undone_at = ?2 WHERE id = ?1",
                params![id, now],
            ),
            _ => self.conn.execute(
                "UPDATE fp_plans SET status = ?2 WHERE id = ?1",
                params![id, status],
            ),
        }
        .map(|_| ())
        .map_err(es)
    }

    pub fn store_art_offer(&self, row: &ArtOfferRow) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO fp_art_offers
                    (path, width, height, release_mbid, available, preview_path, status)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(path) DO UPDATE SET
                    width = ?2, height = ?3, release_mbid = ?4, available = ?5,
                    preview_path = ?6, status = ?7",
                params![
                    row.path,
                    row.width,
                    row.height,
                    row.release_mbid,
                    row.available as i64,
                    row.preview_path,
                    row.status
                ],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn list_art_offers(&self) -> Result<Vec<ArtOfferRow>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT path, width, height, release_mbid, available, preview_path, status
                 FROM fp_art_offers ORDER BY path",
            )
            .map_err(es)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ArtOfferRow {
                    path: r.get(0)?,
                    width: r.get(1)?,
                    height: r.get(2)?,
                    release_mbid: r.get(3)?,
                    available: r.get::<_, i64>(4)? != 0,
                    preview_path: r.get(5)?,
                    status: r.get(6)?,
                })
            })
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    /// Updates catalog tags in the database only (no file write).
    #[allow(clippy::too_many_arguments)]
    pub fn update_track_tags(
        &self,
        path: &str,
        title: Option<&str>,
        artist: Option<&str>,
        album: Option<&str>,
        album_artist: Option<&str>,
        year: Option<i64>,
        track_no: Option<i64>,
        disc_no: Option<i64>,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE tracks SET
                    title = COALESCE(?2, title),
                    artist = COALESCE(?3, artist),
                    album = COALESCE(?4, album),
                    album_artist = COALESCE(?5, album_artist),
                    year = COALESCE(?6, year),
                    track_no = COALESCE(?7, track_no),
                    disc_no = COALESCE(?8, disc_no)
                 WHERE path = ?1",
                params![
                    path,
                    title,
                    artist,
                    album,
                    album_artist,
                    year,
                    track_no,
                    disc_no
                ],
            )
            .map(|_| ())
            .map_err(es)
    }
}

fn fingerprint_from_row(r: &rusqlite::Row) -> rusqlite::Result<FingerprintRow> {
    Ok(FingerprintRow {
        path: r.get(0)?,
        mtime: r.get(1)?,
        size: r.get(2)?,
        hash: r.get(3)?,
        duration_ms: r.get(4)?,
        duration_sec: r.get(5)?,
        fingerprint: r.get(6)?,
        raw: r.get(7)?,
        computed_at: r.get(8)?,
        error: r.get(9)?,
    })
}

fn match_from_row(r: &rusqlite::Row) -> rusqlite::Result<FpMatchRow> {
    Ok(FpMatchRow {
        path: r.get(0)?,
        acoustid: r.get(1)?,
        score: r.get(2)?,
        recording_mbid: r.get(3)?,
        release_mbid: r.get(4)?,
        candidates_json: r.get(5)?,
        metadata_json: r.get(6)?,
        mismatch_json: r.get(7)?,
        looked_up_at: r.get(8)?,
    })
}

#[cfg(test)]
mod tests {
    use crate::db::Db;

    #[test]
    fn migration_14_adds_fingerprint_tables() {
        let db = Db::open_memory().unwrap();
        let v: i64 = db
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(v, 14);
        db.conn
            .query_row("SELECT COUNT(*) FROM fingerprints", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap();
        db.conn
            .query_row("SELECT COUNT(*) FROM acoustid_cache", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap();
        db.conn
            .query_row("SELECT COUNT(*) FROM fp_review", [], |r| r.get::<_, i64>(0))
            .unwrap();
    }
}
