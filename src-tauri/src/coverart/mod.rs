//! Online album art: finds covers for albums that have none, from MusicBrainz and the Cover
//! Art Archive (no key needed), and keeps them in a cache folder in the app data directory.
//!
//! Rules this module keeps:
//! - Online lookups are off until the user turns them on (setting "online_art"); nothing leaves
//!   the computer before that.
//! - Local art always wins: an online cover is only shown when the album has no embedded picture
//!   and no folder image ([crate::art::album_thumb]).
//! - Music folders and files are never written to. Downloaded images live in "onlineart/" in the
//!   app data directory; the match (release id, confidence, status) is in the database's
//!   "online_art" table, on the user-data side, so it survives rescans and index rebuilds.
//! - A confident match is applied automatically; a likely one waits for review; the rest are
//!   remembered as "none" so they are not searched again until the user asks to retry.
//! - Providers sit behind [ArtProvider]. Discogs, Last.fm and fanart.tv (which need the user's
//!   own key) can be added later as more implementations; none exist yet.
//!
//! Modules: [scoring] (match confidence), [limiter] (request pacing), [musicbrainz] (the
//! provider), [job] (matching and the background job). The Tauri commands are at the bottom.

pub mod job;
pub mod limiter;
pub mod musicbrainz;
pub mod scoring;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::{Emitter, State};

use crate::App;
use crate::art;
use crate::db::OnlineArt;
use job::JobProgress;

pub const PROVIDER_MUSICBRAINZ: &str = "musicbrainz";

/// The album we want a cover for.
#[derive(Debug, Clone, PartialEq)]
pub struct AlbumQuery {
    pub album_artist: String,
    pub album: String,
    pub year: Option<i64>,
    /// Number of tracks we have (an album can be incomplete, so this only breaks ties).
    pub tracks: Option<i64>,
}

/// A release a provider offers for an album.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub provider: String,
    /// The provider's id for the release (MusicBrainz release id).
    pub id: String,
    /// The id of the group of editions it belongs to (MusicBrainz release group id).
    pub group_id: Option<String>,
    pub title: String,
    pub artist: String,
    pub year: Option<i64>,
    pub track_count: Option<i64>,
    pub country: Option<String>,
    /// The provider's own relevance, 0 to 100.
    pub provider_score: Option<f64>,
    /// Our match confidence, 0 to 1 (set by [scoring::rank]).
    #[serde(default)]
    pub confidence: f64,
    #[serde(default)]
    pub title_score: f64,
    #[serde(default)]
    pub artist_score: Option<f64>,
}

/// Which image to ask for first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prefer {
    /// The cover of any edition in the release group (most likely to exist).
    Group,
    /// The cover of this exact release, then the group's.
    Release,
}

/// A source of album art. Implementations do their own rate limiting and retrying.
pub trait ArtProvider: Send + Sync {
    fn id(&self) -> &'static str;
    /// Releases that might be this album, in the provider's own order. An empty list means no match.
    fn search(&self, q: &AlbumQuery) -> Result<Vec<Candidate>, String>;
    /// A front cover about "px" pixels wide. Ok(None) means the release has no cover.
    fn image(&self, c: &Candidate, px: u32, prefer: Prefer) -> Result<Option<Vec<u8>>, String>;
}

/// Shared state of the online art feature. One instance lives on [crate::App], so the Albums
/// view and the agent API share one provider (and therefore one MusicBrainz rate limit) and
/// one background job.
pub struct CoverState {
    provider: Mutex<Arc<dyn ArtProvider>>,
    running: AtomicBool,
    cancel: AtomicBool,
    progress: Mutex<JobProgress>,
}

impl CoverState {
    pub fn new() -> Self {
        let provider: Arc<dyn ArtProvider> =
            Arc::new(musicbrainz::MusicBrainz::new(env!("CARGO_PKG_VERSION")));
        Self {
            provider: Mutex::new(provider),
            running: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            progress: Mutex::new(JobProgress {
                phase: "idle".into(),
                ..JobProgress::default()
            }),
        }
    }

