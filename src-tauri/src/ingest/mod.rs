//! Ingest, forensic audit, and the safe file organizer.
//!
//! A catalog pass reads music files only. Organize, rename, copy and quarantine are a
//! separate plan → preview → confirm → undo flow; they never run as part of the default
//! zero-touch pass. Tag write-back stays a separate confirmed flow. Acoustic fingerprinting
//! is a separate local pass; network lookups are opt-in.

pub mod fsops;
pub mod integrity;
pub mod options;
pub mod organize;
pub mod sidecar;
pub mod template;

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::db::{Db, DuplicateReport};
use crate::library::{self, WalkOptions};
use integrity::DeepResult;
use options::IngestOptions;

pub use options::{IngestOptions as Options, capabilities_json};

/// Live status of the ingest job.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestStatus {
    pub running: bool,
    pub phase: String,
    pub done: usize,
    pub total: usize,
    pub error: Option<String>,
    pub summary: Option<IngestSummary>,
}

impl Default for IngestStatus {
    fn default() -> Self {
        Self {
            running: false,
            phase: "idle".into(),
            done: 0,
            total: 0,
            error: None,
            summary: None,
        }
    }
}

/// What a finished ingest pass did.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestSummary {
    pub files_found: usize,
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub removed: usize,
    pub failed: usize,
    pub problems: usize,
    pub hashed_audio: usize,
    pub hashed_files: usize,
    pub deep_checked: usize,
    pub deep_failed: usize,
    pub exact_duplicate_groups: usize,
    pub audio_duplicate_groups: usize,
    pub skipped_offline: usize,
    pub imported_playlists: usize,
    pub elapsed_ms: u64,
    pub touches_disk: bool,
    pub report_dir: Option<String>,
}

/// Shared job state (the UI, API and a background thread).
pub struct IngestState {
    pub running: AtomicBool,
    pub cancel: AtomicBool,
    pub status: Mutex<IngestStatus>,
}

impl IngestState {
    pub fn new() -> Self {
        Self {
            running: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            status: Mutex::new(IngestStatus::default()),
        }
    }

