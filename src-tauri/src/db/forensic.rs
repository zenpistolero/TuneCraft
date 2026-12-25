//! Read-only forensic records: full-file SHA-256 hashes, track health, and duplicate groups.
//!
//! `file_hash` sits beside `audio_hash`. The audio hash ignores tags so moved files keep their
//! history; the file hash changes when any byte changes, so it finds bit-for-bit copies.
//! Nothing here writes to a music file.

use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use super::Db;

fn es(e: rusqlite::Error) -> String {
    e.to_string()
}

/// One file in a duplicate group.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DupFile {
    pub path: String,
    pub size: i64,
    pub bitrate: Option<i64>,
    pub codec: Option<String>,
}

/// Files that share a hash.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DupGroup {
    /// `exact` (same file_hash) or `audio` (same audio_hash).
    pub kind: String,
    pub hash: String,
    pub files: Vec<DupFile>,
    /// Bytes that would be freed by keeping one copy (total minus the largest file).
    pub wasted_bytes: i64,
}

/// Both duplicate reports.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateReport {
    pub exact: Vec<DupGroup>,
    pub audio: Vec<DupGroup>,
    pub exact_wasted_bytes: i64,
    pub audio_wasted_bytes: i64,
}

/// A track the integrity pass still needs to look at.
#[derive(Debug, Clone)]
pub struct IntegrityTarget {
    pub path: String,
    pub mtime: i64,
    pub size: i64,
}