    fn provider(&self) -> Arc<dyn ArtProvider> {
        self.provider
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Swaps the provider. Tests use this so a fetch does not call MusicBrainz.
    #[cfg(test)]
    pub(crate) fn set_provider(&self, provider: Arc<dyn ArtProvider>) {
        *self.provider.lock().unwrap_or_else(|e| e.into_inner()) = provider;
    }
}

impl Default for CoverState {
    fn default() -> Self {
        Self::new()
    }
}

fn ensure_enabled(app: &App) -> Result<(), String> {
    let on = app
        .settings
        .lock()
        .map_err(|_| "settings lock poisoned")?
        .online_art;
    if on {
        Ok(())
    } else {
        Err("Online cover lookups are turned off. Turn them on under Online covers in the Albums view.".into())
    }
}

/// Turns online cover lookups on or off (saved in the settings).
#[tauri::command]
pub(crate) fn set_online_art(app: State<App>, enabled: bool) -> Result<(), String> {
    let mut settings = app.settings.lock().map_err(|_| "settings lock poisoned")?;
    settings.online_art = enabled;
    settings.save(&app.data_dir)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumCoverInfo {
    /// The album has an embedded picture or a folder image (which always wins).
    pub has_local: bool,
    pub status: Option<String>,
    pub confidence: Option<f64>,
    pub release_id: Option<String>,
}

#[tauri::command]
pub(crate) fn cover_album_info(
    app: State<App>,
    album_artist: String,
    album: String,
) -> Result<AlbumCoverInfo, String> {
    let db = app.db()?;
    let sources = db.album_art_sources(&album_artist, &album)?;
    let dirs: Vec<&str> = sources.iter().map(|s| s.path.as_str()).collect();
    let has_local = sources.iter().any(|s| s.has_art) || art::has_folder_art(&dirs);
    let rec = db.online_art(&album_artist, &album)?;
    Ok(AlbumCoverInfo {
        has_local,
        status: rec.as_ref().map(|r| r.status.clone()),
        confidence: rec.as_ref().and_then(|r| r.confidence),
        release_id: rec.and_then(|r| r.release_id),
    })
}

/// Releases that might be this album, best first (at most 8), for the user to choose from.
#[tauri::command]
pub(crate) async fn cover_search(
    app: State<'_, App>,
    album_artist: String,
    album: String,
) -> Result<Vec<Candidate>, String> {
    ensure_enabled(&app)?;
    let (year, tracks) = app.db()?.album_year_and_tracks(&album_artist, &album)?;
    let q = AlbumQuery {
        album_artist,
        album,
        year,
        tracks: Some(tracks),
    };
    let provider = app.covers.provider();
    tauri::async_runtime::spawn_blocking(move || {
        let mut ranked = scoring::rank(&q, provider.search(&q)?);
        ranked.truncate(8);
        Ok(ranked)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// A small preview (250 px JPEG) of a candidate's cover; empty when the release has none.
#[tauri::command]
pub(crate) async fn cover_preview(
    app: State<'_, App>,
    candidate: Candidate,
) -> Result<tauri::ipc::Response, String> {
    ensure_enabled(&app)?;
    let provider = app.covers.provider();
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        provider.image(&candidate, 250, Prefer::Release)
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(tauri::ipc::Response::new(bytes.unwrap_or_default()))
}

/// Uses the chosen candidate's cover for the album (a manual choice, kept as "applied").
#[tauri::command]
pub(crate) async fn cover_apply(
    app: State<'_, App>,
    album_artist: String,
    album: String,
    candidate: Candidate,
) -> Result<(), String> {
    ensure_enabled(&app)?;
    let provider = app.covers.provider();
    let data_dir = app.data_dir.clone();
    let c = candidate.clone();
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        provider.image(&c, job::IMAGE_PX, Prefer::Release)
    })
    .await
    .map_err(|e| e.to_string())??
    .ok_or("That release has no cover art.")?;
    let file = job::store_image(
        &data_dir,
        &candidate.provider,
        candidate.group_id.as_deref().unwrap_or(&candidate.id),
        &bytes,
    )?;
    app.db()?.put_online_art(&OnlineArt {
        album_artist,
        album,
        provider: candidate.provider.clone(),
        status: "applied".into(),
        release_id: Some(candidate.id.clone()),
        group_id: candidate.group_id.clone(),
        confidence: Some(candidate.confidence),
        image_file: Some(file),
        candidates: serde_json::to_string(&[&candidate]).ok(),
        source: "manual".into(),
        updated_at: 0,
    })
}

/// Confirms a cover that was waiting for review.
#[tauri::command]
pub(crate) fn cover_accept(
    app: State<App>,
    album_artist: String,
    album: String,
) -> Result<(), String> {
    let db = app.db()?;
    match db.online_art(&album_artist, &album)? {
        Some(r) if r.image_file.is_some() => {
            db.set_online_art_status(&album_artist, &album, "applied")?;
            Ok(())
        }
        _ => Err("There is no cover waiting for review for this album.".into()),
    }
}

/// Dismisses an online cover (waiting or already applied); it is not offered by the job again.
#[tauri::command]
pub(crate) fn cover_reject(
    app: State<App>,
    album_artist: String,
    album: String,
) -> Result<(), String> {
    let db = app.db()?;
    if !db.set_online_art_status(&album_artist, &album, "rejected")? {
        db.put_online_art(&OnlineArt {
            album_artist,
            album,
            provider: PROVIDER_MUSICBRAINZ.into(),
            status: "rejected".into(),
            release_id: None,
            group_id: None,
            confidence: None,
            image_file: None,
            candidates: None,
            source: "manual".into(),
            updated_at: 0,
        })?;
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewItem {
    pub album_artist: String,
    pub album: String,
    pub confidence: f64,
    /// The release behind the waiting cover.
    pub candidate: Option<Candidate>,
}

/// Covers waiting for the user's decision, newest first.
#[tauri::command]
pub(crate) fn cover_review_list(app: State<App>) -> Result<Vec<ReviewItem>, String> {
    Ok(app
        .db()?
        .online_art_with_status("review")?
        .into_iter()
        .map(|r| ReviewItem {
            candidate: r
                .candidates
                .as_deref()
                .and_then(|j| serde_json::from_str::<Vec<Candidate>>(j).ok())
                .and_then(|v| v.into_iter().next()),
            confidence: r.confidence.unwrap_or(0.0),
            album_artist: r.album_artist,
            album: r.album,
        })
        .collect())
}

/// Thumbnail (JPEG) of the cover waiting for review; empty when there is none.
#[tauri::command]
pub(crate) async fn cover_review_image(
    app: State<'_, App>,
    album_artist: String,
    album: String,
) -> Result<tauri::ipc::Response, String> {
    let file = app
        .db()?
        .online_art(&album_artist, &album)?
        .and_then(|r| r.image_file);
    let data_dir = app.data_dir.clone();
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        file.and_then(|f| art::online_thumb(&data_dir, &f))
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok(tauri::ipc::Response::new(bytes.unwrap_or_default()))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobStatus {
    #[serde(flatten)]
    pub progress: JobProgress,
    /// Records in the database by status, over all runs.
    pub total_applied: i64,
    pub total_review: i64,
    pub total_none: i64,
    pub total_rejected: i64,
}

/// Progress of the cover job plus how many records each status has. Does not require online
/// covers to be switched on (the caller can still show that they are off).
pub(crate) fn job_status(app: &App) -> Result<JobStatus, String> {
    let progress = app
        .covers
        .progress
        .lock()
        .map_err(|_| "progress lock poisoned")?
        .clone();
    let (a, r, n, x) = app.db()?.online_art_counts()?;
    Ok(JobStatus {
        progress,
        total_applied: a,
        total_review: r,
        total_none: n,
        total_rejected: x,
    })
}

#[tauri::command]
pub(crate) fn cover_job_status(app: State<App>) -> Result<JobStatus, String> {
    job_status(&app)
}

/// Starts looking up covers for every album that has none, in the background (one request per
/// second). Albums already looked up are skipped, so starting it again resumes. With
/// "retry_none" it also searches again for albums where an earlier search found nothing.
/// Progress: "cover_job_status"; "coverart-done" is emitted when it ends.
#[tauri::command]
pub(crate) fn cover_job_start(
    handle: tauri::AppHandle,
    app: State<App>,
    retry_none: bool,
) -> Result<(), String> {
    start_cover_job(&app, Some(handle), retry_none)
}

/// What one explicit album lookup did. "applied", "review" or "none" (see [job::Outcome]).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FetchOutcome {
    pub album_artist: String,
    pub album: String,
    pub has_local: bool,
    pub outcome: &'static str,
    pub confidence: Option<f64>,
    pub release_id: Option<String>,
    pub status: String,
}

/// Looks up one album now (the same search, scoring and cache as the background job).
/// Online covers must already be on. Music files are never written.
pub(crate) fn fetch_one_album(
    app: &App,
    album_artist: &str,
    album: &str,
) -> Result<FetchOutcome, String> {
    ensure_enabled(app)?;
    let db = app.db()?;
    let (year, tracks) = db.album_year_and_tracks(album_artist, album)?;
    if tracks == 0 {
        return Err(format!(
            "no album \"{album}\" by \"{album_artist}\" in the library"
        ));
    }
    let sources = db.album_art_sources(album_artist, album)?;
    let dirs: Vec<&str> = sources.iter().map(|s| s.path.as_str()).collect();
    let has_local = sources.iter().any(|s| s.has_art) || art::has_folder_art(&dirs);
    let q = AlbumQuery {
        album_artist: album_artist.to_string(),
        album: album.to_string(),
        year,
        tracks: Some(tracks),
    };
    let provider = app.covers.provider();
    let outcome = job::process_album(&db, provider.as_ref(), &app.data_dir, &q)?;
    let rec = db.online_art(album_artist, album)?;
    let word = match outcome {
        job::Outcome::Applied => "applied",
        job::Outcome::Review => "review",
        job::Outcome::NoMatch => "none",
    };
    Ok(FetchOutcome {
        album_artist: album_artist.to_string(),
        album: album.to_string(),
        has_local,
        outcome: word,
        confidence: rec.as_ref().and_then(|r| r.confidence),
        release_id: rec.and_then(|r| r.release_id),
        status: word.to_string(),
    })
}

/// Starts the background search for albums that have no cover. The same job the Albums view
/// starts, so a second start (from the UI or the API) is refused while one is running.
/// "on_done" is notified when the job ends; the API has no window handle and passes None.
pub(crate) fn start_cover_job(
    app: &App,
    on_done: Option<tauri::AppHandle>,
    retry_none: bool,
) -> Result<(), String> {
    ensure_enabled(app)?;
    let cover = Arc::clone(&app.covers);
    if cover.running.swap(true, Ordering::SeqCst) {
        return Err("The cover search is already running.".into());
    }
    cover.cancel.store(false, Ordering::SeqCst);
    set_progress(&cover, |p| {
        *p = JobProgress {
            running: true,
            phase: "preparing".into(),
            ..JobProgress::default()
        }
    });
    let data_dir = app.data_dir.clone();
    let db_path = data_dir.join("library.db");
    let provider = cover.provider();
    let job = Arc::clone(&cover);
    let spawned = std::thread::Builder::new()
        .name("tunecraft-coverart".into())
        .spawn(move || {
            let result = crate::db::Db::open(&db_path).and_then(|db| {
                let todo = job::pending_albums(&db, retry_none, None)?;
                Ok(job::run_job(
                    &db,
                    provider.as_ref(),
                    &data_dir,
                    &todo,
                    &job.cancel,
                    &mut |p| set_progress(&job, |slot| *slot = p.clone()),
                ))
            });
            if let Err(e) = result {
                set_progress(&job, |p| {
                    p.running = false;
                    p.phase = "error".into();
                    p.message = Some(e);
                });
            }
            job.running.store(false, Ordering::SeqCst);
            if let Some(handle) = on_done {
                let _ = handle.emit("coverart-done", ());
            }
        });
    if spawned.is_err() {
        cover.running.store(false, Ordering::SeqCst);
        return Err("could not start the cover search".into());
    }
    Ok(())
}

/// Stops the running cover search after the album it is working on. What was found is kept.
pub(crate) fn cancel_cover_job(app: &App) {
    app.covers.cancel.store(true, Ordering::SeqCst);
}

fn set_progress(cover: &CoverState, f: impl FnOnce(&mut JobProgress)) {
    if let Ok(mut p) = cover.progress.lock() {
        f(&mut p);
    }
}

/// Stops the running cover search after the album it is working on. What was found is kept.
#[tauri::command]
pub(crate) fn cover_job_cancel(app: State<App>) {
    cancel_cover_job(&app);
}

/// The folder of cached online covers (for the settings page and tests).
pub fn cache_dir(data_dir: &std::path::Path) -> PathBuf {
    job::image_dir(data_dir)
}
