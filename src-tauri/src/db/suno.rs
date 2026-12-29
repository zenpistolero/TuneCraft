//! Suno cloud clips stored beside the local file index.
//!
//! A Suno generation is a `tracks` row with `source = 'suno'` and path `suno://{id}`. User data
//! (rating, hidden, play counts, custom fields) is keyed by that path, so a re-sync never
//! overwrites it. `local_path` is filled only after a confirmed download or a rematch.

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::{Db, now_ms};

/// Path prefix for a cloud track that has no local file identity of its own.
pub const PATH_PREFIX: &str = "suno://";

pub fn cloud_path(id: &str) -> String {
    format!("{PATH_PREFIX}{id}")
}

pub fn id_from_path(path: &str) -> Option<&str> {
    path.strip_prefix(PATH_PREFIX)
}

/// path, title, duration_ms
pub type LocalMatchRow = (String, Option<String>, Option<i64>);
/// id, title, duration seconds
pub type ClipMatchRow = (String, Option<String>, Option<f64>);

/// One stored Suno clip, as the details panel and API return it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SunoClip {
    pub id: String,
    pub title: Option<String>,
    pub created_at: Option<String>,
    pub duration: Option<f64>,
    pub model: Option<String>,
    pub style: Option<String>,
    pub negative_style: Option<String>,
    pub controls_json: Option<String>,
    pub vocal_gender: Option<String>,
    pub lyrics: Option<String>,
    pub aligned_lyrics_json: Option<String>,
    pub cover_image_url: Option<String>,
    pub cover_image_large_url: Option<String>,
    pub song_url: Option<String>,
    pub cover_audio_id: Option<String>,
    pub extend_audio_id: Option<String>,
    pub mashup_clip_ids: Option<String>,
    pub reference_audio_ids: Option<String>,
    pub play_count: Option<i64>,
    pub like_count: Option<i64>,
    pub comment_count: Option<i64>,
    pub workspace_id: Option<String>,
    pub workspace_name: Option<String>,
    pub status: Option<String>,
    pub handle: Option<String>,
    pub owned: bool,
    pub local_path: Option<String>,
    pub last_synced_at: Option<i64>,
    pub visibility: Option<String>,
    pub clip_type: Option<String>,
    pub description: Option<String>,
    pub error: Option<String>,
    pub liked: Option<bool>,
    pub art_file: Option<String>,
}

/// An ambiguous rematch the user should review.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SunoMatchReview {
    pub path: String,
    pub title: Option<String>,
    pub duration_ms: Option<i64>,
    pub candidates: Vec<String>,
}

fn es(e: rusqlite::Error) -> String {
    e.to_string()
}

