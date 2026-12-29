//! Acoustic fingerprinting (Chromaprint-compatible), AcoustID and MusicBrainz lookups.
//!
//! Fingerprinting is local and offline. Network lookups are opt-in, send fingerprints rather
//! than audio, and write only to the database unless the user confirms a tag or art write-back
//! through the existing preview, confirm and undo journal.

pub mod acoustid;
pub mod art;
pub mod auth;
pub mod chromaprint;
pub mod detect;
pub mod duplicates;
pub mod http;
#[cfg(test)]
pub mod mock;
pub mod musicbrainz;
pub mod review;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::db::{Db, FingerprintRow, FpMatchRow, ReviewRow};
use crate::ingest;
use crate::tags;

use acoustid::{AcoustidClient, best_hit};
use auth::Credentials;
use detect::{DEFAULT_THRESHOLD, detect};
use musicbrainz::{MbClient, meta_from_recording};
use review::{ReviewRules, changes_for, fill_queue};

/// Live status of a fingerprint or lookup job.
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FpStatus {
    pub running: bool,
    pub phase: String,
    pub done: usize,
    pub total: usize,
    pub error: Option<String>,
    pub computed: usize,
    pub skipped: usize,
    pub failed: usize,
    pub looked_up: usize,
}

/// Shared job state.
pub struct FingerprintState {
    pub running: AtomicBool,
    pub cancel: AtomicBool,
    pub status: Mutex<FpStatus>,
    pub acoustid_base: Mutex<String>,
    pub mb_base: Mutex<String>,
    pub caa_base: Mutex<String>,
}

impl FingerprintState {
    pub fn new() -> Self {
        Self {
            running: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            status: Mutex::new(FpStatus {
                phase: "idle".into(),
                ..FpStatus::default()
            }),
            acoustid_base: Mutex::new(
                std::env::var("TUNECRAFT_ACOUSTID_BASE")
                    .unwrap_or_else(|_| acoustid::DEFAULT_BASE.into()),
            ),
            mb_base: Mutex::new(
                std::env::var("TUNECRAFT_MB_BASE").unwrap_or_else(|_| musicbrainz::MB_BASE.into()),
            ),
            caa_base: Mutex::new(
                std::env::var("TUNECRAFT_CAA_BASE")
                    .unwrap_or_else(|_| musicbrainz::CAA_BASE.into()),
            ),
        }
    }

    pub fn snapshot(&self) -> FpStatus {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    fn set<F: FnOnce(&mut FpStatus)>(&self, f: F) {
        if let Ok(mut s) = self.status.lock() {
            f(&mut s);
        }
    }
}

impl Default for FingerprintState {
    fn default() -> Self {
        Self::new()
    }
}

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

/// Options for a fingerprint / lookup pass.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RunRequest {
    pub lookup: bool,
    pub threshold: f64,
    pub rules: ReviewRules,
}

impl Default for RunRequest {
    fn default() -> Self {
        Self {
            lookup: false,
            threshold: DEFAULT_THRESHOLD,
            rules: ReviewRules::default(),
        }
    }
}