    pub fn snapshot(&self) -> IngestStatus {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    fn set<F: FnOnce(&mut IngestStatus)>(&self, f: F) {
        if let Ok(mut s) = self.status.lock() {
            f(&mut s);
        }
    }
}

impl Default for IngestState {
    fn default() -> Self {
        Self::new()
    }
}

/// Dry-run: validate paths and report what a pass would do. Does not scan.
pub fn plan(options: &IngestOptions, library_folders: &[String]) -> Result<Value, String> {
    if let Some(bad) = options.unimplemented_writers().first() {
        let hint = if bad.contains("organize") || bad.contains("copy") {
            format!("{bad}. A catalog pass stays read-only.")
        } else {
            format!("{bad} is not built yet; run a zero-touch catalog first")
        };
        return Ok(json!({
            "ok": false,
            "touches_disk": options.touches_disk(),
            "uses_network": options.uses_network(),
            "error": hint,
            "options": options,
        }));
    }
    let roots = resolve_roots(options, library_folders)?;
    let walk = walk_options(options);
    let mut targets = Vec::new();
    let mut files_found = 0usize;
    let mut skipped_offline = 0usize;
    for root in &roots {
        if !library::root_online(root) {
            if options.skip_offline {
                skipped_offline += 1;
                targets.push(json!({
                    "path": root.to_string_lossy(),
                    "online": false,
                    "files": 0,
                }));
                continue;
            }
            return Err(format!("{} is not an available folder", root.display()));
        }
        let found = library::find_files(root, walk)?;
        files_found += found.len();
        targets.push(json!({
            "path": root.to_string_lossy(),
            "online": true,
            "files": found.len(),
        }));
    }
    Ok(json!({
        "ok": true,
        "touches_disk": false,
        "uses_network": options.uses_network(),
        "preset": options.preset,
        "scope": options.scope,
        "integrity_depth": options.integrity_depth,
        "files_found": files_found,
        "skipped_offline": skipped_offline,
        "targets": targets,
        "options": options,
        "notes": plan_notes(options),
    }))
}

fn plan_notes(options: &IngestOptions) -> Vec<String> {
    let mut notes = vec![
        "This pass is read-only on disk: music files are opened for reading only.".into(),
        "You can run a zero-touch catalog first and layer repairs later without re-importing."
            .into(),
    ];
    if options.uses_network() {
        notes.push("Online art uses the network. Images are cached in the app data folder.".into());
    }
    if options.integrity_depth == "deep" {
        notes.push(
            "Deep integrity decodes every stream and can take a long time on a large library."
                .into(),
        );
    }
    notes
}

pub fn resolve_roots(
    options: &IngestOptions,
    library_folders: &[String],
) -> Result<Vec<PathBuf>, String> {
    match options.scope.as_str() {
        "folder" => {
            let path = options
                .paths
                .first()
                .filter(|p| !p.trim().is_empty())
                .ok_or("scope folder needs a path")?;
            Ok(vec![PathBuf::from(path)])
        }
        "drive" => {
            if options.paths.is_empty() {
                let roots = library::exclude::drive_roots();
                if roots.is_empty() {
                    return Err("no drive root found".into());
                }
                Ok(roots)
            } else {
                Ok(options.paths.iter().map(PathBuf::from).collect())
            }
        }
        _ => {
            if !options.paths.is_empty() {
                Ok(options.paths.iter().map(PathBuf::from).collect())
            } else if library_folders.is_empty() {
                Err("no library folder chosen".into())
            } else {
                Ok(library_folders.iter().map(PathBuf::from).collect())
            }
        }
    }
}

pub fn walk_options(options: &IngestOptions) -> WalkOptions {
    WalkOptions {
        recursive: options.recursive,
        ignore_hidden: options.ignore_hidden,
        follow_symlinks: options.follow_symlinks,
        exclude_system: options.scope == "drive" || options.ignore_hidden,
    }
}

/// Runs a full ingest pass on this thread. Music files are not written.
pub fn run_sync(
    db: &mut Db,
    data_dir: &Path,
    roots: &[PathBuf],
    options: &IngestOptions,
    state: Option<&IngestState>,
) -> Result<IngestSummary, String> {
    if !options.unimplemented_writers().is_empty() {
        return Err(options.unimplemented_writers().join(", ").to_string());
    }
    let started = Instant::now();
    set_phase(state, "scanning", 0, 0);
    let walk = walk_options(options);
    let scan = library::scan_all_with(db, roots, walk, options.skip_offline, &|p| {
        set_phase(state, p.phase, p.done, p.total);
    })?;

    if options.flag_unsupported {
        flag_zero_byte(db)?;
    }

    let mut hashed_audio = 0usize;
    if options.audio_hash {
        set_phase(state, "audio_hash", 0, 0);
        let stop = AtomicBool::new(false);
        let summary = crate::hash::run_pass(db, 2, &stop, &|| false, &|p| {
            set_phase(state, "audio_hash", p.done, p.total);
        })?;
        hashed_audio = summary.hashed;
    }

    let mut hashed_files = 0usize;
    if options.file_hash {
        hashed_files = hash_files(db, state)?;
        db.prune_file_hashes()?;
    }

    let mut deep_checked = 0usize;
    let mut deep_failed = 0usize;
    if options.integrity_depth == "deep" {
        let (checked, failed) = deep_pass(db, state)?;
        deep_checked = checked;
        deep_failed = failed;
    } else {
        fast_pass(db)?;
    }

    let mut imported_playlists = 0usize;
    if options.import_m3u {
        imported_playlists += import_playlists(db, roots)?;
    }
    if options.import_library_xml {
        import_library_xml(db, roots)?;
    }

    if options.fingerprint {
        set_phase(state, "fingerprint", 0, 0);
        let fp_state = crate::fingerprint::FingerprintState::new();
        let cancel = state.map(|s| &s.cancel).unwrap_or(&fp_state.cancel);
        crate::fingerprint::run_fingerprint_parallel(db, &fp_state, cancel)?;
        if options.fingerprint_lookup {
            set_phase(state, "lookup", 0, 0);
            let req = crate::fingerprint::RunRequest {
                lookup: true,
                ..crate::fingerprint::RunRequest::default()
            };
            crate::fingerprint::run_lookup(db, data_dir, &fp_state, &req, cancel)?;
        }
    }

    let dups = db.duplicate_report()?;
    let mut report_dir = None;
    if options.export_reports {
        report_dir = Some(write_reports(db, data_dir, &dups)?);
    }

    Ok(IngestSummary {
        files_found: scan.files_found,
        added: scan.added,
        updated: scan.updated,
        unchanged: scan.unchanged,
        removed: scan.removed,
        failed: scan.failed,
        problems: db.scan_problem_count("")? as usize,
        hashed_audio,
        hashed_files,
        deep_checked,
        deep_failed,
        exact_duplicate_groups: dups.exact.len(),
        audio_duplicate_groups: dups.audio.len(),
        skipped_offline: scan.skipped_offline,
        imported_playlists,
        elapsed_ms: started.elapsed().as_millis() as u64,
        touches_disk: false,
        report_dir,
    })
}

fn set_phase(state: Option<&IngestState>, phase: &str, done: usize, total: usize) {
    if let Some(state) = state {
        state.set(|s| {
            s.running = true;
            s.phase = phase.into();
            s.done = done;
            s.total = total;
        });
    }
}

fn flag_zero_byte(db: &Db) -> Result<(), String> {
    for path in db.zero_byte_paths()? {
        db.append_problem(&path, "unsupported format", "zero-byte file")?;
        db.set_health(&path, "zero_byte")?;
    }
    Ok(())
}

fn hash_files(db: &Db, state: Option<&IngestState>) -> Result<usize, String> {
    let pending = db.pending_file_hashes()?;
    let total = pending.len();
    let mut done = 0usize;
    for file in pending {
        if let Some(state) = state
            && state.cancel.load(Ordering::Relaxed)
        {
            break;
        }
        match sha256_file(Path::new(&file.path)) {
            Ok(hash) => db.store_file_hash(&file.path, file.mtime, file.size, Some(&hash))?,
            Err(_) => db.store_file_hash(&file.path, file.mtime, file.size, None)?,
        }
        done += 1;
        set_phase(state, "file_hash", done, total);
    }
    Ok(done)
}

/// SHA-256 of every byte of `path`.
pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn fast_pass(db: &Db) -> Result<(), String> {
    for t in db.integrity_targets()? {
        let result = integrity::fast_check(Path::new(&t.path), t.size);
        db.set_health(&t.path, result.health())?;
        if t.size == 0 {
            continue;
        }
        if let Some((reason, detail)) = result.problem() {
            db.append_problem(&t.path, reason, &detail)?;
        }
    }
    Ok(())
}

fn deep_pass(db: &Db, state: Option<&IngestState>) -> Result<(usize, usize), String> {
    let targets = db.integrity_targets()?;
    let total = targets.len();
    let mut failed = 0usize;
    for (i, t) in targets.iter().enumerate() {
        if let Some(state) = state
            && state.cancel.load(Ordering::Relaxed)
        {
            break;
        }
        let result = if t.size == 0 {
            DeepResult::Corrupt("zero-byte file".into())
        } else {
            integrity::deep_check(Path::new(&t.path))
        };
        db.set_health(&t.path, result.health())?;
        if let Some((reason, detail)) = result.problem() {
            db.append_problem(&t.path, reason, &detail)?;
            if !matches!(result, DeepResult::Drm | DeepResult::Unsupported(_)) {
                failed += 1;
            }
        }
        set_phase(state, "deep_decode", i + 1, total);
    }
    Ok((total, failed))
}

fn import_playlists(db: &Db, roots: &[PathBuf]) -> Result<usize, String> {
    let mut n = 0usize;
    for root in roots {
        for entry in walkdir::WalkDir::new(root).into_iter().flatten() {
            let path = entry.path();
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if matches!(ext.as_str(), "m3u" | "m3u8") {
                crate::import::m3u::import_m3u(db, path)?;
                n += 1;
            }
        }
    }
    Ok(n)
}

fn import_library_xml(db: &Db, roots: &[PathBuf]) -> Result<(), String> {
    for root in roots {
        for name in [
            "Library.xml",
            "iTunes Library.xml",
            "iTunes Music Library.xml",
        ] {
            let path = root.join(name);
            if path.is_file() {
                crate::import::itunes::apply(db, &path)?;
            }
        }
    }
    Ok(())
}

fn write_reports(db: &Db, data_dir: &Path, dups: &DuplicateReport) -> Result<String, String> {
    let dir = data_dir.join("reports");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let problems = db.scan_problems("", 0, 100_000)?;
    std::fs::write(dir.join("problems.csv"), crate::db::problems_csv(&problems))
        .map_err(|e| e.to_string())?;
    std::fs::write(
        dir.join("problems.json"),
        serde_json::to_vec_pretty(&problems).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(dir.join("duplicates.csv"), crate::db::duplicates_csv(dups))
        .map_err(|e| e.to_string())?;
    std::fs::write(
        dir.join("duplicates.json"),
        serde_json::to_vec_pretty(dups).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    Ok(dir.to_string_lossy().into_owned())
}

/// CSV or JSON text for problems or duplicates.
pub fn export_text(db: &Db, report: &str, format: &str) -> Result<String, String> {
    match (report, format) {
        ("problems", "json") => {
            let rows = db.scan_problems("", 0, 100_000)?;
            serde_json::to_string_pretty(&rows).map_err(|e| e.to_string())
        }
        ("problems", "csv") => {
            let rows = db.scan_problems("", 0, 100_000)?;
            Ok(crate::db::problems_csv(&rows))
        }
        ("duplicates", "json") => {
            serde_json::to_string_pretty(&db.duplicate_report()?).map_err(|e| e.to_string())
        }
        ("duplicates", "csv") => Ok(crate::db::duplicates_csv(&db.duplicate_report()?)),
        _ => Err("report must be problems or duplicates; format must be csv or json".into()),
    }
}

/// Starts a background job. Returns immediately.
pub fn start_job(
    state: Arc<IngestState>,
    data_dir: PathBuf,
    roots: Vec<PathBuf>,
    options: IngestOptions,
) -> Result<(), String> {
    if state.running.swap(true, Ordering::SeqCst) {
        return Err("an ingest job is already running".into());
    }
    state.cancel.store(false, Ordering::SeqCst);
    state.set(|s| {
        *s = IngestStatus {
            running: true,
            phase: "starting".into(),
            ..IngestStatus::default()
        };
    });
    let spawned = std::thread::Builder::new()
        .name("tunecraft-ingest".into())
        .spawn({
            let state = Arc::clone(&state);
            move || {
                let result = Db::open(&data_dir.join("library.db")).and_then(|mut db| {
                    run_sync(&mut db, &data_dir, &roots, &options, Some(&state))
                });
                state.running.store(false, Ordering::SeqCst);
                match result {
                    Ok(summary) => state.set(|s| {
                        s.running = false;
                        s.phase = "done".into();
                        s.summary = Some(summary);
                        s.error = None;
                    }),
                    Err(e) => state.set(|s| {
                        s.running = false;
                        s.phase = "error".into();
                        s.error = Some(e);
                    }),
                }
            }
        });
    if spawned.is_err() {
        state.running.store(false, Ordering::SeqCst);
        return Err("could not start the ingest job".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Track;

    fn write_wav(path: &Path, samples: u32, fill: u8) {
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
        b.resize(b.len() + data_len as usize, fill);
        std::fs::write(path, b).unwrap();
    }

    #[test]
    fn plan_zero_touch_is_read_only_and_counts_files() {
        let dir =
            std::env::temp_dir().join(format!("tunecraft-ingest-plan-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        write_wav(&dir.join("a.wav"), 100, 0);
        let opts = IngestOptions {
            scope: "folder".into(),
            paths: vec![dir.to_string_lossy().into_owned()],
            ..IngestOptions::default()
        };
        let plan = plan(&opts, &[]).unwrap();
        assert_eq!(plan["ok"], true);
        assert_eq!(plan["touches_disk"], false);
        assert_eq!(plan["files_found"], 1);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn hidden_and_system_folders_are_skipped_when_asked() {
        let dir =
            std::env::temp_dir().join(format!("tunecraft-ingest-skip-{}", std::process::id()));
        let music = dir.join("Music");
        let hidden = dir.join(".hidden");
        std::fs::create_dir_all(&music).unwrap();
        std::fs::create_dir_all(&hidden).unwrap();
        write_wav(&music.join("ok.wav"), 50, 0);
        write_wav(&hidden.join("no.wav"), 50, 1);
        let opts = WalkOptions {
            recursive: true,
            ignore_hidden: true,
            follow_symlinks: false,
            exclude_system: false,
        };
        let found = library::find_files(&dir, opts).unwrap();
        assert_eq!(found.len(), 1);
        assert!(found[0].0.ends_with("ok.wav"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn exact_and_audio_duplicates_are_grouped() {
        let dir = std::env::temp_dir().join(format!("tunecraft-ingest-dup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.wav");
        let b = dir.join("b.wav");
        let c = dir.join("c.wav");
        write_wav(&a, 200, 7);
        std::fs::copy(&a, &b).unwrap();
        write_wav(&c, 200, 7);
        // Same audio bytes as a/b, different size because of an extra tag-like trailer? WAV
        // hash of audio packets ignores a trailing ID3 if present; here c is identical audio
        // with a different fill so it is neither exact nor audio-identical.
        write_wav(&c, 200, 9);

        let data = dir.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let mut db = Db::open(&data.join("library.db")).unwrap();
        let opts = IngestOptions {
            scope: "folder".into(),
            paths: vec![dir.to_string_lossy().into_owned()],
            file_hash: true,
            audio_hash: true,
            watch_folders: false,
            ..IngestOptions::default()
        };
        let summary = run_sync(&mut db, &data, std::slice::from_ref(&dir), &opts, None).unwrap();
        assert!(summary.added >= 3, "{summary:?}");
        let report = db.duplicate_report().unwrap();
        assert_eq!(report.exact.len(), 1, "{report:?}");
        assert_eq!(report.exact[0].files.len(), 2);
        assert!(report.exact[0].wasted_bytes > 0);
        assert!(!report.audio.is_empty(), "identical audio should group");

        let csv = export_text(&db, "duplicates", "csv").unwrap();
        assert!(csv.contains("kind,hash,path"));
        let json = export_text(&db, "duplicates", "json").unwrap();
        assert!(json.contains("exact"));
        let pcsv = export_text(&db, "problems", "csv").unwrap();
        assert!(pcsv.starts_with("path,reason,detail"));
        let _ = Track::default();
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn deep_ingest_flags_a_truncated_file() {
        let dir =
            std::env::temp_dir().join(format!("tunecraft-ingest-trunc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let good = dir.join("good.wav");
        write_wav(&good, 800, 0);
        let bad = dir.join("bad.wav");
        write_wav(&bad, 800, 0);
        let mut bytes = std::fs::read(&bad).unwrap();
        bytes.truncate(bytes.len() / 3);
        std::fs::write(&bad, &bytes).unwrap();

        let data = dir.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let mut db = Db::open(&data.join("library.db")).unwrap();
        let opts = IngestOptions {
            integrity_depth: "deep".into(),
            audio_hash: false,
            ..IngestOptions::default()
        };
        let summary = run_sync(&mut db, &data, std::slice::from_ref(&dir), &opts, None).unwrap();
        assert!(summary.deep_checked >= 1);
        let health = db.health_of(bad.to_str().unwrap()).unwrap();
        let problems = db.scan_problems("", 0, 50).unwrap();
        assert!(
            matches!(health.as_deref(), Some("truncated" | "corrupt"))
                || problems.iter().any(|p| p.path.contains("bad.wav")),
            "health={health:?} problems={problems:?} summary={summary:?}"
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn coming_soon_writers_are_refused() {
        let tags = IngestOptions {
            write_tags: true,
            ..IngestOptions::default()
        };
        let preview = plan(&tags, &["/music".into()]).unwrap();
        assert_eq!(preview["ok"], false);
    }

    #[test]
    fn organize_on_a_catalog_plan_points_to_the_organize_flow() {
        let opts = IngestOptions {
            organize: true,
            ..IngestOptions::default()
        };
        let preview = plan(&opts, &["/music".into()]).unwrap();
        assert_eq!(preview["ok"], false);
        assert_eq!(preview["touches_disk"], true);
        let err = preview["error"].as_str().unwrap_or("");
        assert!(
            err.contains("organize") || err.contains("plan"),
            "{preview}"
        );
    }
}