impl Db {
    /// Inserts or updates a cloud clip and its library row. User data is created once and
    /// never overwritten by a later sync.
    pub fn upsert_suno_clip(&mut self, clip: &SunoClip) -> Result<(), String> {
        let path = cloud_path(&clip.id);
        let now = now_ms();
        let duration_ms = clip.duration.map(|d| (d * 1000.0).round() as i64);
        let year = clip
            .created_at
            .as_deref()
            .and_then(|s| s.get(..4))
            .and_then(|y| y.parse::<i64>().ok());
        let artist = clip.handle.clone();
        let album = clip
            .workspace_name
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| Some("Suno".into()));
        let codec = if clip.local_path.as_deref().is_some_and(|p| !p.is_empty()) {
            clip.local_path
                .as_deref()
                .and_then(|p| std::path::Path::new(p).extension())
                .and_then(|e| e.to_str())
                .unwrap_or("mp3")
                .to_string()
        } else {
            "suno".into()
        };
        let tx = self.conn.transaction().map_err(es)?;
        tx.execute(
            "INSERT INTO suno_clips (
                id, title, created_at, duration, model, style, negative_style, controls_json,
                vocal_gender, lyrics, aligned_lyrics_json, cover_image_url, cover_image_large_url,
                song_url, cover_audio_id, extend_audio_id, mashup_clip_ids, reference_audio_ids,
                play_count, like_count, comment_count, workspace_id, workspace_name, status, handle,
                owned, local_path, last_synced_at, visibility, clip_type, description, error, liked, art_file
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29,?30,?31,?32,?33,?34)
             ON CONFLICT(id) DO UPDATE SET
                title=excluded.title, created_at=excluded.created_at, duration=excluded.duration,
                model=excluded.model, style=excluded.style, negative_style=excluded.negative_style,
                controls_json=excluded.controls_json, vocal_gender=excluded.vocal_gender,
                lyrics=COALESCE(excluded.lyrics, suno_clips.lyrics),
                aligned_lyrics_json=COALESCE(excluded.aligned_lyrics_json, suno_clips.aligned_lyrics_json),
                cover_image_url=excluded.cover_image_url, cover_image_large_url=excluded.cover_image_large_url,
                song_url=excluded.song_url, cover_audio_id=excluded.cover_audio_id,
                extend_audio_id=excluded.extend_audio_id, mashup_clip_ids=excluded.mashup_clip_ids,
                reference_audio_ids=excluded.reference_audio_ids, play_count=excluded.play_count,
                like_count=excluded.like_count, comment_count=excluded.comment_count,
                workspace_id=COALESCE(excluded.workspace_id, suno_clips.workspace_id),
                workspace_name=COALESCE(excluded.workspace_name, suno_clips.workspace_name),
                status=excluded.status, handle=excluded.handle, owned=excluded.owned,
                local_path=COALESCE(suno_clips.local_path, excluded.local_path),
                last_synced_at=excluded.last_synced_at, visibility=excluded.visibility,
                clip_type=excluded.clip_type, description=excluded.description, error=excluded.error,
                liked=excluded.liked, art_file=COALESCE(excluded.art_file, suno_clips.art_file)",
            params![
                clip.id,
                clip.title,
                clip.created_at,
                clip.duration,
                clip.model,
                clip.style,
                clip.negative_style,
                clip.controls_json,
                clip.vocal_gender,
                clip.lyrics,
                clip.aligned_lyrics_json,
                clip.cover_image_url,
                clip.cover_image_large_url,
                clip.song_url,
                clip.cover_audio_id,
                clip.extend_audio_id,
                clip.mashup_clip_ids,
                clip.reference_audio_ids,
                clip.play_count,
                clip.like_count,
                clip.comment_count,
                clip.workspace_id,
                clip.workspace_name,
                clip.status,
                clip.handle,
                clip.owned as i64,
                clip.local_path,
                clip.last_synced_at.unwrap_or(now),
                clip.visibility,
                clip.clip_type,
                clip.description,
                clip.error,
                clip.liked.map(|v| v as i64),
                clip.art_file,
            ],
        )
        .map_err(es)?;
        tx.execute(
            "INSERT INTO tracks (path, mtime, size, title, artist, album_artist, album, year,
                duration_ms, codec, has_art, comment, source, suno_id)
             VALUES (?1, ?2, 0, ?3, ?4, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'suno', ?11)
             ON CONFLICT(path) DO UPDATE SET
                mtime=?2, title=?3, artist=?4, album_artist=?4, album=?5, year=?6,
                duration_ms=?7, codec=?8, has_art=?9, comment=?10, source='suno', suno_id=?11",
            params![
                path,
                now,
                clip.title,
                artist,
                album,
                year,
                duration_ms,
                codec,
                clip.cover_image_url.as_ref().is_some_and(|s| !s.is_empty()) as i64,
                clip.style,
                clip.id,
            ],
        )
        .map_err(es)?;
        tx.execute(
            "INSERT OR IGNORE INTO user_data (path, date_added) VALUES (?1, ?2)",
            params![path, now],
        )
        .map_err(es)?;
        tx.commit().map_err(es)?;
        Ok(())
    }

    pub fn suno_clip(&self, id: &str) -> Result<Option<SunoClip>, String> {
        self.conn
            .query_row(
                "SELECT id, title, created_at, duration, model, style, negative_style, controls_json,
                        vocal_gender, lyrics, aligned_lyrics_json, cover_image_url, cover_image_large_url,
                        song_url, cover_audio_id, extend_audio_id, mashup_clip_ids, reference_audio_ids,
                        play_count, like_count, comment_count, workspace_id, workspace_name, status, handle,
                        owned, local_path, last_synced_at, visibility, clip_type, description, error, liked, art_file
                 FROM suno_clips WHERE id = ?1",
                [id],
                row_clip,
            )
            .optional()
            .map_err(es)
    }

    pub fn suno_clips(&self, limit: i64, offset: i64) -> Result<Vec<SunoClip>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, title, created_at, duration, model, style, negative_style, controls_json,
                        vocal_gender, lyrics, aligned_lyrics_json, cover_image_url, cover_image_large_url,
                        song_url, cover_audio_id, extend_audio_id, mashup_clip_ids, reference_audio_ids,
                        play_count, like_count, comment_count, workspace_id, workspace_name, status, handle,
                        owned, local_path, last_synced_at, visibility, clip_type, description, error, liked, art_file
                 FROM suno_clips ORDER BY created_at DESC LIMIT ?1 OFFSET ?2",
            )
            .map_err(es)?;
        let rows = stmt
            .query_map(params![limit, offset], row_clip)
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    pub fn suno_clip_count(&self) -> Result<i64, String> {
        self.conn
            .query_row("SELECT COUNT(*) FROM suno_clips", [], |r| r.get(0))
            .map_err(es)
    }

    pub fn set_suno_alignment(&self, id: &str, json: &str) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE suno_clips SET aligned_lyrics_json = ?2 WHERE id = ?1",
                params![id, json],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn set_suno_lyrics(&self, id: &str, lyrics: &str) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE suno_clips SET lyrics = ?2 WHERE id = ?1",
                params![id, lyrics],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn set_suno_local_path(&self, id: &str, path: Option<&str>) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE suno_clips SET local_path = ?2 WHERE id = ?1",
                params![id, path],
            )
            .map_err(es)?;
        if let Some(p) = path {
            let codec = std::path::Path::new(p)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("mp3");
            self.conn
                .execute(
                    "UPDATE tracks SET codec = ?2 WHERE suno_id = ?1",
                    params![id, codec],
                )
                .map_err(es)?;
        }
        Ok(())
    }

    pub fn set_suno_art_file(&self, id: &str, file: &str) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE suno_clips SET art_file = ?2 WHERE id = ?1",
                params![id, file],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn set_hidden_path(&self, path: &str, hidden: bool) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT OR IGNORE INTO user_data (path, date_added) VALUES (?1, ?2)",
                params![path, now_ms()],
            )
            .map_err(es)?;
        self.conn
            .execute(
                "UPDATE user_data SET hidden = ?2 WHERE path = ?1",
                params![path, hidden as i64],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn hide_one_star(&self) -> Result<usize, String> {
        self.conn
            .execute(
                "UPDATE user_data SET hidden = 1 WHERE rating = 20 AND hidden = 0",
                [],
            )
            .map_err(es)
    }

    pub fn suno_state_get(&self, key: &str) -> Result<Option<String>, String> {
        self.conn
            .query_row("SELECT value FROM suno_state WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()
            .map_err(es)
    }

    pub fn suno_state_set(&self, key: &str, value: &str) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO suno_state (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn set_membership(
        &self,
        clip_id: &str,
        kind: &str,
        container_id: &str,
        container_name: &str,
        position: i64,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO suno_membership (clip_id, kind, container_id, container_name, position)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(clip_id, kind, container_id) DO UPDATE SET
                    container_name = excluded.container_name, position = excluded.position",
                params![clip_id, kind, container_id, container_name, position],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn memberships_of(&self, clip_id: &str) -> Result<Vec<(String, String, String)>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT kind, container_id, container_name FROM suno_membership WHERE clip_id = ?1
                 ORDER BY kind, container_name",
            )
            .map_err(es)?;
        let rows = stmt
            .query_map([clip_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    /// Creates or refreshes a read-only Suno playlist and replaces its items.
    pub fn upsert_suno_playlist(
        &mut self,
        kind: &str,
        suno_id: &str,
        name: &str,
        folder_id: Option<i64>,
        paths: &[String],
    ) -> Result<i64, String> {
        let now = now_ms();
        let existing: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM playlists WHERE suno_kind = ?1 AND suno_id = ?2",
                params![kind, suno_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(es)?;
        let id = if let Some(id) = existing {
            self.conn
                .execute(
                    "UPDATE playlists SET name = ?2, folder_id = ?3, readonly = 1, updated_at = ?4 WHERE id = ?1",
                    params![id, name, folder_id, now],
                )
                .map_err(es)?;
            id
        } else {
            self.conn
                .execute(
                    "INSERT INTO playlists (name, rules, created_at, updated_at, folder_id, suno_kind, suno_id, readonly)
                     VALUES (?1, NULL, ?2, ?2, ?3, ?4, ?5, 1)",
                    params![name, now, folder_id, kind, suno_id],
                )
                .map_err(es)?;
            self.conn.last_insert_rowid()
        };
        self.conn
            .execute("DELETE FROM playlist_items WHERE playlist_id = ?1", [id])
            .map_err(es)?;
        for (i, path) in paths.iter().enumerate() {
            self.conn
                .execute(
                    "INSERT INTO playlist_items (playlist_id, position, path) VALUES (?1, ?2, ?3)",
                    params![id, i as i64, path],
                )
                .map_err(es)?;
        }
        Ok(id)
    }

    pub fn ensure_suno_folder(&self) -> Result<i64, String> {
        if let Some(id) = self
            .conn
            .query_row(
                "SELECT id FROM playlist_folders WHERE name = 'Suno' AND parent_id IS NULL",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(es)?
        {
            return Ok(id);
        }
        self.create_playlist_folder("Suno", None)
    }

    pub fn ensure_hidden_playlist(&self) -> Result<i64, String> {
        if let Some(id) = self
            .conn
            .query_row(
                "SELECT id FROM playlists WHERE name = 'Hidden' AND rules IS NOT NULL AND readonly = 0",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(es)?
        {
            return Ok(id);
        }
        let rules = crate::db::SmartRules {
            match_any: false,
            rules: vec![crate::db::Rule {
                field: "hidden".into(),
                op: crate::db::Op::Is,
                value: serde_json::json!(true),
            }],
            sorts: vec![],
            limit: None,
        };
        self.create_playlist("Hidden", Some(&rules))
    }

    /// Local files that look like downloaded Suno songs.
    pub fn local_files_for_match(&self) -> Result<Vec<LocalMatchRow>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT path, title, duration_ms FROM tracks WHERE COALESCE(source, 'local') = 'local'",
            )
            .map_err(es)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    pub fn suno_clips_for_match(&self) -> Result<Vec<ClipMatchRow>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, title, duration FROM suno_clips")
            .map_err(es)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    /// Drops a local duplicate row after it has been linked to a cloud clip.
    pub fn drop_local_duplicate(&mut self, path: &str) -> Result<(), String> {
        self.apply(&[], &[path.to_string()])
    }

    pub fn pending_suno_ids(&self) -> Result<Vec<String>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id FROM suno_clips WHERE status IN ('streaming', 'submitted', 'queued', 'error')
                    OR lyrics IS NULL",
            )
            .map_err(es)?;
        let rows = stmt.query_map([], |r| r.get(0)).map_err(es)?;
        rows.collect::<Result<_, _>>().map_err(es)
    }

    pub fn save_download_plan(&self, id: &str, json: &str) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO suno_download_plans (id, created_at, plan_json, status)
                 VALUES (?1, ?2, ?3, 'planned')",
                params![id, now_ms(), json],
            )
            .map(|_| ())
            .map_err(es)
    }

    pub fn load_download_plan(&self, id: &str) -> Result<Option<(String, String)>, String> {
        self.conn
            .query_row(
                "SELECT plan_json, status FROM suno_download_plans WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(es)
    }

    pub fn set_download_plan_status(&self, id: &str, status: &str) -> Result<(), String> {
        let now = now_ms();
        let sql = match status {
            "applied" => {
                "UPDATE suno_download_plans SET status = ?2, applied_at = ?3 WHERE id = ?1"
            }
            "undone" => "UPDATE suno_download_plans SET status = ?2, undone_at = ?3 WHERE id = ?1",
            _ => "UPDATE suno_download_plans SET status = ?2 WHERE id = ?1",
        };
        if status == "applied" || status == "undone" {
            self.conn
                .execute(sql, params![id, status, now])
                .map_err(es)?;
        } else {
            self.conn.execute(sql, params![id, status]).map_err(es)?;
        }
        Ok(())
    }
}

fn row_clip(r: &rusqlite::Row) -> rusqlite::Result<SunoClip> {
    Ok(SunoClip {
        id: r.get(0)?,
        title: r.get(1)?,
        created_at: r.get(2)?,
        duration: r.get(3)?,
        model: r.get(4)?,
        style: r.get(5)?,
        negative_style: r.get(6)?,
        controls_json: r.get(7)?,
        vocal_gender: r.get(8)?,
        lyrics: r.get(9)?,
        aligned_lyrics_json: r.get(10)?,
        cover_image_url: r.get(11)?,
        cover_image_large_url: r.get(12)?,
        song_url: r.get(13)?,
        cover_audio_id: r.get(14)?,
        extend_audio_id: r.get(15)?,
        mashup_clip_ids: r.get(16)?,
        reference_audio_ids: r.get(17)?,
        play_count: r.get(18)?,
        like_count: r.get(19)?,
        comment_count: r.get(20)?,
        workspace_id: r.get(21)?,
        workspace_name: r.get(22)?,
        status: r.get(23)?,
        handle: r.get(24)?,
        owned: r.get::<_, i64>(25)? != 0,
        local_path: r.get(26)?,
        last_synced_at: r.get(27)?,
        visibility: r.get(28)?,
        clip_type: r.get(29)?,
        description: r.get(30)?,
        error: r.get(31)?,
        liked: r.get::<_, Option<i64>>(32)?.map(|v| v != 0),
        art_file: r.get(33)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{BrowserFilter, Db};

    fn clip(id: &str, title: &str) -> SunoClip {
        SunoClip {
            id: id.into(),
            title: Some(title.into()),
            created_at: Some("2026-12-21T19:27:12Z".into()),
            duration: Some(12.5),
            handle: Some("tester".into()),
            status: Some("complete".into()),
            owned: true,
            song_url: Some(format!("https://suno.com/song/{id}")),
            ..SunoClip::default()
        }
    }

    #[test]
    fn migration_13_adds_suno_tables_and_hidden() {
        let db = Db::open_memory().unwrap();
        let v: i64 = db
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert!(v >= 13, "schema {v} should include the Suno migration");
        db.conn
            .query_row("SELECT COUNT(*) FROM suno_clips", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap();
        db.conn
            .query_row("SELECT hidden FROM user_data LIMIT 1", [], |r| {
                r.get::<_, i64>(0)
            })
            .ok();
    }

    #[test]
    fn resync_keeps_rating_hidden_and_play_count() {
        let mut db = Db::open_memory().unwrap();
        db.upsert_suno_clip(&clip("aaa", "One")).unwrap();
        let path = cloud_path("aaa");
        db.set_rating(&path, Some(80)).unwrap();
        db.set_hidden_path(&path, true).unwrap();
        db.record_play(&path).unwrap();
        let mut again = clip("aaa", "One renamed");
        again.style = Some("jazz".into());
        db.upsert_suno_clip(&again).unwrap();
        let rows = db
            .source_page(
                &crate::db::Source::Library {
                    search: "hidden:true".into(),
                    sorts: vec![],
                    genres: vec![],
                    artists: vec![],
                    albums: vec![],
                    show_hidden: true,
                    hidden_only: true,
                    source: String::new(),
                },
                0,
                10,
            )
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title.as_deref(), Some("One renamed"));
        assert_eq!(rows[0].rating, Some(80));
        assert!(rows[0].hidden);
        assert_eq!(rows[0].play_count, 1);
        assert_eq!(rows[0].source, "suno");
    }

    #[test]
    fn hidden_tracks_leave_normal_views() {
        let mut db = Db::open_memory().unwrap();
        db.upsert_suno_clip(&clip("bbb", "Hide me")).unwrap();
        db.upsert_suno_clip(&clip("ccc", "Keep me")).unwrap();
        db.set_hidden_path(&cloud_path("bbb"), true).unwrap();
        assert_eq!(db.count("").unwrap(), 1);
        assert_eq!(db.count("hidden:true").unwrap(), 1);
        let shown = db
            .source_count(&crate::db::Source::Library {
                search: String::new(),
                sorts: vec![],
                genres: vec![],
                artists: vec![],
                albums: vec![],
                show_hidden: false,
                hidden_only: false,
                source: "suno".into(),
            })
            .unwrap();
        assert_eq!(shown, 1);
        let _ = BrowserFilter::default();
    }
}