impl Db {
    /// Stores (or replaces) the full-file SHA-256 of `path`.
    pub fn store_file_hash(
        &self,
        path: &str,
        mtime: i64,
        size: i64,
        hash: Option<&str>,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO file_hash (path, mtime, size, hash) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(path) DO UPDATE SET mtime = ?2, size = ?3, hash = ?4",
                params![path, mtime, size, hash],
            )
            .map(|_| ())
            .map_err(es)
    }

    /// Paths whose file hash is missing or stale.
    pub fn pending_file_hashes(&self) -> Result<Vec<IntegrityTarget>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT t.path, t.mtime, t.size FROM tracks t
                 LEFT JOIN file_hash h ON h.path = t.path
                 WHERE h.path IS NULL OR h.mtime <> t.mtime OR h.size <> t.size
                 ORDER BY t.path",
            )
            .map_err(es)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(IntegrityTarget {
                    path: r.get(0)?,
                    mtime: r.get(1)?,
                    size: r.get(2)?,
                })
            })
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    /// Drops file-hash rows whose track is gone.
    pub fn prune_file_hashes(&self) -> Result<(), String> {
        self.conn
            .execute(
                "DELETE FROM file_hash WHERE path NOT IN (SELECT path FROM tracks)",
                [],
            )
            .map(|_| ())
            .map_err(es)
    }

    /// Sets the health mark of one track (`ok`, `truncated`, `corrupt`, `drm`, `unsupported`, `zero_byte`).
    pub fn set_health(&self, path: &str, health: &str) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE tracks SET health = ?2 WHERE path = ?1",
                params![path, health],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn health_of(&self, path: &str) -> Result<Option<String>, String> {
        self.conn
            .query_row("SELECT health FROM tracks WHERE path = ?1", [path], |r| {
                r.get(0)
            })
            .optional()
            .map_err(es)
            .map(|v| v.flatten())
    }

    /// Every indexed track (path, mtime, size) for a deep-decode pass.
    pub fn integrity_targets(&self) -> Result<Vec<IntegrityTarget>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT path, mtime, size FROM tracks ORDER BY path")
            .map_err(es)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(IntegrityTarget {
                    path: r.get(0)?,
                    mtime: r.get(1)?,
                    size: r.get(2)?,
                })
            })
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    /// Adds a problem, joining the reason with any reason already stored for that path.
    pub fn append_problem(&self, path: &str, reason: &str, detail: &str) -> Result<(), String> {
        let existing: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT reason, detail FROM scan_problems WHERE path = ?1",
                [path],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(es)?;
        let (reason, detail) = match existing {
            Some((old_reason, old_detail)) if old_reason.split("; ").any(|r| r == reason) => (
                old_reason,
                if old_detail.is_empty() {
                    detail.to_string()
                } else {
                    old_detail
                },
            ),
            Some((old_reason, old_detail)) => {
                let joined = format!("{old_reason}; {reason}");
                let detail = if old_detail.is_empty() {
                    detail.to_string()
                } else if detail.is_empty() {
                    old_detail
                } else {
                    format!("{old_detail}; {detail}")
                };
                (joined, detail)
            }
            None => (reason.to_string(), detail.to_string()),
        };
        self.conn
            .execute(
                "INSERT INTO scan_problems (path, reason, detail) VALUES (?1, ?2, ?3)
                 ON CONFLICT(path) DO UPDATE SET reason = excluded.reason, detail = excluded.detail",
                params![path, reason, detail],
            )
            .map(|_| ())
            .map_err(es)
    }

    /// Bit-for-bit and audio-identical duplicate groups among files still in the library.
    pub fn duplicate_report(&self) -> Result<DuplicateReport, String> {
        let exact = self.groups_for(
            "exact",
            "SELECT h.hash FROM file_hash h JOIN tracks t ON t.path = h.path
             WHERE h.hash IS NOT NULL
             GROUP BY h.hash HAVING COUNT(*) > 1
             ORDER BY h.hash",
            "SELECT t.path, t.size, t.bitrate, t.codec FROM file_hash h
             JOIN tracks t ON t.path = h.path WHERE h.hash = ?1 ORDER BY t.path",
        )?;
        let audio = self.groups_for(
            "audio",
            "SELECT h.hash FROM audio_hash h JOIN tracks t ON t.path = h.path
             WHERE h.hash IS NOT NULL
             GROUP BY h.hash HAVING COUNT(*) > 1
             ORDER BY h.hash",
            "SELECT t.path, t.size, t.bitrate, t.codec FROM audio_hash h
             JOIN tracks t ON t.path = h.path WHERE h.hash = ?1 ORDER BY t.path",
        )?;
        Ok(DuplicateReport {
            exact_wasted_bytes: exact.iter().map(|g| g.wasted_bytes).sum(),
            audio_wasted_bytes: audio.iter().map(|g| g.wasted_bytes).sum(),
            exact,
            audio,
        })
    }

    fn groups_for(
        &self,
        kind: &str,
        hashes_sql: &str,
        files_sql: &str,
    ) -> Result<Vec<DupGroup>, String> {
        let mut hash_stmt = self.conn.prepare(hashes_sql).map_err(es)?;
        let hashes: Vec<String> = hash_stmt
            .query_map([], |r| r.get(0))
            .map_err(es)?
            .collect::<Result<_, _>>()
            .map_err(es)?;
        let mut file_stmt = self.conn.prepare(files_sql).map_err(es)?;
        let mut groups = Vec::new();
        for hash in hashes {
            let files: Vec<DupFile> = file_stmt
                .query_map([&hash], |r| {
                    Ok(DupFile {
                        path: r.get(0)?,
                        size: r.get(1)?,
                        bitrate: r.get(2)?,
                        codec: r.get(3)?,
                    })
                })
                .map_err(es)?
                .collect::<Result<_, _>>()
                .map_err(es)?;
            if files.len() < 2 {
                continue;
            }
            let total: i64 = files.iter().map(|f| f.size).sum();
            let keep = files.iter().map(|f| f.size).max().unwrap_or(0);
            groups.push(DupGroup {
                kind: kind.to_string(),
                hash,
                wasted_bytes: total - keep,
                files,
            });
        }
        Ok(groups)
    }

    /// Zero-byte tracks still in the index.
    pub fn zero_byte_paths(&self) -> Result<Vec<String>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT path FROM tracks WHERE size = 0 ORDER BY path")
            .map_err(es)?;
        let rows = stmt.query_map([], |r| r.get(0)).map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }
}

/// CSV for duplicate groups (one row per file).
pub fn duplicates_csv(report: &DuplicateReport) -> String {
    let mut out = String::from("kind,hash,path,size,bitrate,codec,wasted_bytes\n");
    for group in report.exact.iter().chain(report.audio.iter()) {
        for file in &group.files {
            out.push_str(&csv_row(&[
                &group.kind,
                &group.hash,
                &file.path,
                &file.size.to_string(),
                &file.bitrate.map(|n| n.to_string()).unwrap_or_default(),
                file.codec.as_deref().unwrap_or(""),
                &group.wasted_bytes.to_string(),
            ]));
        }
    }
    out
}

/// CSV for scan problems.
pub fn problems_csv(rows: &[super::ScanProblem]) -> String {
    let mut out = String::from("path,reason,detail\n");
    for p in rows {
        out.push_str(&csv_row(&[&p.path, &p.reason, &p.detail]));
    }
    out
}

fn csv_row(fields: &[&str]) -> String {
    let mut line = String::new();
    for (i, field) in fields.iter().enumerate() {
        if i > 0 {
            line.push(',');
        }
        if field.contains([',', '"', '\n', '\r']) {
            line.push('"');
            line.push_str(&field.replace('"', "\"\""));
            line.push('"');
        } else {
            line.push_str(field);
        }
    }
    line.push('\n');
    line
}
