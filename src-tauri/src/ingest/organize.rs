//! Safe file organizer, renamer and quarantine.
//!
//! Every disk write goes through plan → preview → confirm → undo. A plan inspects the library
//! and proposes moves, copies, sidecars and quarantine entries. Apply runs only after the
//! caller confirms that plan id. Undo reverses an applied plan in reverse order. Quarantine
//! never permanently deletes a user file.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::db::{Db, OrganizeTrack};
use crate::library;

use super::fsops;
use super::sidecar;
use super::template::{self, Collision, DEFAULT_FILENAME, DEFAULT_FOLDER, TemplateTags};

/// Request from the UI, API, CLI or MCP.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OrganizeRequest {
    /// `leave_in_place`, `rename_in_place`, `move_into_template`, `copy_to_managed_folder`, `quarantine`.
    pub mode: String,
    pub ids: Vec<i64>,
    pub paths: Vec<String>,
    #[serde(alias = "target_root")]
    pub target_root: Option<String>,
    #[serde(alias = "quarantine_root")]
    pub quarantine_root: Option<String>,
    #[serde(alias = "folder_template")]
    pub folder_template: String,
    #[serde(alias = "filename_template")]
    pub filename_template: String,
    /// `skip`, `append_number`, `quarantine_duplicate`.
    pub collision: String,
    #[serde(alias = "preserve_sidecars")]
    pub preserve_sidecars: bool,
    #[serde(alias = "backup_journal")]
    pub backup_journal: bool,
    #[serde(alias = "cleanup_empty_dirs")]
    pub cleanup_empty_dirs: bool,
    #[serde(alias = "disc_prefix")]
    pub disc_prefix: bool,
    #[serde(alias = "quarantine_duplicates")]
    pub quarantine_duplicates: bool,
    #[serde(alias = "quarantine_unplayable")]
    pub quarantine_unplayable: bool,
    /// Explicit files to move into quarantine (acoustic duplicate extras).
    #[serde(default, alias = "quarantine_paths")]
    pub quarantine_paths: Vec<String>,
}

impl Default for OrganizeRequest {
    fn default() -> Self {
        Self {
            mode: "leave_in_place".into(),
            ids: Vec::new(),
            paths: Vec::new(),
            target_root: None,
            quarantine_root: None,
            folder_template: DEFAULT_FOLDER.into(),
            filename_template: DEFAULT_FILENAME.into(),
            collision: "skip".into(),
            preserve_sidecars: true,
            backup_journal: false,
            cleanup_empty_dirs: false,
            disc_prefix: true,
            quarantine_duplicates: false,
            quarantine_unplayable: false,
            quarantine_paths: Vec::new(),
        }
    }
}

impl OrganizeRequest {
    pub fn from_value(value: &serde_json::Value) -> Result<Self, String> {
        if value.is_null() || value.as_object().is_some_and(|o| o.is_empty()) {
            return Ok(Self::default());
        }
        let mut req: Self = serde_json::from_value(value.clone())
            .or_else(|_| {
                // Accept snake_case from the CLI/spec as well as camelCase.
                let mut snake = serde_json::Map::new();
                if let Some(obj) = value.as_object() {
                    for (k, v) in obj {
                        snake.insert(to_snake(k), v.clone());
                    }
                }
                serde_json::from_value(serde_json::Value::Object(snake))
            })
            .map_err(|e| format!("bad organize options: {e}"))?;
        req.normalize()?;
        Ok(req)
    }

    fn normalize(&mut self) -> Result<(), String> {
        self.mode = match self.mode.as_str() {
            "" | "leave_in_place" | "leave" | "zero_touch" => "leave_in_place".into(),
            "rename_in_place" | "rename" => "rename_in_place".into(),
            "move_into_template" | "organize" | "move" => "move_into_template".into(),
            "copy_to_managed_folder" | "copy" => "copy_to_managed_folder".into(),
            "quarantine" => "quarantine".into(),
            other => return Err(format!("unknown organize mode: {other}")),
        };
        self.collision = match self.collision.as_str() {
            "" | "skip" => "skip".into(),
            "append_number" | "append" | "number" => "append_number".into(),
            "quarantine_duplicate" | "quarantine" => "quarantine_duplicate".into(),
            other => return Err(format!("unknown collision policy: {other}")),
        };
        if self.folder_template.trim().is_empty() {
            self.folder_template = DEFAULT_FOLDER.into();
        }
        if self.filename_template.trim().is_empty() {
            self.filename_template = DEFAULT_FILENAME.into();
        }
        if self.mode == "quarantine" {
            self.quarantine_duplicates = self.quarantine_duplicates || !self.quarantine_unplayable;
            if !self.quarantine_duplicates && !self.quarantine_unplayable {
                self.quarantine_duplicates = true;
            }
        }
        Ok(())
    }

    pub fn touches_disk(&self) -> bool {
        self.mode != "leave_in_place"
            || self.quarantine_duplicates
            || self.quarantine_unplayable
            || !self.quarantine_paths.is_empty()
    }
}

/// One proposed operation in a preview.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanOp {
    pub seq: i64,
    pub op_type: String,
    pub action: String,
    pub src_path: Option<String>,
    pub dst_path: Option<String>,
    pub file_hash: Option<String>,
    pub reason: Option<String>,
    pub collision_action: Option<String>,
    pub track_id: Option<i64>,
}

/// A previewed organize plan. Apply needs this id and an explicit confirm.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganizePlan {
    pub id: String,
    pub created_at: i64,
    pub mode: String,
    pub touches_disk: bool,
    pub ops: Vec<PlanOp>,
    pub counts: PlanCounts,
    pub warnings: Vec<String>,
    pub example: String,
    pub options: OrganizeRequest,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanCounts {
    pub move_count: usize,
    pub copy: usize,
    pub rename: usize,
    pub sidecar: usize,
    pub quarantine: usize,
    pub mkdir: usize,
    pub rmdir: usize,
    pub skip: usize,
}

