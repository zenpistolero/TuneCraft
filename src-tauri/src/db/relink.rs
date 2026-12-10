//! Moved-file tracking: audio-content hashes, orphaned user data, and relinking.
//!
//! When a file disappears its user data row is kept and marked orphaned (playlist entries stay as
//! they are). When a new path gets hashed and the hash matches an orphan, that history moves to
//! the new path, and playlist entries that pointed at the old path now point at the new one. When
//! the match is a file that still exists (a copy), the new copy inherits a copy of the history
//! (rating, favorite, counts, custom fields, date added) but does not join playlists. Only files
//! first seen after this feature existed inherit anything, and only once, so an existing
//! library's ratings are never rewritten. Every relink is written to the relink log.

use rusqlite::{OptionalExtension, Transaction, params};
use serde::Serialize;

use super::{Db, now_ms};

/// A file that still needs a hash (it has none, or it changed since it was hashed).
#[derive(Debug, Clone, PartialEq)]
pub struct PendingHash {
    pub path: String,
    pub mtime: i64,
    pub size: i64,
}

/// A history that was carried from one path to another.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Relink {
    /// "moved" (the old path is gone) or "copied" (the old path still exists).
    pub kind: String,
    pub from_path: String,
    pub to_path: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RelinkLogRow {
    pub id: i64,
    pub at: i64,
    pub kind: String,
    pub from_path: String,
    pub to_path: String,
    pub hash: String,
}

fn es(e: rusqlite::Error) -> String {
    e.to_string()
}

/// A user_data row that holds anything the user did.
const HAS_HISTORY: &str =
    "(u.rating IS NOT NULL OR u.favorite <> 0 OR u.play_count > 0 OR u.skip_count > 0
    OR u.last_played IS NOT NULL OR u.custom1 IS NOT NULL OR u.custom2 IS NOT NULL
    OR u.custom3 IS NOT NULL OR u.custom4 IS NOT NULL)";

/// Adds the history of "from" to "to": its rating, favorite, counts, last played and custom
/// fields (the new file's own values are kept where "from" has none) and the earlier date added.
fn merge_user_data(tx: &Transaction, from: &str, to: &str) -> Result<(), String> {
    let pick = |col: &str| format!("(SELECT f.{col} FROM user_data f WHERE f.path = ?1)");
    let sql = format!(
        "UPDATE user_data SET
            rating = COALESCE({rating}, rating),
            favorite = MAX(favorite, COALESCE({favorite}, 0)),
            play_count = play_count + COALESCE({plays}, 0),
            skip_count = skip_count + COALESCE({skips}, 0),
            last_played = NULLIF(MAX(COALESCE(last_played, 0), COALESCE({last}, 0)), 0),
            custom1 = COALESCE(custom1, {c1}), custom2 = COALESCE(custom2, {c2}),
            custom3 = COALESCE(custom3, {c3}), custom4 = COALESCE(custom4, {c4}),
            date_added = MIN(date_added, COALESCE({added}, date_added))
         WHERE path = ?2",
        rating = pick("rating"),
        favorite = pick("favorite"),
        plays = pick("play_count"),
        skips = pick("skip_count"),
        last = pick("last_played"),
        c1 = pick("custom1"),
        c2 = pick("custom2"),
        c3 = pick("custom3"),
        c4 = pick("custom4"),
        added = pick("date_added"),
    );
    tx.execute(&sql, params![from, to]).map(|_| ()).map_err(es)
}