/// Parallel fingerprint of pending files. Decode runs on a thread pool; SQLite writes stay
/// on the caller thread. Unchanged files (size, mtime, hash) are skipped.
pub fn run_fingerprint_parallel(
    db: &Db,
    state: &FingerprintState,
    cancel: &AtomicBool,
) -> Result<FpStatus, String> {
    let pending = db.pending_fingerprints()?;
    state.set(|s| {
        s.running = true;
        s.phase = "fingerprint".into();
        s.done = 0;
        s.total = pending.len();
        s.error = None;
        s.computed = 0;
        s.skipped = 0;
        s.failed = 0;
    });

    // Hash + skip check first (cheap), then decode remaining files in parallel.
    let mut todo = Vec::new();
    let mut skipped = 0usize;
    for t in pending {
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        let path = Path::new(&t.path);
        if !path.is_file() {
            skipped += 1;
            continue;
        }
        let hash = ingest::sha256_file(path).ok();
        if let Some(existing) = db.fingerprint_of(&t.path)?
            && existing.mtime == t.mtime
            && existing.size == t.size
            && (existing.hash.is_none() || existing.hash == hash)
            && existing.error.is_none()
            && !existing.fingerprint.is_empty()
        {
            skipped += 1;
            continue;
        }
        todo.push((t, hash));
    }
    state.set(|s| {
        s.skipped = skipped;
        s.total = todo.len() + skipped;
        s.done = skipped;
    });

    let computed: Vec<_> = todo
        .par_iter()
        .map(|(t, hash)| {
            if cancel.load(Ordering::SeqCst) {
                return (t.clone(), hash.clone(), Err("cancelled".into()));
            }
            (
                t.clone(),
                hash.clone(),
                chromaprint::fingerprint_file(Path::new(&t.path)),
            )
        })
        .collect();

    let mut ok_n = 0usize;
    let mut fail_n = 0usize;
    for (i, (t, hash, result)) in computed.into_iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            state.set(|s| {
                s.running = false;
                s.phase = "cancelled".into();
            });
            return Ok(state.snapshot());
        }
        match result {
            Ok(c) => {
                db.store_fingerprint(&FingerprintRow {
                    path: t.path,
                    mtime: t.mtime,
                    size: t.size,
                    hash,
                    duration_ms: c.duration_ms,
                    duration_sec: c.duration_sec,
                    fingerprint: c.encoded,
                    raw: c.raw,
                    computed_at: now_ms(),
                    error: None,
                })?;
                ok_n += 1;
            }
            Err(e) => {
                db.store_fingerprint(&FingerprintRow {
                    path: t.path,
                    mtime: t.mtime,
                    size: t.size,
                    hash,
                    duration_ms: t.duration_ms.unwrap_or(0),
                    duration_sec: t.duration_ms.map(|d| (d / 1000).max(1)).unwrap_or(1),
                    fingerprint: String::new(),
                    raw: Vec::new(),
                    computed_at: now_ms(),
                    error: Some(e),
                })?;
                fail_n += 1;
            }
        }
        state.set(|s| {
            s.done = skipped + i + 1;
            s.computed = ok_n;
            s.failed = fail_n;
        });
    }
    state.set(|s| {
        s.running = false;
        s.phase = if cancel.load(Ordering::SeqCst) {
            "cancelled".into()
        } else {
            "done".into()
        };
    });
    Ok(state.snapshot())
}

/// Look up stored fingerprints. Opt-in network. Writes matches, mismatches and the review queue.
pub fn run_lookup(
    db: &Db,
    data_dir: &Path,
    state: &FingerprintState,
    req: &RunRequest,
    cancel: &AtomicBool,
) -> Result<FpStatus, String> {
    let creds = auth::load(data_dir);
    if !creds.connected() {
        return Err("set an AcoustID application API key in Settings first".into());
    }
    let acoustid_base = state
        .acoustid_base
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| acoustid::DEFAULT_BASE.into());
    let mb_base = state
        .mb_base
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| musicbrainz::MB_BASE.into());
    let caa_base = state
        .caa_base
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| musicbrainz::CAA_BASE.into());
    let acoustid = AcoustidClient::new(acoustid_base);
    let mb = MbClient::new(mb_base, caa_base);
    let prints = db.list_fingerprints()?;
    let todo: Vec<_> = prints
        .into_iter()
        .filter(|p| p.error.is_none() && !p.fingerprint.is_empty())
        .collect();
    state.set(|s| {
        s.running = true;
        s.phase = "lookup".into();
        s.done = 0;
        s.total = todo.len();
        s.looked_up = 0;
        s.error = None;
    });
    db.clear_pending_review()?;
    for (i, fp) in todo.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            state.set(|s| {
                s.running = false;
                s.phase = "cancelled".into();
            });
            return Ok(state.snapshot());
        }
        if let Err(e) = lookup_one(db, &acoustid, &mb, &creds, fp, req) {
            state.set(|s| s.error = Some(e));
        }
        state.set(|s| {
            s.done = i + 1;
            s.looked_up = i + 1;
        });
    }
    let _ = art::scan_offers(db, &mb, data_dir, art::LOW_RES_PX);
    state.set(|s| {
        s.running = false;
        s.phase = "done".into();
    });
    Ok(state.snapshot())
}

