//! Tags: reading and writing metadata and cover art.
//!
//! Writes always go through plan → preview → confirm → undo. A plan inspects the files and
//! returns a per-track before/after diff. Apply writes only after the caller confirms that plan
//! id. Before each file is changed, the prior tags and embedded pictures are journaled so the
//! batch can be undone. Music files are never written from the scanner or from a plan.

pub(crate) mod io;

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::db::{Db, TagBatchRow};

pub use crate::db::TagBatchRow as HistoryRow;
pub use io::COVER_MAX_BYTES;

/// Missing JSON field = leave unchanged. JSON `null` = clear. A value = set.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum FieldChange<T> {
    #[default]
    Unchanged,
    Clear,
    Set(T),
}

impl<T: Serialize> Serialize for FieldChange<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            FieldChange::Unchanged | FieldChange::Clear => serializer.serialize_none(),
            FieldChange::Set(v) => v.serialize(serializer),
        }
    }
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for FieldChange<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Option::<T>::deserialize(deserializer)?;
        Ok(match value {
            None => FieldChange::Clear,
            Some(v) => FieldChange::Set(v),
        })
    }
}

fn is_unchanged<T>(c: &FieldChange<T>) -> bool {
    matches!(c, FieldChange::Unchanged)
}

/// Proposed tag and cover changes. Omitted fields stay as they are on each track.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagChanges {
    #[serde(default, skip_serializing_if = "is_unchanged")]
    pub title: FieldChange<String>,
    #[serde(default, skip_serializing_if = "is_unchanged")]
    pub artist: FieldChange<String>,
    #[serde(default, skip_serializing_if = "is_unchanged")]
    pub album_artist: FieldChange<String>,
    #[serde(default, skip_serializing_if = "is_unchanged")]
    pub album: FieldChange<String>,
    #[serde(default, skip_serializing_if = "is_unchanged")]
    pub year: FieldChange<i64>,
    #[serde(default, skip_serializing_if = "is_unchanged")]
    pub track_number: FieldChange<i64>,
    #[serde(default, skip_serializing_if = "is_unchanged")]
    pub disc_number: FieldChange<i64>,
    #[serde(default, skip_serializing_if = "is_unchanged")]
    pub genre: FieldChange<String>,
    #[serde(default, skip_serializing_if = "is_unchanged")]
    pub comment: FieldChange<String>,
}

/// Cover action for a plan.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverChange {
    /// Local JPEG or PNG to embed.
    #[serde(default)]
    pub path: Option<String>,
    /// Remove embedded pictures.
    #[serde(default)]
    pub remove: bool,
}

/// Plan request from the UI, API, CLI or MCP.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanRequest {
    #[serde(default)]
    pub ids: Vec<i64>,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub changes: TagChanges,
    #[serde(default)]
    pub cover: Option<CoverChange>,
}

/// Tag values of one file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagSnapshot {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub year: Option<i64>,
    pub track_number: Option<i64>,
    pub disc_number: Option<i64>,
    pub genre: Option<String>,
    pub comment: Option<String>,
}

/// Cover summary for a preview (bytes stay out of the JSON).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverInfo {
    pub present: bool,
    pub mime: Option<String>,
    pub bytes: u64,
    pub hash: Option<String>,
}

/// One track in a plan.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackPlan {
    pub track_id: i64,
    pub path: String,
    pub action: String,
    pub skip_reason: Option<String>,
    pub before: TagSnapshot,
    pub after: TagSnapshot,
    pub cover_before: CoverInfo,
    pub cover_after: CoverInfo,
    pub mtime: i64,
    pub size: i64,
    /// Per-track changes. Empty / default means use the plan-level `changes`.
    #[serde(default)]
    pub changes: TagChanges,
}

/// One track in a per-file edit list (fingerprint write-back).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackEdit {
    pub path: String,
    #[serde(default)]
    pub changes: TagChanges,
    #[serde(default)]
    pub cover: Option<CoverChange>,
}

/// A previewed tag edit. Apply needs this id and an explicit confirm.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagEditPlan {
    pub id: String,
    pub created_at: i64,
    pub tracks: Vec<TrackPlan>,
    pub writable: usize,
    pub skipped: usize,
    pub warnings: Vec<String>,
    pub changes: TagChanges,
    pub cover: Option<CoverChange>,
}