impl Db {
    /// Number of tracks whose hash is missing or out of date.
    pub fn pending_hash_count(&self) -> Result<i64, String> {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM tracks t LEFT JOIN audio_hash h ON h.path = t.path
                 WHERE h.path IS NULL OR h.mtime <> t.mtime OR h.size <> t.size",
                [],
                |r| r.get(0),
            )
            .map_err(es)
    }

    /// The next files to hash after path "after" (in path order), at most "limit".
    pub fn pending_hashes(&self, after: &str, limit: i64) -> Result<Vec<PendingHash>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT t.path, t.mtime, t.size FROM tracks t LEFT JOIN audio_hash h ON h.path = t.path
                 WHERE t.path > ?1 AND (h.path IS NULL OR h.mtime <> t.mtime OR h.size <> t.size)
                 ORDER BY t.path LIMIT ?2",
            )
            .map_err(es)?;
        let rows = stmt
            .query_map(params![after, limit], |r| {
                Ok(PendingHash {
                    path: r.get(0)?,
                    mtime: r.get(1)?,
                    size: r.get(2)?,
                })
            })
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    /// The stored hash of a path (None when never hashed or not readable).
    pub fn audio_hash_of(&self, path: &str) -> Result<Option<String>, String> {
        let hash: Option<Option<String>> = self
            .conn
            .query_row("SELECT hash FROM audio_hash WHERE path = ?1", [path], |r| {
                r.get(0)
            })
            .optional()
            .map_err(es)?;
        Ok(hash.flatten())
    }

    /// Saves the hash of a file ("mtime" and "size" are what the file looked like when it was
    /// chosen; None marks it as not readable audio) and relinks history if it matches. Returns
    /// the relink that happened, if any.
    pub fn store_hash(
        &self,
        path: &str,
        mtime: i64,
        size: i64,
        hash: Option<&str>,
    ) -> Result<Option<Relink>, String> {
        let tx = self.conn.unchecked_transaction().map_err(es)?;
        tx.execute(
            "INSERT INTO audio_hash (path, mtime, size, hash) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(path) DO UPDATE SET mtime = ?2, size = ?3, hash = ?4",
            params![path, mtime, size, hash],
        )
        .map_err(es)?;
        let mut relink = None;
        if let Some(hash) = hash {
            let eligible: bool = tx
                .query_row(
                    "SELECT inherit_ok <> 0 FROM user_data WHERE path = ?1",
                    [path],
                    |r| r.get(0),
                )
                .optional()
                .map_err(es)?
                .unwrap_or(false);
            if eligible {
                let orphan: Option<String> = tx
                    .query_row(
                        "SELECT u.path FROM user_data u JOIN audio_hash a ON a.path = u.path
                         WHERE u.orphaned_at IS NOT NULL AND a.hash = ?1 AND u.path <> ?2
                         ORDER BY u.orphaned_at DESC, u.path LIMIT 1",
                        params![hash, path],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(es)?;
                if let Some(old) = orphan {
                    merge_user_data(&tx, &old, path)?;
                    tx.execute(
                        "UPDATE playlist_items SET path = ?2 WHERE path = ?1",
                        params![old, path],
                    )
                    .map_err(es)?;
                    tx.execute("DELETE FROM user_data WHERE path = ?1", [&old])
                        .map_err(es)?;
                    tx.execute("DELETE FROM audio_hash WHERE path = ?1", [&old])
                        .map_err(es)?;
                    relink = Some(Relink {
                        kind: "moved".into(),
                        from_path: old,
                        to_path: path.into(),
                    });
                } else {
                    let source: Option<String> = tx
                        .query_row(
                            &format!(
                                "SELECT u.path FROM audio_hash a JOIN tracks t ON t.path = a.path
                                 JOIN user_data u ON u.path = a.path
                                 WHERE a.hash = ?1 AND a.path <> ?2 AND {HAS_HISTORY}
                                 ORDER BY u.date_added, u.path LIMIT 1"
                            ),
                            params![hash, path],
                            |r| r.get(0),
                        )
                        .optional()
                        .map_err(es)?;
                    if let Some(from) = source {
                        merge_user_data(&tx, &from, path)?;
                        relink = Some(Relink {
                            kind: "copied".into(),
                            from_path: from,
                            to_path: path.into(),
                        });
                    }
                }
                if let Some(r) = &relink {
                    tx.execute(
                        "INSERT INTO relink_log (at, kind, from_path, to_path, hash) VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![now_ms(), r.kind, r.from_path, r.to_path, hash],
                    )
                    .map_err(es)?;
                }
            }
            // Only a file's first hash can inherit; later re-hashes (after tag edits) never do.
            tx.execute(
                "UPDATE user_data SET inherit_ok = 0 WHERE path = ?1",
                [path],
            )
            .map_err(es)?;
        }
        tx.commit().map_err(es)?;
        Ok(relink)
    }

    /// Total size in bytes of the files that have a hash.
    pub fn hashed_bytes(&self) -> Result<i64, String> {
        self.conn
            .query_row(
                "SELECT COALESCE(SUM(h.size), 0) FROM audio_hash h JOIN tracks t ON t.path = h.path WHERE h.hash IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .map_err(es)
    }

    /// Number of orphaned user data rows (files that went away).
    pub fn orphan_count(&self) -> Result<i64, String> {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM user_data WHERE orphaned_at IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .map_err(es)
    }

    /// Forgets orphans that have been orphaned for more than "older_than_days" days (0 = all).
    /// Never automatic. Playlist entries for those paths stay and show as missing. Returns how
    /// many were removed.
    pub fn purge_orphans(&self, older_than_days: i64) -> Result<usize, String> {
        let cutoff = now_ms() - older_than_days.max(0) * 86_400_000;
        let tx = self.conn.unchecked_transaction().map_err(es)?;
        let n = tx
            .execute(
                "DELETE FROM user_data WHERE orphaned_at IS NOT NULL AND orphaned_at <= ?1",
                [cutoff],
            )
            .map_err(es)?;
        tx.execute(
            "DELETE FROM audio_hash WHERE path NOT IN (SELECT path FROM tracks)
             AND path NOT IN (SELECT path FROM user_data)",
            [],
        )
        .map_err(es)?;
        tx.commit().map_err(es)?;
        Ok(n)
    }

    /// The newest relinks first.
    pub fn relink_log(&self, limit: i64) -> Result<Vec<RelinkLogRow>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, at, kind, from_path, to_path, hash FROM relink_log ORDER BY id DESC LIMIT ?1")
            .map_err(es)?;
        let rows = stmt
            .query_map([limit], |r| {
                Ok(RelinkLogRow {
                    id: r.get(0)?,
                    at: r.get(1)?,
                    kind: r.get(2)?,
                    from_path: r.get(3)?,
                    to_path: r.get(4)?,
                    hash: r.get(5)?,
                })
            })
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{Source, Track};

    fn t(path: &str, title: &str) -> Track {
        Track {
            path: path.into(),
            mtime: 1,
            size: 1,
            title: Some(title.into()),
            ..Track::default()
        }
    }

    fn titles(db: &Db, id: i64) -> Vec<String> {
        db.source_page(&Source::Playlist { id }, 0, 50)
            .unwrap()
            .into_iter()
            .map(|r| r.path)
            .collect()
    }

    fn hashed(db: &mut Db, path: &str, title: &str, hash: &str) -> Option<Relink> {
        db.apply(&[t(path, title)], &[]).unwrap();
        db.store_hash(path, 1, 1, Some(hash)).unwrap()
    }

    #[test]
    fn orphans_are_kept_then_relinked_with_everything() {
        let mut db = Db::open_memory().unwrap();
        assert_eq!(
            hashed(&mut db, "/m/old.mp3", "Song", "h1"),
            None,
            "nothing to inherit yet"
        );
        db.set_rating("/m/old.mp3", Some(90)).unwrap();
        db.set_favorite("/m/old.mp3", true).unwrap();
        db.set_custom("/m/old.mp3", 3, Some("gem")).unwrap();
        db.record_play("/m/old.mp3").unwrap();
        db.record_play("/m/old.mp3").unwrap();
        db.record_skip("/m/old.mp3").unwrap();
        let added = db.page("", &[], 0, 5).unwrap()[0].date_added;
        let list = db.create_playlist("Mix", None).unwrap();
        db.playlist_add(list, &["/m/old.mp3".into(), "/m/other.mp3".into()])
            .unwrap();

        // The file disappears: nothing is deleted, the row is an orphan.
        db.apply(&[], &["/m/old.mp3".into()]).unwrap();
        assert_eq!(db.orphan_count().unwrap(), 1);
        assert_eq!(db.count("").unwrap(), 0);
        assert_eq!(
            db.list_playlists().unwrap()[0].missing,
            2,
            "the playlist entry is kept"
        );

        // Something else with a different hash does not take the history.
        assert_eq!(hashed(&mut db, "/m/unrelated.mp3", "Unrelated", "h2"), None);
        assert_eq!(db.orphan_count().unwrap(), 1);

        // The same audio under a new name takes it all back.
        let r = hashed(&mut db, "/m/new/renamed.mp3", "Song", "h1").unwrap();
        assert_eq!(
            (r.kind.as_str(), r.from_path.as_str(), r.to_path.as_str()),
            ("moved", "/m/old.mp3", "/m/new/renamed.mp3")
        );
        let row = db.page("song", &[], 0, 5).unwrap().remove(0);
        assert_eq!(
            (row.rating, row.favorite, row.play_count, row.skip_count),
            (Some(90), true, 2, 1)
        );
        assert_eq!(row.custom3.as_deref(), Some("gem"));
        assert!(row.last_played.is_some());
        assert_eq!(row.date_added, added, "first-seen date comes back too");
        assert_eq!(db.count("gem").unwrap(), 1);
        assert_eq!(db.orphan_count().unwrap(), 0);
        assert_eq!(
            titles(&db, list),
            ["/m/new/renamed.mp3"],
            "playlist membership moved over"
        );
        assert_eq!(
            db.list_playlists().unwrap()[0].missing,
            1,
            "the other entry is still just missing"
        );
        assert_eq!(db.audio_hash_of("/m/old.mp3").unwrap(), None);
        assert_eq!(db.relink_log(5).unwrap().len(), 1);
    }

    #[test]
    fn duplicates_inherit_by_copy_and_only_new_files_inherit() {
        let mut db = Db::open_memory().unwrap();
        hashed(&mut db, "/m/a.mp3", "A", "h1");
        db.set_rating("/m/a.mp3", Some(70)).unwrap();
        db.record_play("/m/a.mp3").unwrap();
        let list = db.create_playlist("Mix", None).unwrap();
        db.playlist_add(list, &["/m/a.mp3".into()]).unwrap();

        // A second copy of the same audio, while the first still exists.
        let r = hashed(&mut db, "/m/copy.mp3", "A copy", "h1").unwrap();
        assert_eq!(
            (r.kind.as_str(), r.from_path.as_str()),
            ("copied", "/m/a.mp3")
        );
        let rows = db.page("", &[], 0, 5).unwrap();
        assert!(
            rows.iter()
                .all(|r| r.rating == Some(70) && r.play_count == 1),
            "both have the history"
        );
        assert_eq!(
            titles(&db, list),
            ["/m/a.mp3"],
            "a copy is not added to playlists and the original keeps its place"
        );
        assert_eq!(db.orphan_count().unwrap(), 0);

        // Changing the rating of the copy afterwards does not touch the original, and a re-hash
        // of the copy (after a tag edit) never inherits again.
        db.set_rating("/m/copy.mp3", Some(20)).unwrap();
        db.store_hash("/m/copy.mp3", 2, 2, Some("h1")).unwrap();
        let rows = db.page("", &[], 0, 5).unwrap();
        let by = |p: &str| rows.iter().find(|r| r.path == p).unwrap().rating;
        assert_eq!((by("/m/a.mp3"), by("/m/copy.mp3")), (Some(70), Some(20)));

        // A third copy while one original was deleted: the orphan is moved to it, the live
        // duplicate is left alone.
        db.apply(&[], &["/m/a.mp3".into()]).unwrap();
        let r = hashed(&mut db, "/m/third.mp3", "Third", "h1").unwrap();
        assert_eq!(r.kind, "moved");
        assert_eq!(titles(&db, list), ["/m/third.mp3"]);

        // Files that were already in the library before tracking existed do not inherit.
        hashed(&mut db, "/m/legacy.mp3", "Legacy", "h9");
        db.set_rating("/m/legacy.mp3", Some(50)).unwrap();
        db.apply(&[t("/m/legacy-dup.mp3", "Legacy dup")], &[])
            .unwrap();
        db.conn
            .execute("UPDATE user_data SET inherit_ok = 0", [])
            .unwrap(); // what migration 4 does
        assert_eq!(
            db.store_hash("/m/legacy-dup.mp3", 1, 1, Some("h9"))
                .unwrap(),
            None,
            "that file is not new"
        );
        assert_eq!(db.page("dup", &[], 0, 5).unwrap()[0].rating, None);
    }

    #[test]
    fn re_adding_the_same_path_clears_the_orphan_and_purge_is_explicit() {
        let mut db = Db::open_memory().unwrap();
        hashed(&mut db, "/m/a.mp3", "A", "h1");
        hashed(&mut db, "/m/b.mp3", "B", "h2");
        db.set_rating("/m/a.mp3", Some(60)).unwrap();
        db.apply(&[], &["/m/a.mp3".into(), "/m/b.mp3".into()])
            .unwrap();
        assert_eq!(db.orphan_count().unwrap(), 2);
        // The file comes back at the same path (an unplugged drive, a restore).
        db.apply(&[t("/m/a.mp3", "A")], &[]).unwrap();
        assert_eq!(db.orphan_count().unwrap(), 1);
        assert_eq!(db.page("", &[], 0, 5).unwrap()[0].rating, Some(60));
        // Nothing is purged unless asked, and recent orphans survive "older than 30 days".
        assert_eq!(db.purge_orphans(30).unwrap(), 0);
        assert_eq!(db.orphan_count().unwrap(), 1);
        assert_eq!(db.purge_orphans(0).unwrap(), 1);
        assert_eq!(db.orphan_count().unwrap(), 0);
        assert_eq!(
            db.audio_hash_of("/m/b.mp3").unwrap(),
            None,
            "its hash is forgotten too"
        );
        assert_eq!(db.audio_hash_of("/m/a.mp3").unwrap().as_deref(), Some("h1"));
    }

    #[test]
    fn pending_hashes_follow_file_changes_and_unreadable_files_are_marked() {
        let mut db = Db::open_memory().unwrap();
        db.apply(&[t("/m/a.mp3", "A"), t("/m/b.mp3", "B")], &[])
            .unwrap();
        assert_eq!(db.pending_hash_count().unwrap(), 2);
        assert_eq!(db.pending_hashes("", 1).unwrap()[0].path, "/m/a.mp3");
        assert_eq!(
            db.pending_hashes("/m/a.mp3", 10).unwrap().len(),
            1,
            "cursor continues after a path"
        );
        db.store_hash("/m/a.mp3", 1, 1, Some("h1")).unwrap();
        db.store_hash("/m/b.mp3", 1, 1, None).unwrap();
        assert_eq!(
            db.pending_hash_count().unwrap(),
            0,
            "unreadable files are not retried"
        );
        let mut changed = t("/m/a.mp3", "A");
        changed.mtime = 2;
        db.apply(&[changed], &[]).unwrap();
        assert_eq!(
            db.pending_hash_count().unwrap(),
            1,
            "a changed file is hashed again"
        );
    }
}