/// Per-file outcome of apply or undo.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpOutcome {
    pub seq: i64,
    pub op_type: String,
    pub src_path: Option<String>,
    pub dst_path: Option<String>,
    pub status: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyResult {
    pub plan_id: String,
    pub applied: usize,
    pub skipped: usize,
    pub errors: Vec<String>,
    pub outcomes: Vec<OpOutcome>,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoResult {
    pub plan_id: String,
    pub restored: usize,
    pub errors: Vec<String>,
    pub outcomes: Vec<OpOutcome>,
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

fn to_snake(key: &str) -> String {
    let mut out = String::new();
    for (i, c) in key.chars().enumerate() {
        if c.is_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// Builds and stores a preview. Does not write music files.
pub fn plan(
    db: &Db,
    data_dir: &Path,
    req: &OrganizeRequest,
    library_folders: &[String],
) -> Result<OrganizePlan, String> {
    let mut req = req.clone();
    req.normalize()?;
    if req.mode == "leave_in_place"
        && !req.quarantine_duplicates
        && !req.quarantine_unplayable
        && req.quarantine_paths.is_empty()
    {
        let plan = OrganizePlan {
            id: new_id()?,
            created_at: now_ms(),
            mode: req.mode.clone(),
            touches_disk: false,
            ops: Vec::new(),
            counts: PlanCounts::default(),
            warnings: vec!["Leave in place: no files will be moved or renamed.".into()],
            example: template::example_preview(
                &req.folder_template,
                &req.filename_template,
                req.disc_prefix,
            ),
            options: req.clone(),
        };
        store_plan(db, &plan)?;
        return Ok(plan);
    }

    let tracks = select_tracks(db, &req, library_folders)?;
    if tracks.is_empty() {
        return Err("no tracks to organize; run a zero-touch catalog first".into());
    }

    let mut warnings = Vec::new();
    let mut ops: Vec<PlanOp> = Vec::new();
    let mut taken: HashSet<String> = HashSet::new();
    let mut seq = 1i64;

    let quarantine_root = req
        .quarantine_root
        .as_ref()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);

    let mut quarantined: HashSet<String> = HashSet::new();
    if req.quarantine_duplicates
        || req.quarantine_unplayable
        || req.mode == "quarantine"
        || !req.quarantine_paths.is_empty()
    {
        let qroot = quarantine_root
            .clone()
            .ok_or("quarantine needs a quarantine folder")?;
        if !req.quarantine_paths.is_empty() {
            plan_explicit_quarantine(
                &tracks,
                &req.quarantine_paths,
                &qroot,
                library_folders,
                &mut ops,
                &mut seq,
                &mut taken,
                &mut quarantined,
                &mut warnings,
            )?;
        }
        if req.quarantine_duplicates || req.mode == "quarantine" {
            plan_duplicate_quarantine(
                db,
                &tracks,
                &qroot,
                library_folders,
                &mut ops,
                &mut seq,
                &mut taken,
                &mut quarantined,
                &mut warnings,
            )?;
        }
        if req.quarantine_unplayable {
            plan_unplayable_quarantine(
                db,
                &tracks,
                &qroot,
                library_folders,
                &mut ops,
                &mut seq,
                &mut taken,
                &mut quarantined,
                &mut warnings,
            )?;
        }
    }

    if req.mode != "leave_in_place" && req.mode != "quarantine" {
        let target = match req.mode.as_str() {
            "rename_in_place" => None,
            _ => Some(
                req.target_root
                    .as_ref()
                    .filter(|s| !s.trim().is_empty())
                    .map(PathBuf::from)
                    .ok_or("organize and copy need a target folder")?,
            ),
        };
        plan_file_placement(
            db,
            &tracks,
            &req,
            target.as_deref(),
            quarantine_root.as_deref(),
            library_folders,
            &quarantined,
            &mut ops,
            &mut seq,
            &mut taken,
            &mut warnings,
        )?;
    }

    if req.cleanup_empty_dirs
        && req.mode != "copy_to_managed_folder"
        && req.mode != "leave_in_place"
    {
        let snapshot = ops.clone();
        plan_empty_dir_cleanup(&snapshot, library_folders, &mut seq, &mut ops);
    }

    let _ = data_dir;
    let counts = count_ops(&ops);
    let plan = OrganizePlan {
        id: new_id()?,
        created_at: now_ms(),
        mode: req.mode.clone(),
        touches_disk: req.touches_disk() && counts.skip < ops.len(),
        ops,
        counts,
        warnings,
        example: template::example_preview(
            &req.folder_template,
            &req.filename_template,
            req.disc_prefix,
        ),
        options: req,
    };
    store_plan(db, &plan)?;
    Ok(plan)
}

fn store_plan(db: &Db, plan: &OrganizePlan) -> Result<(), String> {
    let json = serde_json::to_string(plan).map_err(|e| e.to_string())?;
    let opts = serde_json::to_string(&plan.options).map_err(|e| e.to_string())?;
    db.save_organize_plan(&plan.id, plan.created_at, &json, &opts)?;
    for op in &plan.ops {
        db.insert_organize_op(
            &plan.id,
            op.seq,
            &op.op_type,
            op.src_path.as_deref(),
            op.dst_path.as_deref(),
            op.file_hash.as_deref(),
            op.reason.as_deref(),
            op.collision_action.as_deref(),
        )?;
    }
    Ok(())
}

fn select_tracks(
    db: &Db,
    req: &OrganizeRequest,
    library_folders: &[String],
) -> Result<Vec<OrganizeTrack>, String> {
    let all = db.organize_tracks()?;
    if !req.ids.is_empty() {
        let want: HashSet<i64> = req.ids.iter().copied().collect();
        return Ok(all.into_iter().filter(|t| want.contains(&t.id)).collect());
    }
    if !req.paths.is_empty() {
        return Ok(all
            .into_iter()
            .filter(|t| {
                req.paths
                    .iter()
                    .any(|p| t.path == *p || library::path_under(&t.path, p))
            })
            .collect());
    }
    if library_folders.is_empty() {
        return Ok(all);
    }
    Ok(all
        .into_iter()
        .filter(|t| {
            library_folders
                .iter()
                .any(|r| library::path_under(&t.path, r))
        })
        .collect())
}

fn tags_of(track: &OrganizeTrack, multi_disc: bool) -> TemplateTags {
    let path = Path::new(&track.path);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_string();
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("track");
    TemplateTags {
        album_artist: track.album_artist.clone(),
        artist: track.artist.clone(),
        album: track.album.clone(),
        year: track.year,
        disc: track.disc_no,
        track: track.track_no,
        title: track
            .title
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| Some(stem.to_string())),
        ext,
        genre: track.genre.clone(),
        multi_disc,
    }
}

fn album_key(track: &OrganizeTrack) -> String {
    let artist = track
        .album_artist
        .as_deref()
        .or(track.artist.as_deref())
        .unwrap_or("");
    let album = track.album.as_deref().unwrap_or("");
    format!("{artist}\u{1f}{album}").to_ascii_lowercase()
}

fn hash_of(db: &Db, track: &OrganizeTrack) -> Option<String> {
    if let Some(h) = track.file_hash.clone().filter(|s| !s.is_empty()) {
        return Some(h);
    }
    db.file_hash_of(&track.path)
        .ok()
        .flatten()
        .or_else(|| super::sha256_file(Path::new(&track.path)).ok())
}

fn relative_under(path: &Path, roots: &[String]) -> PathBuf {
    for root in roots {
        let root_p = Path::new(root);
        if let Ok(rel) = path.strip_prefix(root_p) {
            return rel.to_path_buf();
        }
    }
    path.file_name()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("file"))
}

fn quarantine_dest(qroot: &Path, src: &Path, roots: &[String]) -> PathBuf {
    qroot.join(relative_under(src, roots))
}

#[allow(clippy::too_many_arguments)]
fn plan_explicit_quarantine(
    tracks: &[OrganizeTrack],
    paths: &[String],
    qroot: &Path,
    roots: &[String],
    ops: &mut Vec<PlanOp>,
    seq: &mut i64,
    taken: &mut HashSet<String>,
    quarantined: &mut HashSet<String>,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    let want: HashSet<&str> = paths.iter().map(String::as_str).collect();
    for extra in tracks.iter().filter(|t| want.contains(t.path.as_str())) {
        if quarantined.contains(&extra.path) {
            continue;
        }
        let src = PathBuf::from(&extra.path);
        let mut dst = quarantine_dest(qroot, &src, roots);
        match template::resolve_collision(&dst, "append_number", taken) {
            Collision::Use(p) => dst = p,
            Collision::Skip(reason) => {
                warnings.push(format!("{}: {reason}", extra.path));
                continue;
            }
            Collision::Quarantine => {}
        }
        taken.insert(dst.to_string_lossy().into_owned());
        quarantined.insert(extra.path.clone());
        push_op(
            ops,
            seq,
            "quarantine",
            "quarantine",
            Some(extra.path.clone()),
            Some(dst.to_string_lossy().into_owned()),
            None,
            Some("acoustic duplicate extra (kept the best-quality copy)".into()),
            None,
            Some(extra.id),
        );
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn push_op(
    ops: &mut Vec<PlanOp>,
    seq: &mut i64,
    op_type: &str,
    action: &str,
    src: Option<String>,
    dst: Option<String>,
    hash: Option<String>,
    reason: Option<String>,
    collision: Option<String>,
    track_id: Option<i64>,
) {
    ops.push(PlanOp {
        seq: *seq,
        op_type: op_type.into(),
        action: action.into(),
        src_path: src,
        dst_path: dst,
        file_hash: hash,
        reason,
        collision_action: collision,
        track_id,
    });
    *seq += 1;
}

#[allow(clippy::too_many_arguments)]
fn plan_duplicate_quarantine(
    db: &Db,
    tracks: &[OrganizeTrack],
    qroot: &Path,
    roots: &[String],
    ops: &mut Vec<PlanOp>,
    seq: &mut i64,
    taken: &mut HashSet<String>,
    quarantined: &mut HashSet<String>,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    let mut groups: HashMap<String, Vec<&OrganizeTrack>> = HashMap::new();
    for t in tracks {
        if let Some(h) = hash_of(db, t) {
            groups.entry(h).or_default().push(t);
        }
    }
    for (hash, mut group) in groups {
        if group.len() < 2 {
            continue;
        }
        group.sort_by(|a, b| {
            a.path
                .len()
                .cmp(&b.path.len())
                .then_with(|| a.path.cmp(&b.path))
        });
        let keep = group[0];
        for extra in group.iter().skip(1) {
            let src = PathBuf::from(&extra.path);
            let mut dst = quarantine_dest(qroot, &src, roots);
            match template::resolve_collision(&dst, "append_number", taken) {
                Collision::Use(p) => dst = p,
                Collision::Skip(reason) => {
                    warnings.push(format!("{}: {reason}", extra.path));
                    continue;
                }
                Collision::Quarantine => {}
            }
            taken.insert(dst.to_string_lossy().into_owned());
            quarantined.insert(extra.path.clone());
            push_op(
                ops,
                seq,
                "quarantine",
                "quarantine",
                Some(extra.path.clone()),
                Some(dst.to_string_lossy().into_owned()),
                Some(hash.clone()),
                Some(format!(
                    "exact duplicate of {} (kept canonical copy)",
                    keep.path
                )),
                None,
                Some(extra.id),
            );
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn plan_unplayable_quarantine(
    db: &Db,
    tracks: &[OrganizeTrack],
    qroot: &Path,
    roots: &[String],
    ops: &mut Vec<PlanOp>,
    seq: &mut i64,
    taken: &mut HashSet<String>,
    quarantined: &mut HashSet<String>,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    for t in tracks {
        if quarantined.contains(&t.path) {
            continue;
        }
        let health = t.health.as_deref().unwrap_or("");
        let problem = db.scan_problem_reason(&t.path)?;
        let bad = matches!(
            health,
            "corrupt" | "truncated" | "drm" | "unsupported" | "zero_byte"
        ) || problem.as_ref().is_some_and(|r| {
            let r = r.to_ascii_lowercase();
            r.contains("drm")
                || r.contains("corrupt")
                || r.contains("unsupported")
                || r.contains("truncated")
        });
        if !bad {
            continue;
        }
        let src = PathBuf::from(&t.path);
        let mut dst = quarantine_dest(qroot, &src, roots);
        match template::resolve_collision(&dst, "append_number", taken) {
            Collision::Use(p) => dst = p,
            Collision::Skip(reason) => {
                warnings.push(format!("{}: {reason}", t.path));
                continue;
            }
            Collision::Quarantine => {}
        }
        taken.insert(dst.to_string_lossy().into_owned());
        quarantined.insert(t.path.clone());
        let reason = if !health.is_empty() && health != "ok" {
            format!("unplayable ({health})")
        } else {
            problem.unwrap_or_else(|| "unplayable".into())
        };
        push_op(
            ops,
            seq,
            "quarantine",
            "quarantine",
            Some(t.path.clone()),
            Some(dst.to_string_lossy().into_owned()),
            hash_of(db, t),
            Some(reason),
            None,
            Some(t.id),
        );
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn plan_file_placement(
    db: &Db,
    tracks: &[OrganizeTrack],
    req: &OrganizeRequest,
    target: Option<&Path>,
    qroot: Option<&Path>,
    roots: &[String],
    quarantined: &HashSet<String>,
    ops: &mut Vec<PlanOp>,
    seq: &mut i64,
    taken: &mut HashSet<String>,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    let mut discs: HashMap<String, HashSet<i64>> = HashMap::new();
    for t in tracks {
        if let Some(d) = t.disc_no.filter(|d| *d > 0) {
            discs.entry(album_key(t)).or_default().insert(d);
        }
    }

    let mut album_moves: HashMap<PathBuf, (PathBuf, Vec<String>)> = HashMap::new();

    for t in tracks {
        if quarantined.contains(&t.path) {
            continue;
        }
        let src = PathBuf::from(&t.path);
        if !src.is_file() {
            warnings.push(format!("{}: file is missing", t.path));
            push_op(
                ops,
                seq,
                "skip",
                "skip",
                Some(t.path.clone()),
                None,
                hash_of(db, t),
                Some("file is missing".into()),
                Some("skip".into()),
                Some(t.id),
            );
            continue;
        }
        let multi = discs.get(&album_key(t)).is_some_and(|s| s.len() > 1);
        let tags = tags_of(t, multi);
        let desired = match req.mode.as_str() {
            "rename_in_place" => {
                let parent = src.parent().unwrap_or_else(|| Path::new("."));
                parent.join(template::render_filename(
                    &req.filename_template,
                    &tags,
                    req.disc_prefix,
                ))
            }
            "move_into_template" | "copy_to_managed_folder" => template::destination_path(
                target.unwrap(),
                &req.folder_template,
                &req.filename_template,
                &tags,
                req.disc_prefix,
            ),
            _ => src.clone(),
        };

        if desired == src {
            continue;
        }

        let mut collision_action = None;
        let dest = match template::resolve_collision(&desired, &req.collision, taken) {
            Collision::Use(p) => {
                if p != desired {
                    collision_action = Some("append_number".into());
                }
                p
            }
            Collision::Skip(reason) => {
                warnings.push(format!("{}: {reason}", t.path));
                push_op(
                    ops,
                    seq,
                    "skip",
                    "skip",
                    Some(t.path.clone()),
                    Some(desired.to_string_lossy().into_owned()),
                    hash_of(db, t),
                    Some(reason),
                    Some("skip".into()),
                    Some(t.id),
                );
                continue;
            }
            Collision::Quarantine => {
                let Some(qroot) = qroot else {
                    warnings.push(format!(
                        "{}: collision, and no quarantine folder was chosen",
                        t.path
                    ));
                    continue;
                };
                let mut qdst = quarantine_dest(qroot, &src, roots);
                if let Collision::Use(p) =
                    template::resolve_collision(&qdst, "append_number", taken)
                {
                    qdst = p;
                }
                taken.insert(qdst.to_string_lossy().into_owned());
                push_op(
                    ops,
                    seq,
                    "quarantine",
                    "quarantine",
                    Some(t.path.clone()),
                    Some(qdst.to_string_lossy().into_owned()),
                    hash_of(db, t),
                    Some("destination collision".into()),
                    Some("quarantine_duplicate".into()),
                    Some(t.id),
                );
                continue;
            }
        };

        if let Some(parent) = dest.parent() {
            let parent_s = parent.to_string_lossy().into_owned();
            if !parent.exists() && taken.insert(format!("mkdir:{parent_s}")) {
                push_op(
                    ops,
                    seq,
                    "mkdir",
                    "mkdir",
                    None,
                    Some(parent_s),
                    None,
                    Some("create destination folder".into()),
                    None,
                    None,
                );
            }
        }

        taken.insert(dest.to_string_lossy().into_owned());
        let op_type = match req.mode.as_str() {
            "copy_to_managed_folder" => "copy",
            "rename_in_place" => "rename",
            _ => "move",
        };
        push_op(
            ops,
            seq,
            op_type,
            op_type,
            Some(t.path.clone()),
            Some(dest.to_string_lossy().into_owned()),
            hash_of(db, t),
            None,
            collision_action,
            Some(t.id),
        );

        if req.preserve_sidecars {
            for side in sidecar::track_sidecars(&src) {
                let side_dst = sidecar::renamed_track_sidecar(&side, &src, &dest);
                if side_dst == side {
                    continue;
                }
                taken.insert(side_dst.to_string_lossy().into_owned());
                let side_op = if req.mode == "copy_to_managed_folder" {
                    "copy"
                } else {
                    "sidecar"
                };
                push_op(
                    ops,
                    seq,
                    side_op,
                    "sidecar",
                    Some(side.to_string_lossy().into_owned()),
                    Some(side_dst.to_string_lossy().into_owned()),
                    super::sha256_file(&side).ok(),
                    Some("track sidecar".into()),
                    None,
                    Some(t.id),
                );
            }
            if let (Some(src_dir), Some(dst_dir)) = (src.parent(), dest.parent())
                && src_dir != dst_dir
            {
                let entry = album_moves
                    .entry(src_dir.to_path_buf())
                    .or_insert_with(|| (dst_dir.to_path_buf(), Vec::new()));
                if entry.0 == dst_dir {
                    if let Some(stem) = src.file_stem().and_then(|s| s.to_str()) {
                        entry.1.push(stem.to_string());
                    }
                } else {
                    warnings.push(format!(
                        "{}: album files go to more than one folder; album sidecars stay put",
                        src_dir.display()
                    ));
                }
            }
        }
    }

    if req.preserve_sidecars && req.mode != "rename_in_place" {
        for (src_dir, (dst_dir, stems)) in album_moves {
            // Carry album sidecars only when every audio file in the folder is leaving.
            let remaining_audio = audio_left_behind(&src_dir, tracks, quarantined, ops);
            if remaining_audio {
                continue;
            }
            for side in sidecar::album_sidecars(&src_dir, &stems) {
                let side_dst = sidecar::sidecar_in_dir(&side, &dst_dir);
                if side_dst.exists() || taken.contains(&side_dst.to_string_lossy().into_owned()) {
                    continue;
                }
                taken.insert(side_dst.to_string_lossy().into_owned());
                let side_op = if req.mode == "copy_to_managed_folder" {
                    "copy"
                } else {
                    "sidecar"
                };
                push_op(
                    ops,
                    seq,
                    side_op,
                    "sidecar",
                    Some(side.to_string_lossy().into_owned()),
                    Some(side_dst.to_string_lossy().into_owned()),
                    super::sha256_file(&side).ok(),
                    Some("album sidecar".into()),
                    None,
                    None,
                );
            }
        }
    }
    Ok(())
}

fn audio_left_behind(
    dir: &Path,
    tracks: &[OrganizeTrack],
    quarantined: &HashSet<String>,
    ops: &[PlanOp],
) -> bool {
    let moving: HashSet<&str> = ops
        .iter()
        .filter(|o| {
            matches!(
                o.op_type.as_str(),
                "move" | "copy" | "rename" | "quarantine"
            )
        })
        .filter_map(|o| o.src_path.as_deref())
        .collect();
    tracks.iter().any(|t| {
        Path::new(&t.path).parent() == Some(dir)
            && !quarantined.contains(&t.path)
            && !moving.contains(t.path.as_str())
    })
}

fn plan_empty_dir_cleanup(
    existing: &[PlanOp],
    roots: &[String],
    seq: &mut i64,
    ops: &mut Vec<PlanOp>,
) {
    let mut dirs: HashSet<PathBuf> = HashSet::new();
    for op in existing {
        if matches!(
            op.op_type.as_str(),
            "move" | "rename" | "quarantine" | "sidecar"
        ) && let Some(src) = op.src_path.as_ref()
            && let Some(parent) = Path::new(src).parent()
        {
            dirs.insert(parent.to_path_buf());
        }
    }
    let root_paths: Vec<PathBuf> = roots.iter().map(PathBuf::from).collect();
    let mut list: Vec<PathBuf> = dirs.into_iter().collect();
    list.sort_by_key(|p| std::cmp::Reverse(p.as_os_str().len()));
    for dir in list {
        if fsops::is_protected_root(&dir, &root_paths) {
            continue;
        }
        push_op(
            ops,
            seq,
            "rmdir",
            "rmdir",
            Some(dir.to_string_lossy().into_owned()),
            None,
            None,
            Some("remove empty folder after move".into()),
            None,
            None,
        );
    }
}

fn count_ops(ops: &[PlanOp]) -> PlanCounts {
    let mut c = PlanCounts::default();
    for op in ops {
        match op.op_type.as_str() {
            "move" => c.move_count += 1,
            "copy" if op.action == "sidecar" => c.sidecar += 1,
            "copy" => c.copy += 1,
            "rename" => c.rename += 1,
            "sidecar" => c.sidecar += 1,
            "quarantine" => c.quarantine += 1,
            "mkdir" => c.mkdir += 1,
            "rmdir" => c.rmdir += 1,
            "skip" => c.skip += 1,
            _ => {}
        }
    }
    c
}

/// Applies a confirmed plan. `confirm` must be true.
pub fn apply(
    db: &mut Db,
    data_dir: &Path,
    plan_id: &str,
    confirm: bool,
) -> Result<ApplyResult, String> {
    if !confirm {
        return Err("confirm must be true to organize files".into());
    }
    let Some((json, _, status)) = db.load_organize_plan(plan_id)? else {
        return Err(format!("unknown plan id {plan_id}"));
    };
    if status != "planned" {
        return Err(format!("this plan is already {status}"));
    }
    let plan: OrganizePlan = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    let backup_dir = data_dir.join("organize-backup").join(plan_id);
    let mut outcomes = Vec::new();
    let mut errors = Vec::new();
    let mut applied = 0usize;
    let mut skipped = 0usize;

    for op in &plan.ops {
        if op.op_type == "skip" {
            skipped += 1;
            db.update_organize_op(plan_id, op.seq, "skipped", None, op.reason.as_deref())?;
            outcomes.push(outcome(op, "skipped", op.reason.clone()));
            continue;
        }
        match apply_one(db, data_dir, &plan, op, &backup_dir) {
            Ok(()) => {
                applied += 1;
                db.update_organize_op(plan_id, op.seq, "applied", None, None)?;
                outcomes.push(outcome(op, "applied", None));
            }
            Err(e) => {
                errors.push(format!("{}: {e}", op.src_path.clone().unwrap_or_default()));
                db.update_organize_op(plan_id, op.seq, "error", None, Some(&e))?;
                outcomes.push(outcome(op, "error", Some(e)));
            }
        }
    }

    let status = if errors.is_empty() {
        "applied"
    } else if applied == 0 {
        "planned"
    } else {
        "partial"
    };
    if status != "planned" {
        db.set_organize_plan_status(plan_id, status, Some(now_ms()), None)?;
    }
    let summary = format!(
        "Applied {applied} operation(s), {skipped} skipped, {} error(s)",
        errors.len()
    );
    Ok(ApplyResult {
        plan_id: plan_id.into(),
        applied,
        skipped,
        errors,
        outcomes,
        summary,
    })
}

fn apply_one(
    db: &mut Db,
    _data_dir: &Path,
    plan: &OrganizePlan,
    op: &PlanOp,
    backup_dir: &Path,
) -> Result<(), String> {
    match op.op_type.as_str() {
        "mkdir" => {
            let dst = PathBuf::from(op.dst_path.as_deref().ok_or("mkdir needs a path")?);
            fsops::mkdir(&dst)?;
            Ok(())
        }
        "rmdir" => {
            let src = PathBuf::from(op.src_path.as_deref().ok_or("rmdir needs a path")?);
            fsops::rmdir_if_empty(&src)?;
            Ok(())
        }
        "copy" => {
            let src = Path::new(op.src_path.as_deref().ok_or("copy needs a source")?);
            let dst = Path::new(op.dst_path.as_deref().ok_or("copy needs a destination")?);
            maybe_backup(plan, src, backup_dir, op)?;
            fsops::copy_file(src, dst)?;
            if op.action != "sidecar"
                && let Ok(track) = library::reread_track(dst)
            {
                db.apply(&[track], &[])?;
            }
            Ok(())
        }
        "move" | "rename" | "sidecar" | "quarantine" => {
            let src = PathBuf::from(op.src_path.as_deref().ok_or("move needs a source")?);
            let dst = PathBuf::from(op.dst_path.as_deref().ok_or("move needs a destination")?);
            maybe_backup(plan, &src, backup_dir, op)?;
            fsops::move_file(&src, &dst)?;
            let src_s = src.to_string_lossy();
            let dst_s = dst.to_string_lossy();
            if db.track_by_path(&src_s)?.is_some() {
                db.remap_track_path(&src_s, &dst_s)?;
            }
            if op.op_type == "quarantine" {
                let sidecar_path = quarantine_sidecar_path(&dst);
                let manifest = json!({
                    "originalPath": src_s,
                    "quarantinePath": dst_s,
                    "reason": op.reason,
                    "fileHash": op.file_hash,
                    "planId": plan.id,
                    "quarantinedAt": now_ms(),
                });
                let text = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
                fsops::write_text(&sidecar_path, &text)?;
                db.insert_quarantine_item(
                    &plan.id,
                    &src_s,
                    &dst_s,
                    op.reason.as_deref().unwrap_or("quarantine"),
                    op.file_hash.as_deref(),
                    Some(&text),
                    now_ms(),
                )?;
                append_quarantine_manifest(dst.parent().unwrap_or(Path::new(".")), &manifest)?;
            }
            Ok(())
        }
        other => Err(format!("unknown operation {other}")),
    }
}

fn maybe_backup(
    plan: &OrganizePlan,
    src: &Path,
    backup_dir: &Path,
    op: &PlanOp,
) -> Result<(), String> {
    if !plan.options.backup_journal {
        return Ok(());
    }
    if !src.is_file() {
        return Ok(());
    }
    let hash = op
        .file_hash
        .clone()
        .or_else(|| super::sha256_file(src).ok())
        .unwrap_or_else(|| "nohash".into());
    fsops::backup_file(src, backup_dir, &hash)?;
    Ok(())
}

fn quarantine_sidecar_path(quarantine_path: &Path) -> PathBuf {
    let mut name = quarantine_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file")
        .to_string();
    name.push_str(".tunecraft-quarantine.json");
    quarantine_path.with_file_name(name)
}

fn append_quarantine_manifest(dir: &Path, entry: &serde_json::Value) -> Result<(), String> {
    // Walk up to the quarantine root-ish folder that already has a manifest, else write here.
    let manifest = dir.join("tunecraft-quarantine-manifest.json");
    let mut items = if manifest.is_file() {
        serde_json::from_str::<Vec<serde_json::Value>>(&fsops::read_to_string(&manifest)?)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    items.push(entry.clone());
    fsops::write_text(
        &manifest,
        &serde_json::to_string_pretty(&items).map_err(|e| e.to_string())?,
    )
}

fn outcome(op: &PlanOp, status: &str, error: Option<String>) -> OpOutcome {
    OpOutcome {
        seq: op.seq,
        op_type: op.op_type.clone(),
        src_path: op.src_path.clone(),
        dst_path: op.dst_path.clone(),
        status: status.into(),
        error,
    }
}

/// Reverses an applied (or partial) plan in reverse order.
pub fn undo(db: &mut Db, plan_id: &str) -> Result<UndoResult, String> {
    let Some((json, _, status)) = db.load_organize_plan(plan_id)? else {
        return Err(format!("unknown plan id {plan_id}"));
    };
    if status != "applied" && status != "partial" {
        return Err(format!("this plan is {status} and cannot be undone"));
    }
    let plan: OrganizePlan = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    let journal = db.organize_ops(plan_id)?;
    let applied: HashSet<i64> = journal
        .iter()
        .filter(|o| o.status == "applied")
        .map(|o| o.seq)
        .collect();

    let mut outcomes = Vec::new();
    let mut errors = Vec::new();
    let mut restored = 0usize;

    for op in plan.ops.iter().rev() {
        if !applied.contains(&op.seq) {
            continue;
        }
        match undo_one(db, op) {
            Ok(()) => {
                restored += 1;
                db.update_organize_op(plan_id, op.seq, "undone", None, None)?;
                outcomes.push(outcome(op, "undone", None));
            }
            Err(e) => {
                errors.push(e.clone());
                db.update_organize_op(plan_id, op.seq, "undo_error", None, Some(&e))?;
                outcomes.push(outcome(op, "undo_error", Some(e)));
            }
        }
    }

    if errors.is_empty() {
        db.set_organize_plan_status(plan_id, "undone", None, Some(now_ms()))?;
    }
    Ok(UndoResult {
        plan_id: plan_id.into(),
        restored,
        errors,
        outcomes,
    })
}

fn undo_one(db: &mut Db, op: &PlanOp) -> Result<(), String> {
    match op.op_type.as_str() {
        "mkdir" => {
            if let Some(dst) = op.dst_path.as_ref() {
                let _ = fsops::rmdir_if_empty(Path::new(dst));
            }
            Ok(())
        }
        "rmdir" => {
            if let Some(src) = op.src_path.as_ref() {
                fsops::mkdir(Path::new(src))?;
            }
            Ok(())
        }
        "copy" => {
            let dst = PathBuf::from(op.dst_path.as_deref().ok_or("copy undo needs dest")?);
            if !dst.exists() {
                return Ok(());
            }
            if let Some(expected) = op.file_hash.as_deref() {
                let actual = super::sha256_file(&dst)?;
                if actual != expected {
                    return Err(format!(
                        "{}: copy changed since apply; left in place",
                        dst.display()
                    ));
                }
            }
            // Removing a copy TuneCraft created is undo, not a permanent delete of the original.
            std::fs::remove_file(&dst).map_err(|e| format!("{}: {e}", dst.display()))?;
            if op.action != "sidecar" {
                let dst_s = dst.to_string_lossy().into_owned();
                db.apply(&[], std::slice::from_ref(&dst_s))?;
            }
            Ok(())
        }
        "move" | "rename" | "sidecar" | "quarantine" => {
            let src = PathBuf::from(op.src_path.as_deref().ok_or("undo needs original path")?);
            let dst = PathBuf::from(op.dst_path.as_deref().ok_or("undo needs current path")?);
            if src.exists() {
                return Err(format!(
                    "{}: original path is occupied; file left at {}",
                    src.display(),
                    dst.display()
                ));
            }
            if !dst.exists() {
                return Err(format!("{}: file to restore is missing", dst.display()));
            }
            fsops::move_file(&dst, &src)?;
            let src_s = src.to_string_lossy();
            let dst_s = dst.to_string_lossy();
            if db.track_by_path(&dst_s)?.is_some() {
                db.remap_track_path(&dst_s, &src_s)?;
            }
            if op.op_type == "quarantine" {
                let side = quarantine_sidecar_path(&dst);
                if side.exists() {
                    let _ = std::fs::remove_file(&side);
                }
                db.mark_quarantine_restored_path(&dst_s, now_ms())?;
            }
            Ok(())
        }
        other => Err(format!("unknown operation {other}")),
    }
}

/// Lists saved organize plans, newest first.
pub fn list_plans(db: &Db, limit: i64) -> Result<Vec<crate::db::OrganizePlanRow>, String> {
    db.list_organize_plans(limit.clamp(1, 200))
}

/// Loads a stored plan JSON.
pub fn get_plan(db: &Db, id: &str) -> Result<OrganizePlan, String> {
    let Some((json, _, _)) = db.load_organize_plan(id)? else {
        return Err(format!("unknown plan id {id}"));
    };
    serde_json::from_str(&json).map_err(|e| e.to_string())
}

/// Files currently in quarantine.
pub fn list_quarantine(db: &Db) -> Result<Vec<crate::db::QuarantineRow>, String> {
    db.list_quarantine()
}

/// Restores one quarantined file to its original path. `confirm` must be true.
pub fn restore_quarantine(
    db: &mut Db,
    id: i64,
    confirm: bool,
) -> Result<crate::db::QuarantineRow, String> {
    if !confirm {
        return Err("confirm must be true to restore a quarantined file".into());
    }
    let item = db
        .quarantine_item(id)?
        .ok_or_else(|| format!("no quarantined file with id {id}"))?;
    let src = PathBuf::from(&item.quarantine_path);
    let dst = PathBuf::from(&item.original_path);
    if dst.exists() {
        return Err(format!("{}: original path is occupied", item.original_path));
    }
    fsops::move_file(&src, &dst)?;
    if db.track_by_path(&item.quarantine_path)?.is_some() {
        db.remap_track_path(&item.quarantine_path, &item.original_path)?;
    }
    let side = quarantine_sidecar_path(&src);
    if side.exists() {
        let _ = std::fs::remove_file(side);
    }
    db.mark_quarantine_restored(id, now_ms())?;
    Ok(item)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Track;
    use lofty::config::WriteOptions;
    use lofty::prelude::*;
    use lofty::tag::{Tag, TagType};

    fn write_wav(path: &Path, fill: u8) {
        let samples = 800u32;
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
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, b).unwrap();
    }

    fn tag_wav(path: &Path, title: &str, artist: &str, album: &str, track: u32, year: u32) {
        let mut tag = Tag::new(TagType::Id3v2);
        tag.set_title(title.into());
        tag.set_artist(artist.into());
        tag.set_album(album.into());
        tag.insert_text(lofty::tag::ItemKey::AlbumArtist, artist.into());
        tag.set_track(track);
        tag.set_date(lofty::tag::items::Timestamp {
            year: year as u16,
            ..Default::default()
        });
        tag.save_to_path(path, WriteOptions::default()).unwrap();
    }

    fn setup(name: &str) -> (PathBuf, PathBuf, Db) {
        let dir = std::env::temp_dir().join(format!("tunecraft-org-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let data = dir.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let db = Db::open(&data.join("library.db")).unwrap();
        (dir, data, db)
    }

    fn index(db: &mut Db, path: &Path, title: &str, artist: &str, album: &str, track: i64) {
        let (mtime, size) = library::stamp(path).unwrap();
        db.apply(
            &[Track {
                path: path.to_string_lossy().into_owned(),
                mtime,
                size,
                title: Some(title.into()),
                artist: Some(artist.into()),
                album_artist: Some(artist.into()),
                album: Some(album.into()),
                track_no: Some(track),
                year: Some(1973),
                ..Track::default()
            }],
            &[],
        )
        .unwrap();
    }

    #[test]
    fn rename_in_place_round_trip_restores_disk_and_db() {
        let (dir, data, mut db) = setup("rename");
        let src = dir.join("messy name.wav");
        write_wav(&src, 1);
        tag_wav(
            &src,
            "Money",
            "Pink Floyd",
            "The Dark Side of the Moon",
            6,
            1973,
        );
        index(
            &mut db,
            &src,
            "Money",
            "Pink Floyd",
            "The Dark Side of the Moon",
            6,
        );
        std::fs::write(dir.join("messy name.lrc"), b"lyrics").unwrap();

        let req = OrganizeRequest {
            mode: "rename_in_place".into(),
            paths: vec![dir.to_string_lossy().into_owned()],
            preserve_sidecars: true,
            ..OrganizeRequest::default()
        };
        let built = plan(&db, &data, &req, &[dir.to_string_lossy().into_owned()]).unwrap();
        assert!(built.counts.rename >= 1, "{built:?}");
        assert!(src.exists(), "plan must not write");
        let applied = apply(&mut db, &data, &built.id, true).unwrap();
        assert!(applied.errors.is_empty(), "{applied:?}");
        let renamed = dir.join("06 - Money.wav");
        assert!(renamed.exists(), "renamed file missing");
        assert!(!src.exists());
        assert!(dir.join("06 - Money.lrc").exists());
        assert!(
            db.track_by_path(renamed.to_str().unwrap())
                .unwrap()
                .is_some()
        );
        assert!(db.track_by_path(src.to_str().unwrap()).unwrap().is_none());

        let undone = undo(&mut db, &built.id).unwrap();
        assert!(undone.errors.is_empty(), "{undone:?}");
        assert!(src.exists());
        assert!(!renamed.exists());
        assert!(dir.join("messy name.lrc").exists());
        assert!(db.track_by_path(src.to_str().unwrap()).unwrap().is_some());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn move_into_template_and_copy_round_trip() {
        let (dir, data, mut db) = setup("move");
        let src = dir.join("inbox").join("track.wav");
        write_wav(&src, 2);
        tag_wav(
            &src,
            "Money",
            "Pink Floyd",
            "The Dark Side of the Moon",
            6,
            1973,
        );
        index(
            &mut db,
            &src,
            "Money",
            "Pink Floyd",
            "The Dark Side of the Moon",
            6,
        );
        std::fs::write(dir.join("inbox").join("cover.jpg"), b"cover").unwrap();
        let managed = dir.join("managed");

        let req = OrganizeRequest {
            mode: "move_into_template".into(),
            paths: vec![dir.join("inbox").to_string_lossy().into_owned()],
            target_root: Some(managed.to_string_lossy().into_owned()),
            preserve_sidecars: true,
            cleanup_empty_dirs: true,
            ..OrganizeRequest::default()
        };
        let built = plan(
            &db,
            &data,
            &req,
            &[dir.join("inbox").to_string_lossy().into_owned()],
        )
        .unwrap();
        assert!(built.counts.move_count >= 1, "{built:?}");
        apply(&mut db, &data, &built.id, true).unwrap();
        let dest = managed
            .join("Pink Floyd")
            .join("1973 - The Dark Side of the Moon")
            .join("06 - Money.wav");
        assert!(dest.exists(), "organized file missing: {}", dest.display());
        assert!(!src.exists());
        assert!(dest.parent().unwrap().join("cover.jpg").exists());
        assert!(db.track_by_path(dest.to_str().unwrap()).unwrap().is_some());

        undo(&mut db, &built.id).unwrap();
        assert!(src.exists());
        assert!(!dest.exists());
        assert!(db.track_by_path(src.to_str().unwrap()).unwrap().is_some());

        let copy_req = OrganizeRequest {
            mode: "copy_to_managed_folder".into(),
            paths: vec![dir.join("inbox").to_string_lossy().into_owned()],
            target_root: Some(managed.to_string_lossy().into_owned()),
            preserve_sidecars: true,
            ..OrganizeRequest::default()
        };
        let copy_built = plan(
            &db,
            &data,
            &copy_req,
            &[dir.join("inbox").to_string_lossy().into_owned()],
        )
        .unwrap();
        apply(&mut db, &data, &copy_built.id, true).unwrap();
        assert!(src.exists(), "copy must leave the original");
        assert!(dest.exists());
        undo(&mut db, &copy_built.id).unwrap();
        assert!(src.exists());
        assert!(!dest.exists());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn quarantine_duplicates_keeps_canonical_and_undo_restores() {
        let (dir, data, mut db) = setup("quar");
        let a = dir.join("keep").join("a.wav");
        let b = dir.join("dup").join("b.wav");
        write_wav(&a, 3);
        std::fs::create_dir_all(b.parent().unwrap()).unwrap();
        std::fs::copy(&a, &b).unwrap();
        tag_wav(&a, "Song", "Ann", "One", 1, 2000);
        tag_wav(&b, "Song", "Ann", "One", 1, 2000);
        index(&mut db, &a, "Song", "Ann", "One", 1);
        index(&mut db, &b, "Song", "Ann", "One", 1);
        let hash = super::super::sha256_file(&a).unwrap();
        let (ma, sa) = library::stamp(&a).unwrap();
        let (mb, sb) = library::stamp(&b).unwrap();
        db.store_file_hash(a.to_str().unwrap(), ma, sa, Some(&hash))
            .unwrap();
        db.store_file_hash(b.to_str().unwrap(), mb, sb, Some(&hash))
            .unwrap();

        let q = dir.join("quarantine");
        let req = OrganizeRequest {
            mode: "quarantine".into(),
            paths: vec![dir.to_string_lossy().into_owned()],
            quarantine_root: Some(q.to_string_lossy().into_owned()),
            quarantine_duplicates: true,
            ..OrganizeRequest::default()
        };
        let built = plan(&db, &data, &req, &[dir.to_string_lossy().into_owned()]).unwrap();
        assert_eq!(built.counts.quarantine, 1, "{built:?}");
        apply(&mut db, &data, &built.id, true).unwrap();
        assert!(a.exists() || b.exists());
        let listed = list_quarantine(&db).unwrap();
        assert_eq!(listed.len(), 1);
        assert!(Path::new(&listed[0].quarantine_path).exists());
        assert!(!Path::new(&listed[0].original_path).exists());

        undo(&mut db, &built.id).unwrap();
        assert!(a.exists());
        assert!(b.exists());
        assert!(db.track_by_path(a.to_str().unwrap()).unwrap().is_some());
        assert!(db.track_by_path(b.to_str().unwrap()).unwrap().is_some());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn apply_requires_confirm_and_leave_in_place_writes_nothing() {
        let (dir, data, mut db) = setup("safe");
        let src = dir.join("a.wav");
        write_wav(&src, 4);
        index(&mut db, &src, "A", "Ann", "One", 1);
        let req = OrganizeRequest {
            mode: "leave_in_place".into(),
            ..OrganizeRequest::default()
        };
        let built = plan(&db, &data, &req, &[]).unwrap();
        assert!(!built.touches_disk);
        assert!(apply(&mut db, &data, &built.id, false).is_err());
        assert!(src.exists());
        std::fs::remove_dir_all(dir).ok();
    }
}