/// Result of applying a confirmed plan.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyResult {
    pub batch_id: String,
    pub plan_id: String,
    pub written: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
    pub summary: String,
}

/// Result of undoing a batch.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoResult {
    pub batch_id: String,
    pub restored: usize,
    pub errors: Vec<String>,
}

type CoverBytes = (Vec<u8>, lofty::picture::MimeType);

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn new_id() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| format!("no random numbers available: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Inspects the target files and stores a plan. Does not write music files.
pub fn plan(db: &Db, req: &PlanRequest) -> Result<TagEditPlan, String> {
    let rows = resolve_tracks(db, req)?;
    if rows.is_empty() {
        return Err("no tracks to edit".into());
    }
    let cover_info = match req.cover.as_ref() {
        Some(c) if c.remove && c.path.as_ref().is_some_and(|p| !p.is_empty()) => {
            return Err("choose either a new cover or remove, not both".into());
        }
        Some(c) if c.remove => None,
        Some(c) if c.path.as_ref().is_some_and(|p| !p.is_empty()) => {
            let path = PathBuf::from(c.path.as_ref().unwrap());
            let (_bytes, _mime, info) = io::load_cover_file(&path)?;
            Some(info)
        }
        _ => None,
    };
    let remove_cover = req.cover.as_ref().is_some_and(|c| c.remove);
    if !has_any_change(&req.changes) && cover_info.is_none() && !remove_cover {
        return Err("no tag or cover changes given".into());
    }

    let mut tracks = Vec::new();
    let mut warnings = Vec::new();
    for row in rows {
        let path = PathBuf::from(&row.path);
        let mut item = TrackPlan {
            track_id: row.id,
            path: row.path.clone(),
            action: "write".into(),
            skip_reason: None,
            before: TagSnapshot::default(),
            after: TagSnapshot::default(),
            cover_before: CoverInfo::default(),
            cover_after: CoverInfo::default(),
            mtime: row.mtime,
            size: row.size,
            changes: req.changes.clone(),
        };
        if let Some(reason) = db.scan_problem_reason(&row.path)?
            && reason.to_ascii_lowercase().contains("drm")
        {
            skip(&mut item, &mut warnings, "DRM-protected");
            tracks.push(item);
            continue;
        }
        if let Some(reason) = io::skip_reason(&path) {
            skip(&mut item, &mut warnings, &reason);
            tracks.push(item);
            continue;
        }
        match io::read_snapshot(&path) {
            Ok((before, cover_before, _)) => {
                let (after, cover_after) = io::preview_after(
                    &before,
                    &cover_before,
                    &req.changes,
                    cover_info.as_ref(),
                    remove_cover,
                );
                if before == after && cover_before == cover_after {
                    skip(&mut item, &mut warnings, "no changes");
                    item.before = before.clone();
                    item.after = after;
                    item.cover_before = cover_before.clone();
                    item.cover_after = cover_after;
                } else {
                    item.before = before;
                    item.after = after;
                    item.cover_before = cover_before;
                    item.cover_after = cover_after;
                    if let Ok((mtime, size)) = crate::library::stamp(&path) {
                        item.mtime = mtime;
                        item.size = size;
                    }
                }
            }
            Err(e) => skip(&mut item, &mut warnings, &e),
        }
        tracks.push(item);
    }

    let writable = tracks.iter().filter(|t| t.action == "write").count();
    let skipped = tracks.len() - writable;
    let plan = TagEditPlan {
        id: new_id()?,
        created_at: now_ms(),
        tracks,
        writable,
        skipped,
        warnings,
        changes: req.changes.clone(),
        cover: req.cover.clone(),
    };
    let json = serde_json::to_string(&plan).map_err(|e| e.to_string())?;
    db.save_tag_plan(&plan.id, plan.created_at, &json)?;
    Ok(plan)
}

fn skip(item: &mut TrackPlan, warnings: &mut Vec<String>, reason: &str) {
    item.action = "skip".into();
    item.skip_reason = Some(reason.to_string());
    warnings.push(format!("{}: {reason}", item.path));
}

fn has_any_change(c: &TagChanges) -> bool {
    ![
        is_unchanged(&c.title),
        is_unchanged(&c.artist),
        is_unchanged(&c.album_artist),
        is_unchanged(&c.album),
        is_unchanged(&c.year),
        is_unchanged(&c.track_number),
        is_unchanged(&c.disc_number),
        is_unchanged(&c.genre),
        is_unchanged(&c.comment),
    ]
    .iter()
    .all(|u| *u)
}

/// Plan different tag changes per path. Used by fingerprint write-back.
pub fn plan_edits(db: &Db, edits: &[TrackEdit]) -> Result<TagEditPlan, String> {
    if edits.is_empty() {
        return Err("no tracks to edit".into());
    }
    let mut tracks = Vec::new();
    let mut warnings = Vec::new();
    for edit in edits {
        let row = db
            .track_by_path(&edit.path)?
            .ok_or_else(|| format!("not in the library: {}", edit.path))?;
        let path = PathBuf::from(&row.path);
        let mut item = TrackPlan {
            track_id: row.id,
            path: row.path.clone(),
            action: "write".into(),
            skip_reason: None,
            before: TagSnapshot::default(),
            after: TagSnapshot::default(),
            cover_before: CoverInfo::default(),
            cover_after: CoverInfo::default(),
            mtime: row.mtime,
            size: row.size,
            changes: edit.changes.clone(),
        };
        if !has_any_change(&edit.changes) && edit.cover.is_none() {
            skip(&mut item, &mut warnings, "no changes");
            tracks.push(item);
            continue;
        }
        if let Some(reason) = io::skip_reason(&path) {
            skip(&mut item, &mut warnings, &reason);
            tracks.push(item);
            continue;
        }
        let cover_info = match edit.cover.as_ref() {
            Some(c) if c.path.as_ref().is_some_and(|p| !p.is_empty()) => {
                let (_b, _m, info) = io::load_cover_file(Path::new(c.path.as_ref().unwrap()))?;
                Some(info)
            }
            _ => None,
        };
        match io::read_snapshot(&path) {
            Ok((before, cover_before, _)) => {
                let (after, cover_after) = io::preview_after(
                    &before,
                    &cover_before,
                    &edit.changes,
                    cover_info.as_ref(),
                    edit.cover.as_ref().is_some_and(|c| c.remove),
                );
                item.before = before;
                item.after = after;
                item.cover_before = cover_before;
                item.cover_after = cover_after;
                if let Ok((mtime, size)) = crate::library::stamp(&path) {
                    item.mtime = mtime;
                    item.size = size;
                }
            }
            Err(e) => skip(&mut item, &mut warnings, &e),
        }
        tracks.push(item);
    }
    let writable = tracks.iter().filter(|t| t.action == "write").count();
    let skipped = tracks.len() - writable;
    let plan = TagEditPlan {
        id: new_id()?,
        created_at: now_ms(),
        tracks,
        writable,
        skipped,
        warnings,
        changes: TagChanges::default(),
        cover: None,
    };
    let json = serde_json::to_string(&plan).map_err(|e| e.to_string())?;
    db.save_tag_plan(&plan.id, plan.created_at, &json)?;
    Ok(plan)
}

fn resolve_tracks(db: &Db, req: &PlanRequest) -> Result<Vec<crate::db::TrackRow>, String> {
    if !req.ids.is_empty() {
        return db.tracks_by_ids(&req.ids);
    }
    if !req.paths.is_empty() {
        let mut rows = Vec::new();
        for p in &req.paths {
            rows.push(
                db.track_by_path(p)?
                    .ok_or_else(|| format!("not in the library: {p}"))?,
            );
        }
        return Ok(rows);
    }
    Err("give track ids or paths".into())
}

/// Writes a previously planned edit. `confirm` must be true.
pub fn apply(db: &mut Db, plan_id: &str, confirm: bool) -> Result<ApplyResult, String> {
    if !confirm {
        return Err("confirm must be true to write tags".into());
    }
    let Some((json, applied)) = db.load_tag_plan(plan_id)? else {
        return Err(format!("unknown plan id {plan_id}"));
    };
    if applied {
        return Err("this plan was already applied".into());
    }
    let plan: TagEditPlan = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    let (cover, remove_cover) = load_plan_cover(&plan)?;

    let batch_id = new_id()?;
    let mut written = 0usize;
    let mut skipped = 0usize;
    let mut errors = Vec::new();
    let mut journaled = false;

    for track in &plan.tracks {
        if track.action != "write" {
            skipped += 1;
            continue;
        }
        let path = Path::new(&track.path);
        if let Some(reason) = io::skip_reason(path) {
            skipped += 1;
            errors.push(format!("{}: {reason}", track.path));
            continue;
        }
        match crate::library::stamp(path) {
            Ok((mtime, size)) if mtime != track.mtime || size != track.size => {
                skipped += 1;
                errors.push(format!("{}: file changed since the preview", track.path));
                continue;
            }
            Err(e) => {
                skipped += 1;
                errors.push(format!("{}: {e}", track.path));
                continue;
            }
            _ => {}
        }
        let (prior, _, pictures) = match io::read_snapshot(path) {
            Ok(v) => v,
            Err(e) => {
                skipped += 1;
                errors.push(format!("{}: {e}", track.path));
                continue;
            }
        };
        if !journaled {
            db.insert_tag_batch(
                &batch_id,
                plan_id,
                now_ms(),
                &format!("pending tag edit ({})", plan.writable),
                0,
            )?;
            journaled = true;
        }
        let prior_json = serde_json::to_string(&prior).map_err(|e| e.to_string())?;
        let packed = if pictures.is_empty() {
            None
        } else {
            Some(io::pack_pictures(&pictures))
        };
        let hash = io::pictures_hash(&pictures);
        db.insert_tag_undo(
            &batch_id,
            &track.path,
            &prior_json,
            packed.as_deref(),
            hash.as_deref(),
        )?;

        let cover_arg = cover.as_ref().map(|(b, m)| (b.as_slice(), m.clone()));
        let changes = if has_any_change(&track.changes) {
            &track.changes
        } else {
            &plan.changes
        };
        if let Err(e) = io::write_file(path, changes, cover_arg, remove_cover, None, None) {
            skipped += 1;
            errors.push(e);
            continue;
        }
        if let Err(e) = sync_track(db, path) {
            errors.push(format!(
                "{}: wrote tags but database sync failed: {e}",
                track.path
            ));
        }
        written += 1;
    }

    db.mark_tag_plan_applied(plan_id)?;
    let summary = format!("Updated tags on {written} track(s)");
    if journaled {
        db.update_tag_batch(&batch_id, &summary, written as i64)?;
    } else {
        return Ok(ApplyResult {
            batch_id: String::new(),
            plan_id: plan_id.to_string(),
            written: 0,
            skipped,
            errors,
            summary: "Nothing was written".into(),
        });
    }

    Ok(ApplyResult {
        batch_id,
        plan_id: plan_id.to_string(),
        written,
        skipped,
        errors,
        summary,
    })
}

fn load_plan_cover(plan: &TagEditPlan) -> Result<(Option<CoverBytes>, bool), String> {
    let remove = plan.cover.as_ref().is_some_and(|c| c.remove);
    if remove {
        return Ok((None, true));
    }
    if let Some(path) = plan
        .cover
        .as_ref()
        .and_then(|c| c.path.as_ref())
        .filter(|p| !p.is_empty())
    {
        let (bytes, mime, _) = io::load_cover_file(Path::new(path))?;
        return Ok((Some((bytes, mime)), false));
    }
    Ok((None, false))
}

fn sync_track(db: &mut Db, path: &Path) -> Result<(), String> {
    let track = crate::library::reread_track(path)?;
    let (mtime, size) = (track.mtime, track.size);
    let path_str = track.path.clone();
    db.apply(&[track], &[])?;
    db.touch_audio_hash(&path_str, mtime, size)
}

/// Restores tags and covers from a batch. `batch_id` None means the latest applied batch.
pub fn undo(db: &mut Db, batch_id: Option<&str>) -> Result<UndoResult, String> {
    let batch = match batch_id.filter(|s| !s.is_empty()) {
        Some(id) => db
            .tag_batch(id)?
            .ok_or_else(|| format!("unknown batch id {id}"))?,
        None => db
            .latest_applied_batch()?
            .ok_or_else(|| "no tag edit to undo".to_string())?,
    };
    if batch.status != "applied" {
        return Err("this batch was already undone".into());
    }
    let rows = db.tag_undo_rows(&batch.id)?;
    let mut restored = 0usize;
    let mut errors = Vec::new();
    for row in rows {
        let path = Path::new(&row.path);
        let prior: TagSnapshot =
            serde_json::from_str(&row.prior_json).map_err(|e| e.to_string())?;
        let pictures = match row.prior_pictures.as_deref() {
            Some(blob) => io::unpack_pictures(blob)?,
            None => Vec::new(),
        };
        if let Some(reason) = io::skip_reason(path) {
            errors.push(format!("{}: {reason}", row.path));
            continue;
        }
        if let Err(e) = io::write_file(
            path,
            &TagChanges::default(),
            None,
            false,
            Some(&pictures),
            Some(&prior),
        ) {
            errors.push(e);
            continue;
        }
        if let Err(e) = sync_track(db, path) {
            errors.push(format!(
                "{}: restored tags but database sync failed: {e}",
                row.path
            ));
        }
        restored += 1;
    }
    db.mark_tag_batch_undone(&batch.id)?;
    Ok(UndoResult {
        batch_id: batch.id,
        restored,
        errors,
    })
}

/// Recent applied and undone batches, newest first.
pub fn history(db: &Db, limit: i64) -> Result<Vec<TagBatchRow>, String> {
    db.tag_history(limit.clamp(1, 200))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lofty::config::WriteOptions;
    use lofty::prelude::*;
    use lofty::tag::{Tag, TagType};
    use std::path::PathBuf;

    fn write_wav(path: &Path) {
        let samples = 4410u32;
        let data_len = samples * 2;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data_len).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&44100u32.to_le_bytes());
        b.extend_from_slice(&88200u32.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data_len.to_le_bytes());
        b.resize(b.len() + data_len as usize, 0);
        std::fs::write(path, b).unwrap();
    }

    fn make_track(dir: &Path, name: &str, title: &str, artist: &str, album: &str) -> PathBuf {
        let path = dir.join(name);
        write_wav(&path);
        let mut tag = Tag::new(TagType::Id3v2);
        tag.set_title(title.into());
        tag.set_artist(artist.into());
        tag.set_album(album.into());
        tag.set_genre("Rock".into());
        tag.set_track(3);
        tag.save_to_path(&path, WriteOptions::default()).unwrap();
        path
    }

    fn setup(name: &str) -> (PathBuf, Db, Vec<i64>) {
        let dir =
            std::env::temp_dir().join(format!("tunecraft-tags-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        make_track(&dir, "a.wav", "Alpha", "Ann", "One");
        make_track(&dir, "b.wav", "Beta", "Ann", "One");
        let db_path = dir.join("library.db");
        let mut db = Db::open(&db_path).unwrap();
        crate::library::scan(&mut db, &dir, &|_| {}).unwrap();
        let ids: Vec<i64> = db
            .source_page(
                &crate::db::Source::Library {
                    search: String::new(),
                    sorts: vec![],
                    genres: vec![],
                    artists: vec![],
                    albums: vec![],
                    show_hidden: false,
                    hidden_only: false,
                    source: String::new(),
                },
                0,
                10,
            )
            .unwrap()
            .into_iter()
            .map(|t| t.id)
            .collect();
        (dir, db, ids)
    }

    #[test]
    fn plan_shows_before_after_and_does_not_write() {
        let (dir, db, ids) = setup("plan");
        let alpha = db
            .tracks_by_ids(&ids)
            .unwrap()
            .into_iter()
            .find(|t| t.title.as_deref() == Some("Alpha"))
            .unwrap();
        let before = std::fs::read(&alpha.path).unwrap();
        let plan = plan(
            &db,
            &PlanRequest {
                ids: vec![alpha.id],
                changes: TagChanges {
                    title: FieldChange::Set("New Title".into()),
                    ..TagChanges::default()
                },
                ..PlanRequest::default()
            },
        )
        .unwrap();
        assert_eq!(plan.writable, 1);
        assert_eq!(plan.tracks[0].before.title.as_deref(), Some("Alpha"));
        assert_eq!(plan.tracks[0].after.title.as_deref(), Some("New Title"));
        assert_eq!(plan.tracks[0].after.artist.as_deref(), Some("Ann"));
        assert_eq!(std::fs::read(&alpha.path).unwrap(), before);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn multi_track_partial_edit_leaves_untouched_fields() {
        let (dir, mut db, ids) = setup("partial");
        let plan = plan(
            &db,
            &PlanRequest {
                ids: ids.clone(),
                changes: TagChanges {
                    album: FieldChange::Set("Two".into()),
                    comment: FieldChange::Clear,
                    ..TagChanges::default()
                },
                ..PlanRequest::default()
            },
        )
        .unwrap();
        assert_eq!(plan.writable, 2);
        for t in &plan.tracks {
            assert_eq!(t.after.album.as_deref(), Some("Two"));
            assert_eq!(t.after.comment, None);
            assert!(t.after.title.is_some());
        }
        apply(&mut db, &plan.id, true).unwrap();
        let a = io::read_snapshot(&dir.join("a.wav")).unwrap().0;
        let b = io::read_snapshot(&dir.join("b.wav")).unwrap().0;
        assert_eq!(a.album.as_deref(), Some("Two"));
        assert_eq!(b.album.as_deref(), Some("Two"));
        assert_eq!(a.title.as_deref(), Some("Alpha"));
        assert_eq!(b.title.as_deref(), Some("Beta"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn apply_syncs_db_and_keeps_user_data_and_hash() {
        let (dir, mut db, ids) = setup("sync");
        let path = db
            .tracks_by_ids(&ids)
            .unwrap()
            .into_iter()
            .find(|t| t.title.as_deref() == Some("Alpha"))
            .unwrap()
            .path;
        let alpha_id = db.track_by_path(&path).unwrap().unwrap().id;
        db.set_rating(&path, Some(80)).unwrap();
        db.set_favorite(&path, true).unwrap();
        db.record_play(&path).unwrap();
        db.set_custom(&path, 1, Some("keep me")).unwrap();
        let hash = crate::hash::audio_hash(Path::new(&path)).unwrap();
        let (mtime, size) = crate::library::stamp(Path::new(&path)).unwrap();
        db.store_hash(&path, mtime, size, Some(&hash)).unwrap();
        let pl = db.create_playlist("Keep", None).unwrap();
        db.playlist_add(pl, std::slice::from_ref(&path)).unwrap();

        let plan = plan(
            &db,
            &PlanRequest {
                ids: vec![alpha_id],
                changes: TagChanges {
                    title: FieldChange::Set("Renamed".into()),
                    year: FieldChange::Set(1999),
                    ..TagChanges::default()
                },
                ..PlanRequest::default()
            },
        )
        .unwrap();
        let result = apply(&mut db, &plan.id, true).unwrap();
        assert_eq!(result.written, 1);
        let row = db.track_by_path(&path).unwrap().unwrap();
        assert_eq!(row.title.as_deref(), Some("Renamed"));
        assert_eq!(row.year, Some(1999));
        assert_eq!(row.rating, Some(80));
        assert!(row.favorite);
        assert_eq!(row.play_count, 1);
        assert_eq!(row.custom1.as_deref(), Some("keep me"));
        assert_eq!(
            db.audio_hash_of(&path).unwrap().as_deref(),
            Some(hash.as_str())
        );
        assert_eq!(
            db.pending_hash_count().unwrap(),
            1,
            "the other file still needs a hash"
        );
        let listed = db
            .source_page(&crate::db::Source::Playlist { id: pl }, 0, 10)
            .unwrap();
        assert_eq!(listed.len(), 1);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn cover_embed_size_cap_and_undo_restores_tags_and_cover() {
        let (dir, mut db, ids) = setup("cover");
        let png = dir.join("cover.png");
        io::write_temp_png(&png);
        let huge = dir.join("huge.jpg");
        std::fs::write(&huge, vec![0xFFu8; (COVER_MAX_BYTES as usize) + 10]).unwrap();
        let alpha = db
            .tracks_by_ids(&ids)
            .unwrap()
            .into_iter()
            .find(|t| t.title.as_deref() == Some("Alpha"))
            .unwrap();
        let err = plan(
            &db,
            &PlanRequest {
                ids: vec![alpha.id],
                cover: Some(CoverChange {
                    path: Some(huge.to_string_lossy().into()),
                    remove: false,
                }),
                ..PlanRequest::default()
            },
        )
        .unwrap_err();
        assert!(err.contains("limit"), "{err}");

        let plan = plan(
            &db,
            &PlanRequest {
                ids: vec![alpha.id],
                changes: TagChanges {
                    title: FieldChange::Set("With Art".into()),
                    ..TagChanges::default()
                },
                cover: Some(CoverChange {
                    path: Some(png.to_string_lossy().into()),
                    remove: false,
                }),
                ..PlanRequest::default()
            },
        )
        .unwrap();
        assert!(!plan.tracks[0].cover_before.present);
        assert!(plan.tracks[0].cover_after.present);
        let applied = apply(&mut db, &plan.id, true).unwrap();
        let path = dir.join("a.wav");
        let (snap, cover, pics) = io::read_snapshot(&path).unwrap();
        assert_eq!(snap.title.as_deref(), Some("With Art"));
        assert!(cover.present);
        assert!(!pics.is_empty());
        assert!(db.track_by_id(alpha.id).unwrap().unwrap().has_art);

        undo(&mut db, Some(&applied.batch_id)).unwrap();
        let (snap, cover, pics) = io::read_snapshot(&path).unwrap();
        assert_eq!(snap.title.as_deref(), Some("Alpha"));
        assert!(!cover.present);
        assert!(pics.is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn skips_readonly_and_missing_without_aborting_others() {
        let (dir, mut db, ids) = setup("skip");
        let a = dir.join("a.wav");
        let b = dir.join("b.wav");
        let mut perms = std::fs::metadata(&a).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&a, perms).unwrap();
        std::fs::remove_file(&b).unwrap();

        // Re-scan would drop b; keep the db rows and plan by id.
        let plan = plan(
            &db,
            &PlanRequest {
                ids: ids.clone(),
                changes: TagChanges {
                    genre: FieldChange::Set("Jazz".into()),
                    ..TagChanges::default()
                },
                ..PlanRequest::default()
            },
        )
        .unwrap();
        assert_eq!(plan.writable, 0);
        assert_eq!(plan.skipped, 2);
        assert!(plan.tracks.iter().any(|t| {
            t.skip_reason
                .as_deref()
                .is_some_and(|r| r.contains("read-only"))
        }));
        assert!(plan.tracks.iter().any(|t| {
            t.skip_reason
                .as_deref()
                .is_some_and(|r| r.contains("missing") || r.contains("offline"))
        }));

        // Restore write bit so cleanup can delete the file.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&a).unwrap().permissions();
            perms.set_mode(0o644);
            std::fs::set_permissions(&a, perms).unwrap();
        }
        #[cfg(not(unix))]
        {
            let mut perms = std::fs::metadata(&a).unwrap().permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            std::fs::set_permissions(&a, perms).unwrap();
        }
        let _ = apply(&mut db, &plan.id, true);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn mixed_batch_writes_valid_tracks_and_skips_bad_ones() {
        let (dir, mut db, ids) = setup("mixed");
        let rows = db.tracks_by_ids(&ids).unwrap();
        let alpha = rows
            .iter()
            .find(|t| t.title.as_deref() == Some("Alpha"))
            .unwrap();
        let beta = rows
            .iter()
            .find(|t| t.title.as_deref() == Some("Beta"))
            .unwrap();
        std::fs::remove_file(&beta.path).unwrap();
        let plan = plan(
            &db,
            &PlanRequest {
                ids: ids.clone(),
                changes: TagChanges {
                    genre: FieldChange::Set("Jazz".into()),
                    ..TagChanges::default()
                },
                ..PlanRequest::default()
            },
        )
        .unwrap();
        assert_eq!(plan.writable, 1);
        assert_eq!(plan.skipped, 1);
        let result = apply(&mut db, &plan.id, true).unwrap();
        assert_eq!(result.written, 1);
        let snap = io::read_snapshot(Path::new(&alpha.path)).unwrap().0;
        assert_eq!(snap.genre.as_deref(), Some("Jazz"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn apply_requires_confirm_and_plan_id() {
        let (dir, mut db, ids) = setup("confirm");
        let plan = plan(
            &db,
            &PlanRequest {
                ids: vec![ids[0]],
                changes: TagChanges {
                    title: FieldChange::Set("X".into()),
                    ..TagChanges::default()
                },
                ..PlanRequest::default()
            },
        )
        .unwrap();
        assert!(apply(&mut db, &plan.id, false).is_err());
        assert!(apply(&mut db, "no-such-plan", true).is_err());
        apply(&mut db, &plan.id, true).unwrap();
        assert!(apply(&mut db, &plan.id, true).is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn field_change_json_null_clears_and_missing_stays() {
        let set: TagChanges = serde_json::from_str(r#"{"title":"Hello"}"#).unwrap();
        assert_eq!(set.title, FieldChange::Set("Hello".into()));
        assert_eq!(set.artist, FieldChange::Unchanged);
        let clear: TagChanges = serde_json::from_str(r#"{"title":null}"#).unwrap();
        assert_eq!(clear.title, FieldChange::Clear);
    }
}