fn lookup_one(
    db: &Db,
    acoustid: &AcoustidClient,
    mb: &MbClient,
    creds: &Credentials,
    fp: &FingerprintRow,
    req: &RunRequest,
) -> Result<(), String> {
    let answer = acoustid.lookup(db, creds, &fp.fingerprint, fp.duration_sec)?;
    let candidates = answer.get("results").cloned().unwrap_or_else(|| json!([]));
    let Some((id, score, recording, release, _)) = best_hit(&answer) else {
        db.store_fp_match(&FpMatchRow {
            path: fp.path.clone(),
            acoustid: None,
            score: None,
            recording_mbid: None,
            release_mbid: None,
            candidates_json: candidates.to_string(),
            metadata_json: None,
            mismatch_json: None,
            looked_up_at: Some(now_ms()),
        })?;
        return Ok(());
    };
    let mut meta = musicbrainz::RecordingMeta::default();
    if let Some(ref rec_id) = recording {
        let rec = mb.recording(db, rec_id)?;
        if !rec.is_null() {
            meta = meta_from_recording(&rec, release.as_deref());
        }
    }
    if meta.release_mbid.is_none() {
        meta.release_mbid = release.clone();
    }
    if let Some(ref rel) = meta.release_mbid {
        meta.cover_available = mb.cover_available(db, rel).unwrap_or(false);
        if meta.album.is_none()
            && let Ok(rel_json) = mb.release(db, rel)
            && !rel_json.is_null()
        {
            meta.album = rel_json
                .get("title")
                .and_then(|s| s.as_str())
                .map(str::to_string);
        }
    }
    meta.recording_mbid = recording.clone().or(meta.recording_mbid);
    let track = db
        .track_by_path(&fp.path)?
        .ok_or_else(|| format!("not in the library: {}", fp.path))?;
    let mismatches = detect(&track, &meta, score, req.threshold);
    db.store_fp_match(&FpMatchRow {
        path: fp.path.clone(),
        acoustid: Some(id),
        score: Some(score),
        recording_mbid: recording,
        release_mbid: meta.release_mbid.clone(),
        candidates_json: candidates.to_string(),
        metadata_json: serde_json::to_string(&meta).ok(),
        mismatch_json: serde_json::to_string(&mismatches).ok(),
        looked_up_at: Some(now_ms()),
    })?;
    if score >= req.threshold {
        fill_queue(db, &track, &meta, score, &mismatches, &req.rules)?;
    }
    Ok(())
}

