//! Files the scanner skipped or only partly read.
//!
//! One row per path. The reason is a short phrase (several can be joined with "; " when a file
//! has more than one). Rows live with the file index: a rescan replaces them for files it
//! re-reads and drops them when the file is gone. User data is untouched. Nothing here writes
//! to a music file.

use std::collections::HashSet;
use std::path::Path;

use rusqlite::params;
use serde::Serialize;

use super::Db;

/// One skipped or problem file from the last scan that looked at it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScanProblem {
    pub path: String,
    /// "unreadable or corrupt", "unsupported format", "wrong extension", "DRM-protected",
    /// "tags salvaged or partial", or several of those joined with "; ".
    pub reason: String,
    /// A short explanation. Empty when the reason says enough.
    pub detail: String,
}

/// What a scan should do to the problem list, applied in the same transaction as the track index.
pub struct ProblemSync {
    /// Only paths inside this folder are added or removed.
    pub root: std::path::PathBuf,
    /// Every file the scan saw (audio and unsupported extensions).
    pub seen: HashSet<String>,
    /// Paths whose problem row should be replaced by `problems` (files re-read this scan).
    pub replace: Vec<String>,
    pub problems: Vec<ScanProblem>,
}

impl Db {
    pub(super) fn sync_problems(
        tx: &rusqlite::Transaction<'_>,
        sync: &ProblemSync,
    ) -> Result<(), String> {
        let existing: Vec<String> = {
            let mut stmt = tx
                .prepare("SELECT path FROM scan_problems")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| r.get(0))
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<_, _>>().map_err(|e| e.to_string())?
        };
        let mut del = tx
            .prepare("DELETE FROM scan_problems WHERE path = ?1")
            .map_err(|e| e.to_string())?;
        for path in &existing {
            let gone = Path::new(path).starts_with(&sync.root) && !sync.seen.contains(path);
            if gone {
                del.execute([path]).map_err(|e| e.to_string())?;
            }
        }
        for path in &sync.replace {
            del.execute([path]).map_err(|e| e.to_string())?;
        }
        drop(del);
        let mut ins = tx
            .prepare(
                "INSERT INTO scan_problems (path, reason, detail) VALUES (?1, ?2, ?3)
                 ON CONFLICT(path) DO UPDATE SET reason = excluded.reason, detail = excluded.detail",
            )
            .map_err(|e| e.to_string())?;
        for p in &sync.problems {
            ins.execute(params![p.path, p.reason, p.detail])
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Problem files, path order. `reason` keeps only rows whose reason contains that phrase
    /// (empty keeps all).
    pub fn scan_problems(
        &self,
        reason: &str,
        offset: i64,
        limit: i64,
    ) -> Result<Vec<ScanProblem>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT path, reason, detail FROM scan_problems
                 WHERE ?1 = '' OR instr(reason, ?1) > 0
                 ORDER BY path COLLATE NOCASE
                 LIMIT ?3 OFFSET ?2",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![reason, offset, limit], |r| {
                Ok(ScanProblem {
                    path: r.get(0)?,
                    reason: r.get(1)?,
                    detail: r.get(2)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
    }

    /// How many problem files there are. `reason` filters the same way as [`Db::scan_problems`].
    pub fn scan_problem_count(&self, reason: &str) -> Result<i64, String> {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM scan_problems WHERE ?1 = '' OR instr(reason, ?1) > 0",
                [reason],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())
    }

    /// The problem list as text, one file per line: reason, path, detail, separated by tabs.
    pub fn scan_problems_text(&self) -> Result<String, String> {
        let rows = self.scan_problems("", 0, 100_000)?;
        let mut out = String::new();
        for p in rows {
            out.push_str(&p.reason);
            out.push('\t');
            out.push_str(&p.path);
            if !p.detail.is_empty() {
                out.push('\t');
                out.push_str(&p.detail);
            }
            out.push('\n');
        }
        Ok(out)
    }
}