/// Results for the UI / API.
pub fn results_json(db: &Db) -> Result<Value, String> {
    let prints = db.list_fingerprints()?;
    let matches = db.list_fp_matches()?;
    let dups = duplicates::group(db, duplicates::SIMILARITY_THRESHOLD)?;
    let review = db.list_review(None)?;
    let art = db.list_art_offers()?;
    Ok(json!({
        "fingerprints": prints.len(),
        "matches": matches,
        "mismatches": matches.iter().filter(|m| {
            m.mismatch_json.as_deref().is_some_and(|s| s != "[]" && s != "null")
        }).count(),
        "acousticDuplicates": dups,
        "review": review,
        "artOffers": art,
    }))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WritebackRequest {
    /// `db` writes the catalog only. `tags` builds a tag-write plan.
    #[serde(default = "default_db")]
    pub target: String,
    #[serde(default)]
    pub paths: Vec<String>,
}

fn default_db() -> String {
    "db".into()
}

/// Build a write-back preview from accepted review rows. Does not write files.
pub fn plan_writeback(db: &Db, req: &WritebackRequest) -> Result<Value, String> {
    let accepted = db.list_review(Some("accepted"))?;
    if accepted.is_empty() {
        return Err("no accepted review rows".into());
    }
    let mut by_path: std::collections::BTreeMap<String, Vec<ReviewRow>> =
        std::collections::BTreeMap::new();
    for row in accepted {
        if !req.paths.is_empty() && !req.paths.iter().any(|p| p == &row.path) {
            continue;
        }
        by_path.entry(row.path.clone()).or_default().push(row);
    }
    if by_path.is_empty() {
        return Err("no accepted review rows for those paths".into());
    }
    let id = new_id()?;
    if req.target == "tags" {
        let edits: Vec<tags::TrackEdit> = by_path
            .iter()
            .map(|(path, rows)| tags::TrackEdit {
                path: path.clone(),
                changes: changes_for(rows),
                cover: None,
            })
            .collect();
        let tag_plan = tags::plan_edits(db, &edits)?;
        let plan_json = serde_json::to_string(&json!({
            "target": "tags",
            "tagPlan": tag_plan,
            "paths": by_path.keys().cloned().collect::<Vec<_>>(),
        }))
        .map_err(|e| e.to_string())?;
        db.save_fp_plan(&id, "writeback", &plan_json, Some(&tag_plan.id))?;
        return Ok(json!({
            "id": id,
            "target": "tags",
            "touchesDisk": true,
            "tagPlan": tag_plan,
        }));
    }
    let preview: Vec<Value> = by_path
        .iter()
        .map(|(path, rows)| {
            json!({
                "path": path,
                "fields": rows,
            })
        })
        .collect();
    let plan_json = serde_json::to_string(&json!({
        "target": "db",
        "preview": preview,
    }))
    .map_err(|e| e.to_string())?;
    db.save_fp_plan(&id, "writeback", &plan_json, None)?;
    Ok(json!({
        "id": id,
        "target": "db",
        "touchesDisk": false,
        "preview": preview,
    }))
}

/// Apply a planned write-back. Tag writes need `confirm`.
pub fn apply_writeback(db: &mut Db, plan_id: &str, confirm: bool) -> Result<Value, String> {
    let plan = db
        .load_fp_plan(plan_id)?
        .ok_or_else(|| format!("unknown plan id {plan_id}"))?;
    if plan.status != "planned" {
        return Err("this plan was already applied or undone".into());
    }
    let body: Value = serde_json::from_str(&plan.plan_json).map_err(|e| e.to_string())?;
    if body["target"] == "tags" {
        if !confirm {
            return Err("confirm must be true to write tags".into());
        }
        let tag_id = plan.tag_plan_id.clone().ok_or("plan has no tag plan id")?;
        let result = tags::apply(db, &tag_id, true)?;
        db.mark_fp_plan(plan_id, "applied", Some(&result.batch_id))?;
        return serde_json::to_value(result).map_err(|e| e.to_string());
    }
    // Database-only: snapshot current values into the plan journal by rewriting plan_json.
    if let Some(preview) = body["preview"].as_array() {
        for item in preview {
            let path = item["path"].as_str().unwrap_or("");
            let fields = item["fields"].as_array().cloned().unwrap_or_default();
            let mut title = None;
            let mut artist = None;
            let mut album = None;
            let mut album_artist = None;
            let mut year = None;
            let mut track_no = None;
            let mut disc_no = None;
            for f in fields {
                let val = f["proposedValue"].as_str().map(str::to_string);
                match f["field"].as_str().unwrap_or("") {
                    "title" => title = val,
                    "artist" => artist = val,
                    "album" => album = val,
                    "album_artist" => album_artist = val,
                    "year" => year = val.and_then(|s| s.parse().ok()),
                    "track_no" => track_no = val.and_then(|s| s.parse().ok()),
                    "disc_no" => disc_no = val.and_then(|s| s.parse().ok()),
                    _ => {}
                }
            }
            db.update_track_tags(
                path,
                title.as_deref(),
                artist.as_deref(),
                album.as_deref(),
                album_artist.as_deref(),
                year,
                track_no,
                disc_no,
            )?;
        }
    }
    db.mark_fp_plan(plan_id, "applied", None)?;
    Ok(json!({ "ok": true, "target": "db", "planId": plan_id }))
}

pub fn undo_writeback(db: &mut Db, plan_id: &str) -> Result<Value, String> {
    let plan = db
        .load_fp_plan(plan_id)?
        .ok_or_else(|| format!("unknown plan id {plan_id}"))?;
    if plan.status != "applied" && plan.status != "partial" {
        return Err("this plan is not applied".into());
    }
    if let Some(batch) = plan.batch_id.as_deref() {
        let result = tags::undo(db, Some(batch))?;
        db.mark_fp_plan(plan_id, "undone", None)?;
        return serde_json::to_value(result).map_err(|e| e.to_string());
    }
    // DB-only undo: restore current_value from the preview.
    let body: Value = serde_json::from_str(&plan.plan_json).map_err(|e| e.to_string())?;
    if let Some(preview) = body["preview"].as_array() {
        for item in preview {
            let path = item["path"].as_str().unwrap_or("");
            let fields = item["fields"].as_array().cloned().unwrap_or_default();
            let mut title = None;
            let mut artist = None;
            let mut album = None;
            let mut album_artist = None;
            let mut year = None;
            let mut track_no = None;
            let mut disc_no = None;
            for f in fields {
                let val = f["currentValue"].as_str().map(str::to_string);
                match f["field"].as_str().unwrap_or("") {
                    "title" => title = val.or(Some(String::new())),
                    "artist" => artist = val.or(Some(String::new())),
                    "album" => album = val.or(Some(String::new())),
                    "album_artist" => album_artist = val.or(Some(String::new())),
                    "year" => year = val.and_then(|s| s.parse().ok()).or(Some(0)),
                    "track_no" => track_no = val.and_then(|s| s.parse().ok()).or(Some(0)),
                    "disc_no" => disc_no = val.and_then(|s| s.parse().ok()).or(Some(0)),
                    _ => {}
                }
            }
            // Empty string means restore blank; update_track_tags uses COALESCE so pass Some.
            db.update_track_tags(
                path,
                title.as_deref(),
                artist.as_deref(),
                album.as_deref(),
                album_artist.as_deref(),
                year,
                track_no,
                disc_no,
            )?;
        }
    }
    db.mark_fp_plan(plan_id, "undone", None)?;
    Ok(json!({ "ok": true, "planId": plan_id }))
}

/// Start a background fingerprint job (and optional lookup).
pub fn start_job(
    state: Arc<FingerprintState>,
    data_dir: PathBuf,
    req: RunRequest,
) -> Result<(), String> {
    if state.running.swap(true, Ordering::SeqCst) {
        return Err("a fingerprint job is already running".into());
    }
    state.cancel.store(false, Ordering::SeqCst);
    std::thread::Builder::new()
        .name("tunecraft-fingerprint".into())
        .spawn(move || {
            let result = (|| {
                let db = Db::open(&data_dir.join("library.db"))?;
                run_fingerprint_parallel(&db, &state, &state.cancel)?;
                if req.lookup && !state.cancel.load(Ordering::SeqCst) {
                    run_lookup(&db, &data_dir, &state, &req, &state.cancel)?;
                }
                Ok::<(), String>(())
            })();
            if let Err(e) = result {
                state.set(|s| {
                    s.running = false;
                    s.phase = "error".into();
                    s.error = Some(e);
                });
            }
            state.running.store(false, Ordering::SeqCst);
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn cancel_job(state: &FingerprintState) {
    state.cancel.store(true, Ordering::SeqCst);
}

/// Plan quarantining extras from acoustic duplicate groups, via the existing organize engine.
pub fn plan_quarantine_extras(
    db: &Db,
    data_dir: &Path,
    quarantine_root: &str,
    library_folders: &[String],
) -> Result<ingest::organize::OrganizePlan, String> {
    let groups = duplicates::group(db, duplicates::SIMILARITY_THRESHOLD)?;
    let extras: Vec<String> = groups.into_iter().flat_map(|g| g.extras).collect();
    if extras.is_empty() {
        return Err("no acoustic duplicate extras to quarantine".into());
    }
    ingest::organize::plan(
        db,
        data_dir,
        &ingest::organize::OrganizeRequest {
            mode: "leave_in_place".into(),
            paths: extras.clone(),
            quarantine_root: Some(quarantine_root.into()),
            quarantine_paths: extras,
            ..ingest::organize::OrganizeRequest::default()
        },
        library_folders,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Track;
    use crate::fingerprint::chromaprint::write_tone;
    use crate::fingerprint::mock::MockMeta;

    fn temp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "tunecraft-fp-{name}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn incremental_fingerprint_skips_unchanged_and_suno_rows() {
        let dir = temp("incr");
        let wav = dir.join("tone.wav");
        write_tone(&wav, 440.0, 8.0, 44100);
        let mut db = Db::open(&dir.join("library.db")).unwrap();
        let (mtime, size) = crate::library::stamp(&wav).unwrap();
        db.apply(
            &[Track {
                path: wav.to_string_lossy().into(),
                mtime,
                size,
                title: Some("Tone".into()),
                duration_ms: Some(8000),
                ..Track::default()
            }],
            &[],
        )
        .unwrap();
        db.apply(
            &[Track {
                path: "suno://clip-a".into(),
                title: Some("Cloud".into()),
                ..Track::default()
            }],
            &[],
        )
        .unwrap();
        db.exec_for_test(
            "UPDATE tracks SET source = 'suno', suno_id = 'clip-a' WHERE path = 'suno://clip-a'",
        )
        .unwrap();
        let state = FingerprintState::new();
        let cancel = AtomicBool::new(false);
        let st = run_fingerprint_parallel(&db, &state, &cancel).unwrap();
        assert!(st.computed >= 1, "{st:?}");
        let first = db.fingerprint_of(wav.to_str().unwrap()).unwrap().unwrap();
        assert!(!first.fingerprint.is_empty());
        let st2 = run_fingerprint_parallel(&db, &state, &cancel).unwrap();
        assert_eq!(st2.computed, 0, "{st2:?}");
        assert!(db.fingerprint_of("suno://clip-a").unwrap().is_none());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn lookup_uses_cache_and_fills_review_from_mock() {
        let dir = temp("lookup");
        let wav = dir.join("wrong.wav");
        write_tone(&wav, 440.0, 8.0, 44100);
        let mut db = Db::open(&dir.join("library.db")).unwrap();
        let (mtime, size) = crate::library::stamp(&wav).unwrap();
        db.apply(
            &[Track {
                path: wav.to_string_lossy().into(),
                mtime,
                size,
                title: Some("Time".into()),
                artist: Some("Someone".into()),
                album: Some("Animals".into()),
                track_no: Some(1),
                duration_ms: Some(8000),
                ..Track::default()
            }],
            &[],
        )
        .unwrap();
        auth::connect(&dir, "test-client", "test-user").unwrap();
        let mock = MockMeta::start();
        let state = FingerprintState::new();
        *state.acoustid_base.lock().unwrap() = mock.acoustid.clone();
        *state.mb_base.lock().unwrap() = mock.mb.clone();
        *state.caa_base.lock().unwrap() = mock.caa.clone();
        let cancel = AtomicBool::new(false);
        run_fingerprint_parallel(&db, &state, &cancel).unwrap();
        let req = RunRequest {
            lookup: true,
            ..RunRequest::default()
        };
        run_lookup(&db, &dir, &state, &req, &cancel).unwrap();
        let m = db
            .fp_match_of(wav.to_str().unwrap())
            .unwrap()
            .expect("match");
        assert_eq!(m.acoustid.as_deref(), Some("acoustid-1"));
        assert!(m.score.unwrap() > 0.9);
        let hits_after_first = mock.hits("/v2/lookup");
        assert!(hits_after_first >= 1);
        run_lookup(&db, &dir, &state, &req, &cancel).unwrap();
        assert_eq!(
            mock.hits("/v2/lookup"),
            hits_after_first,
            "second lookup must use the SQLite cache"
        );
        let review = db.list_review(Some("pending")).unwrap();
        assert!(
            review.iter().any(|r| r.field == "title"),
            "expected a title proposal, got {review:?}"
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn acoustid_429_backs_off_then_succeeds() {
        let mock = MockMeta::start_with_429(1);
        let dir = temp("429");
        let db = Db::open(&dir.join("library.db")).unwrap();
        let creds = Credentials {
            client_key: "k".into(),
            user_key: String::new(),
        };
        let client = AcoustidClient::new(&mock.acoustid);
        let v = client.lookup(&db, &creds, "fp", 8).unwrap();
        assert_eq!(v["status"], "ok");
        assert!(mock.hits("/v2/lookup") >= 2);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn empty_json_body_is_retried() {
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicU32, Ordering};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let n = std::sync::Arc::new(AtomicU32::new(0));
        let n2 = n.clone();
        std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let _ = crate::testhttp::read_request(&mut stream);
                let hit = n2.fetch_add(1, Ordering::SeqCst);
                if hit == 0 {
                    crate::testhttp::write_response(&mut stream, 200, "application/json", b"");
                } else {
                    crate::testhttp::write_response(
                        &mut stream,
                        200,
                        "application/json",
                        br#"{"status":"ok","results":[]}"#,
                    );
                }
            }
        });
        let dir = temp("empty");
        let db = Db::open(&dir.join("library.db")).unwrap();
        let creds = Credentials {
            client_key: "k".into(),
            user_key: String::new(),
        };
        let client = AcoustidClient::new(format!("http://127.0.0.1:{port}"));
        let v = client.lookup(&db, &creds, "fp", 8).unwrap();
        assert_eq!(v["status"], "ok");
        assert!(n.load(Ordering::SeqCst) >= 2);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn writeback_db_and_tags_round_trip() {
        let dir = temp("wb");
        let wav = dir.join("song.wav");
        write_tone(&wav, 440.0, 2.0, 44100);
        {
            use lofty::prelude::*;
            use lofty::probe::Probe;
            use lofty::tag::{Tag, TagType};
            let mut tagged = Probe::open(&wav).unwrap().read().unwrap();
            if tagged.primary_tag().is_none() {
                tagged.insert_tag(Tag::new(TagType::Id3v2));
            }
            let tag = tagged.primary_tag_mut().unwrap();
            tag.set_title("Old".into());
            tag.set_artist("Old Artist".into());
            tagged
                .save_to_path(&wav, lofty::config::WriteOptions::default())
                .unwrap();
        }
        let mut db = Db::open(&dir.join("library.db")).unwrap();
        let (mtime, size) = crate::library::stamp(&wav).unwrap();
        db.apply(
            &[Track {
                path: wav.to_string_lossy().into(),
                mtime,
                size,
                title: Some("Old".into()),
                artist: Some("Old Artist".into()),
                ..Track::default()
            }],
            &[],
        )
        .unwrap();
        db.upsert_review(&ReviewRow {
            id: 0,
            path: wav.to_string_lossy().into(),
            field: "title".into(),
            current_value: Some("Old".into()),
            proposed_value: Some("Money".into()),
            source: Some("musicbrainz".into()),
            confidence: Some(0.99),
            reason: Some("test".into()),
            status: "accepted".into(),
        })
        .unwrap();
        let plan = plan_writeback(
            &db,
            &WritebackRequest {
                target: "db".into(),
                paths: vec![],
            },
        )
        .unwrap();
        let id = plan["id"].as_str().unwrap().to_string();
        apply_writeback(&mut db, &id, false).unwrap();
        let row = db.track_by_path(wav.to_str().unwrap()).unwrap().unwrap();
        assert_eq!(row.title.as_deref(), Some("Money"));
        undo_writeback(&mut db, &id).unwrap();
        let row = db.track_by_path(wav.to_str().unwrap()).unwrap().unwrap();
        assert_eq!(row.title.as_deref(), Some("Old"));

        db.upsert_review(&ReviewRow {
            id: 0,
            path: wav.to_string_lossy().into(),
            field: "title".into(),
            current_value: Some("Old".into()),
            proposed_value: Some("Money".into()),
            source: Some("musicbrainz".into()),
            confidence: Some(0.99),
            reason: Some("test".into()),
            status: "accepted".into(),
        })
        .unwrap();
        let plan = plan_writeback(
            &db,
            &WritebackRequest {
                target: "tags".into(),
                paths: vec![],
            },
        )
        .unwrap();
        let id = plan["id"].as_str().unwrap().to_string();
        assert!(apply_writeback(&mut db, &id, false).is_err());
        apply_writeback(&mut db, &id, true).unwrap();
        let snap = tags::io::read_snapshot(&wav).unwrap().0;
        assert_eq!(snap.title.as_deref(), Some("Money"));
        undo_writeback(&mut db, &id).unwrap();
        let snap = tags::io::read_snapshot(&wav).unwrap().0;
        assert_eq!(snap.title.as_deref(), Some("Old"));
        std::fs::remove_dir_all(dir).ok();
    }
}
