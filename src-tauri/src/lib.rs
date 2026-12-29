//! TuneCraft core library.
//!
//! The Tauri shell in [run] wires the Rust core to the UI. All behavior lives in the modules
//! below and in the command functions here, which are thin: a front end (the webview now, a
//! local API later) only calls commands and never touches playback or the library directly.
//! - [api]: the local HTTP API for scripts, the `tunecraft` command-line tool and AI agents
//! - [audio]: gapless playback engine, output devices and device fallback
//! - [library]: folder scanning (lofty tags, incremental, parallel)
//! - [db]: SQLite track index, user data, albums, playlists, full-text search, migrations
//! - [asf]: reader for WMA/ASF tags and properties (lofty has no ASF support)
//! - [ffmpeg]: optional FFmpeg sidecar decoder for formats symphonia cannot play (never bundled)
//! - [hash]: audio-content hashes that let play history follow files that are moved or renamed
//! - [art]: album cover art and the thumbnail cache
//! - [coverart]: online cover lookups (MusicBrainz, Cover Art Archive), off by default
//! - [stats]: play and skip counting
//! - [watch]: folder watching that triggers incremental rescans
//! - [settings]: small JSON settings in the app data directory
//! - [session]: window, view and paused-queue restore
//! - [tags]: tag and cover-art writing with plan + undo
//! - [ingest]: catalog, forensic audit, and safe organize / rename / quarantine
//! - [fingerprint]: acoustic fingerprints, AcoustID / MusicBrainz lookup, review and write-back
//! - [suno]: Suno cloud library, streaming, lyrics and optional download
//! - [media_server]: LAN media server (DLNA/UPnP AV and OpenSubsonic), off by default

mod api;
pub mod art;
pub mod asf;
pub mod audio;
pub mod coverart;
pub mod db;
pub mod ffmpeg;
pub mod fingerprint;
pub mod hash;
pub mod import;
pub mod ingest;
pub mod library;
pub(crate) mod magic;
pub mod media;
pub mod media_server;
pub mod session;
pub mod settings;
pub mod stats;
pub mod suno;
pub mod tags;
#[cfg(test)]
pub(crate) mod testhttp;
pub mod watch;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};
use tauri::{Emitter, Manager, PhysicalPosition, PhysicalSize, State, WindowEvent};

use audio::{
    Engine, PrevAction, Repeat, ReplayGainConfig, ReplayGainMode, Status, previous_target,
};
use db::{AlbumRow, Db, PlaylistFolder, PlaylistInfo, SmartRules, Source, TrackRow};
use session::{Session, UiSession, WindowGeom};
use settings::Settings;
use stats::{PlayTracker, Playing, StatEvent};

/// Everything the commands share.
pub(crate) struct App {
    pub(crate) data_dir: PathBuf,
    pub(crate) settings: Mutex<Settings>,
    /// The playback engine, opened on first use so the app starts even without a sound card.
    player: Mutex<Option<Engine>>,
    scanning: AtomicBool,
    tracker: Mutex<PlayTracker>,
    watcher: Mutex<Option<watch::LibraryWatcher>>,
    /// Why the audio output is not the one the user chose, if it is not.
    audio_notice: Mutex<Option<String>>,
    /// A background hash pass is running.
    hashing: AtomicBool,
    /// (done, total) of the running hash pass.
    hash_progress: Mutex<Option<(usize, usize)>>,
    /// The FFmpeg download is running.
    ffmpeg_installing: AtomicBool,
    ffmpeg_cancel: AtomicBool,
    /// The local agent API server, while it is switched on.
    api: Mutex<Option<api::server::Server>>,
    /// Why the API could not start (a port in use, for example).
    api_error: Mutex<Option<String>>,
    /// Online cover lookups. Shared with the agent API so both use one rate limit and one job.
    pub(crate) covers: Arc<coverart::CoverState>,
    /// Shuffle and repeat are remembered even while the sound card is closed.
    shuffle: AtomicBool,
    repeat: AtomicU8,
    replaygain: Mutex<ReplayGainConfig>,
    /// OS media session (no-op when the platform has none).
    media: Mutex<media::Session>,
    /// Library roots that were online the last time the watcher was started.
    watched_online: Mutex<Vec<String>>,
    /// Last saved session (window, view, paused queue).
    session: Mutex<Session>,
    /// Read-only ingest / forensic audit job.
    pub(crate) ingest: Arc<ingest::IngestState>,
    /// Suno cloud library sync and credentials.
    pub(crate) suno: Arc<suno::SunoState>,
    /// Acoustic fingerprint and lookup job.
    pub(crate) fingerprint: Arc<fingerprint::FingerprintState>,
    /// LAN media server (DLNA and OpenSubsonic), while it is switched on.
    pub(crate) media_server: Mutex<Option<media_server::Manager>>,
    /// Why the media server could not start.
    pub(crate) media_server_error: Mutex<Option<String>>,
}

/// Lets the API server reach the app state from its own threads.
struct TauriHost(tauri::AppHandle);

impl api::server::Host for TauriHost {
    fn app(&self) -> &App {
        self.0.state::<App>().inner()
    }
}

impl App {
    fn new(data_dir: PathBuf) -> Self {
        let settings = Settings::load(&data_dir);
        let session = Session::load(&data_dir);
        let shuffle = settings.shuffle;
        let repeat = Repeat::parse(&settings.repeat).unwrap_or(Repeat::Off);
        let replaygain = ReplayGainConfig {
            mode: ReplayGainMode::parse(&settings.replaygain).unwrap_or(ReplayGainMode::Off),
            preamp_db: settings.replaygain_preamp,
        };
        App {
            settings: Mutex::new(settings),
            data_dir,
            player: Mutex::new(None),
            scanning: AtomicBool::new(false),
            tracker: Mutex::new(PlayTracker::default()),
            watcher: Mutex::new(None),
            audio_notice: Mutex::new(None),
            hashing: AtomicBool::new(false),
            hash_progress: Mutex::new(None),
            api: Mutex::new(None),
            api_error: Mutex::new(None),
            ffmpeg_installing: AtomicBool::new(false),
            ffmpeg_cancel: AtomicBool::new(false),
            covers: Arc::new(coverart::CoverState::new()),
            shuffle: AtomicBool::new(shuffle),
            repeat: AtomicU8::new(repeat as u8),
            replaygain: Mutex::new(replaygain),
            media: Mutex::new(media::Session::noop()),
            watched_online: Mutex::new(Vec::new()),
            session: Mutex::new(session),
            ingest: Arc::new(ingest::IngestState::new()),
            suno: Arc::new(suno::SunoState::new()),
            fingerprint: Arc::new(fingerprint::FingerprintState::new()),
            media_server: Mutex::new(None),
            media_server_error: Mutex::new(None),
        }
    }

    /// Current playback state. Never opens the audio device.
    fn status(&self) -> Status {
        let slot = self.player.lock().ok();
        let mut status = match slot.as_deref().and_then(|s| s.as_ref()) {
            Some(engine) => engine.status(),
            None => Status {
                state: "stopped",
                index: None,
                path: None,
                position_secs: 0.0,
                duration_secs: None,
                volume: 1.0,
                queue_len: 0,
                underrun_frames: 0,
                error: None,
                shuffle: false,
                repeat: Repeat::Off,
                replaygain: "off".into(),
                replaygain_preamp: 0.0,
            },
        };
        // The app remembers the modes before the engine exists, and is the source of truth.
        status.shuffle = self.shuffle.load(Ordering::Relaxed);
        status.repeat = Repeat::from_u8(self.repeat.load(Ordering::Relaxed));
        if let Ok(cfg) = self.replaygain.lock() {
            status.replaygain = cfg.mode.as_str().to_string();
            status.replaygain_preamp = cfg.preamp_db;
        }
        status
    }

    /// Previous restarts the current track after 3 seconds. Earlier than that it steps back
    /// in the play order. Does not open the sound card when nothing is playing.
    pub(crate) fn previous(&self) -> Result<(), String> {
        let status = self.status();
        if status.state == "stopped" {
            return Err("nothing is playing".into());
        }
        match previous_target(
            status.position_secs,
            status.index.unwrap_or(0),
            status.queue_len,
            status.repeat,
        )? {
            PrevAction::Restart => self.with_engine(|e| e.seek(0.0)),
            PrevAction::Jump(pos) => {
                self.note_user_skip();
                self.with_engine(|e| e.jump(pos))
            }
        }
    }

    /// Shuffle on permutes the tracks that have not started. Off restores queue order.
    /// Remembered while the sound card is closed, and applied on the next play.
    pub(crate) fn set_shuffle(&self, on: bool) -> Result<(), String> {
        self.shuffle.store(on, Ordering::Relaxed);
        if let Some(engine) = self
            .player
            .lock()
            .map_err(|_| "player lock poisoned".to_string())?
            .as_ref()
        {
            engine.set_shuffle(on);
        }
        self.persist_playback_settings()
    }

    pub(crate) fn set_repeat(&self, mode: Repeat) -> Result<(), String> {
        self.repeat.store(mode as u8, Ordering::Relaxed);
        if let Some(engine) = self
            .player
            .lock()
            .map_err(|_| "player lock poisoned".to_string())?
            .as_ref()
        {
            engine.set_repeat(mode);
        }
        self.persist_playback_settings()
    }

    pub(crate) fn set_replaygain(
        &self,
        mode: ReplayGainMode,
        preamp_db: f32,
    ) -> Result<(), String> {
        let cfg = ReplayGainConfig {
            mode,
            preamp_db: preamp_db.clamp(-15.0, 15.0),
        };
        *self
            .replaygain
            .lock()
            .map_err(|_| "replaygain lock poisoned")? = cfg;
        if let Some(engine) = self
            .player
            .lock()
            .map_err(|_| "player lock poisoned".to_string())?
            .as_ref()
        {
            engine.set_replaygain(cfg);
        }
        self.persist_playback_settings()
    }

    fn persist_playback_settings(&self) -> Result<(), String> {
        let mut settings = self.settings.lock().map_err(|_| "settings lock poisoned")?;
        settings.shuffle = self.shuffle.load(Ordering::Relaxed);
        settings.repeat = Repeat::from_u8(self.repeat.load(Ordering::Relaxed))
            .as_str()
            .to_string();
        if let Ok(cfg) = self.replaygain.lock() {
            settings.replaygain = cfg.mode.as_str().to_string();
            settings.replaygain_preamp = cfg.preamp_db;
        }
        settings.save(&self.data_dir)
    }

    fn restore_enabled(&self) -> bool {
        self.settings
            .lock()
            .map(|s| s.restore_session)
            .unwrap_or(true)
    }

    /// Writes the current session file. Playback is snapshotted from the engine when it is open.
    pub(crate) fn save_session(&self) -> Result<(), String> {
        let mut session = self
            .session
            .lock()
            .map_err(|_| "session lock poisoned")?
            .clone();
        let status = self.status();
        let engine_open = self.player.lock().ok().is_some_and(|p| p.is_some());
        if status.state != "stopped" {
            session.playback.queue = self.queue_paths();
            session.playback.index = status.index.unwrap_or(0);
            session.playback.position_secs = status.position_secs;
            session.playback.volume = status.volume;
        } else if engine_open {
            session.playback.queue.clear();
            session.playback.index = 0;
            session.playback.position_secs = 0.0;
            session.playback.volume = status.volume;
        } else {
            session.playback.volume = status.volume;
        }
        session.save(&self.data_dir)?;
        *self.session.lock().map_err(|_| "session lock poisoned")? = session;
        Ok(())
    }

    pub(crate) fn save_ui_session(&self, ui: UiSession) -> Result<(), String> {
        {
            let mut session = self.session.lock().map_err(|_| "session lock poisoned")?;
            session.ui = ui;
        }
        self.save_session()
    }

    pub(crate) fn save_window_geom(&self, geom: WindowGeom) -> Result<(), String> {
        {
            let mut session = self.session.lock().map_err(|_| "session lock poisoned")?;
            session.window = geom;
        }
        self.save_session()
    }

    /// Reloads the saved queue paused. Missing files are dropped. Never starts audible playback.
    pub(crate) fn restore_playback(&self) -> Result<(), String> {
        if !self.restore_enabled() {
            return Ok(());
        }
        let playback = {
            let session = self.session.lock().map_err(|_| "session lock poisoned")?;
            session::sanitize_playback(&session.playback)
        };
        if playback.queue.is_empty() {
            return Ok(());
        }
        let paths: Vec<PathBuf> = playback.queue.iter().map(PathBuf::from).collect();
        self.with_engine(|e| {
            e.set_volume(playback.volume);
            e.restore_paused(paths, playback.index, playback.position_secs);
        })
    }

    pub(crate) fn queue_paths(&self) -> Vec<String> {
        self.player
            .lock()
            .ok()
            .and_then(|p| p.as_ref().map(|e| e.queue()))
            .unwrap_or_default()
    }

    pub(crate) fn publish_media(&self) {
        if let Ok(session) = self.media.lock() {
            session.publish(self);
        }
    }

    /// Chooses the output device by name (None = system default), saves the choice and closes
    /// the engine so the next play reopens it on the new device. Playback stops.
    fn set_device(&self, name: Option<String>) -> Result<(), String> {
        if let Some(n) = &name
            && !audio::list_output_devices()?.iter().any(|d| &d.name == n)
        {
            return Err(format!("audio output device not found: {n}"));
        }
        let mut settings = self.settings.lock().map_err(|_| "settings lock poisoned")?;
        settings.audio_device = name;
        settings.save(&self.data_dir)?;
        *self.player.lock().map_err(|_| "player lock poisoned")? = None; // drops the old engine
        *self
            .audio_notice
            .lock()
            .map_err(|_| "notice lock poisoned")? = None;
        Ok(())
    }

    fn with_engine<R>(&self, f: impl FnOnce(&Engine) -> R) -> Result<R, String> {
        let mut slot = self
            .player
            .lock()
            .map_err(|_| "player lock poisoned".to_string())?;
        if slot.is_none() {
            let saved = self
                .settings
                .lock()
                .map_err(|_| "settings lock poisoned")?
                .audio_device
                .clone();
            let devices = audio::list_output_devices()?;
            let chosen = audio::resolve_device(saved.as_deref(), &devices)?;
            let engine = Engine::open(Some(&chosen.device))?;
            engine.set_shuffle(self.shuffle.load(Ordering::Relaxed));
            engine.set_repeat(Repeat::from_u8(self.repeat.load(Ordering::Relaxed)));
            if let Ok(cfg) = self.replaygain.lock() {
                engine.set_replaygain(*cfg);
            }
            *slot = Some(engine);
            if let Ok(mut notice) = self.audio_notice.lock() {
                *notice = chosen.notice;
            }
        }
        Ok(f(slot.as_ref().expect("engine was just created")))
    }

    pub(crate) fn db(&self) -> Result<Db, String> {
        Db::open(&self.data_dir.join("library.db"))
    }

    pub(crate) fn library_folders(&self) -> Vec<String> {
        self.settings
            .lock()
            .ok()
            .map(|s| s.library_folders.clone())
            .unwrap_or_default()
    }

    pub(crate) fn add_library_folder(&self, folder: &str) -> Result<Vec<LibraryRoot>, String> {
        {
            let mut settings = self.settings.lock().map_err(|_| "settings lock poisoned")?;
            settings.add_folder(folder);
            settings.save(&self.data_dir)?;
        }
        Ok(self.library_status())
    }

    pub(crate) fn remove_library_folder(&self, folder: &str) -> Result<Vec<LibraryRoot>, String> {
        {
            let mut settings = self.settings.lock().map_err(|_| "settings lock poisoned")?;
            if !settings.remove_folder(folder) {
                return Err(format!("library folder not configured: {folder}"));
            }
            settings.save(&self.data_dir)?;
        }
        if let Ok(mut db) = self.db() {
            let _ = db.drop_tracks_under(folder);
        }
        Ok(self.library_status())
    }

    pub(crate) fn library_status(&self) -> Vec<LibraryRoot> {
        self.library_folders()
            .into_iter()
            .map(|path| LibraryRoot {
                online: library::root_online(Path::new(&path)),
                path,
            })
            .collect()
    }

    /// Scans every online library root. Offline roots are skipped and their tracks stay.
    pub(crate) fn scan_configured(
        &self,
        on_progress: &(dyn Fn(library::Progress) + Sync),
    ) -> Result<library::ScanSummary, String> {
        let roots: Vec<PathBuf> = self
            .library_folders()
            .into_iter()
            .map(PathBuf::from)
            .collect();
        let mut db = self.db()?;
        library::scan_all(&mut db, &roots, on_progress)
    }

    /// Structured ingest presets and options (read-only catalog by default).
    pub(crate) fn ingest_capabilities(&self) -> Value {
        ingest::capabilities_json(ffmpeg::active().is_some())
    }

    pub(crate) fn ingest_plan(&self, body: &Value) -> Result<Value, String> {
        let options = ingest::Options::from_value(body)?;
        ingest::plan(&options, &self.library_folders())
    }

    /// Starts a background ingest job. Adds chosen folders to the library list first.
    pub(crate) fn ingest_start(&self, body: &Value) -> Result<Value, String> {
        let options = ingest::Options::from_value(body)?;
        if !options.unimplemented_writers().is_empty() {
            return Err(format!(
                "{} is not built yet; run a zero-touch catalog first",
                options.unimplemented_writers().join(", ")
            ));
        }
        let roots = ingest::resolve_roots(&options, &self.library_folders())?;
        for root in &roots {
            if options.scope != "drive" {
                let _ = self.add_library_folder(&root.to_string_lossy());
            }
        }
        if options.online_art {
            let mut settings = self.settings.lock().map_err(|_| "settings lock poisoned")?;
            settings.online_art = true;
            settings.save(&self.data_dir)?;
        }
        ingest::start_job(
            Arc::clone(&self.ingest),
            self.data_dir.clone(),
            roots,
            options.clone(),
        )?;
        Ok(json!({
            "ok": true,
            "started": true,
            "touches_disk": false,
            "uses_network": options.uses_network(),
        }))
    }

    pub(crate) fn ingest_status(&self) -> ingest::IngestStatus {
        self.ingest.snapshot()
    }

    pub(crate) fn ingest_duplicates(&self) -> Result<db::DuplicateReport, String> {
        self.db()?.duplicate_report()
    }

    pub(crate) fn ingest_export(&self, report: &str, format: &str) -> Result<String, String> {
        ingest::export_text(&self.db()?, report, format)
    }

    pub(crate) fn organize_plan(
        &self,
        body: &Value,
    ) -> Result<ingest::organize::OrganizePlan, String> {
        let req = ingest::organize::OrganizeRequest::from_value(body)?;
        ingest::organize::plan(&self.db()?, &self.data_dir, &req, &self.library_folders())
    }

    pub(crate) fn organize_plans(&self, limit: i64) -> Result<Vec<db::OrganizePlanRow>, String> {
        ingest::organize::list_plans(&self.db()?, limit)
    }

    pub(crate) fn organize_get(&self, id: &str) -> Result<ingest::organize::OrganizePlan, String> {
        ingest::organize::get_plan(&self.db()?, id)
    }

    pub(crate) fn organize_apply(
        &self,
        id: &str,
        confirm: bool,
    ) -> Result<ingest::organize::ApplyResult, String> {
        ingest::organize::apply(&mut self.db()?, &self.data_dir, id, confirm)
    }

    pub(crate) fn organize_undo(&self, id: &str) -> Result<ingest::organize::UndoResult, String> {
        ingest::organize::undo(&mut self.db()?, id)
    }

    pub(crate) fn quarantine_list(&self) -> Result<Vec<db::QuarantineRow>, String> {
        ingest::organize::list_quarantine(&self.db()?)
    }

    pub(crate) fn quarantine_restore(
        &self,
        id: i64,
        confirm: bool,
    ) -> Result<db::QuarantineRow, String> {
        ingest::organize::restore_quarantine(&mut self.db()?, id, confirm)
    }

    pub(crate) fn fingerprint_status(&self) -> fingerprint::FpStatus {
        self.fingerprint.snapshot()
    }

    pub(crate) fn fingerprint_run(&self, body: &Value) -> Result<Value, String> {
        let req: fingerprint::RunRequest = serde_json::from_value(body.clone()).unwrap_or_default();
        if req.lookup && !fingerprint::auth::load(&self.data_dir).connected() {
            return Err("set an AcoustID application API key in Settings first".into());
        }
        fingerprint::start_job(Arc::clone(&self.fingerprint), self.data_dir.clone(), req)?;
        Ok(json!({ "ok": true, "started": true, "touches_disk": false }))
    }

    pub(crate) fn fingerprint_cancel(&self) -> Value {
        fingerprint::cancel_job(&self.fingerprint);
        json!({ "ok": true, "cancelling": true })
    }

    pub(crate) fn fingerprint_results(&self) -> Result<Value, String> {
        fingerprint::results_json(&self.db()?)
    }

    pub(crate) fn fingerprint_lookup(&self, body: &Value) -> Result<Value, String> {
        let mut body = body.clone();
        if let Some(obj) = body.as_object_mut() {
            obj.insert("lookup".into(), json!(true));
        } else {
            body = json!({ "lookup": true });
        }
        self.fingerprint_run(&body)
    }

    pub(crate) fn fingerprint_review_list(&self) -> Result<Value, String> {
        Ok(json!({ "items": self.db()?.list_review(None)? }))
    }

    pub(crate) fn fingerprint_review_accept(&self, body: &Value) -> Result<Value, String> {
        let db = self.db()?;
        if let Some(th) = body.get("threshold").and_then(Value::as_f64) {
            let n = db.accept_review_above(th)?;
            return Ok(json!({ "ok": true, "accepted": n }));
        }
        let ids: Vec<i64> = body
            .get("ids")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .or_else(|| body.get("id").and_then(Value::as_i64).map(|id| vec![id]))
            .unwrap_or_default();
        if ids.is_empty() {
            return Err("give review id, ids, or threshold".into());
        }
        for id in &ids {
            db.set_review_status(*id, "accepted")?;
        }
        Ok(json!({ "ok": true, "accepted": ids.len() }))
    }

    pub(crate) fn fingerprint_review_reject(&self, body: &Value) -> Result<Value, String> {
        let db = self.db()?;
        let ids: Vec<i64> = body
            .get("ids")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .or_else(|| body.get("id").and_then(Value::as_i64).map(|id| vec![id]))
            .unwrap_or_default();
        if ids.is_empty() {
            return Err("give review id or ids".into());
        }
        for id in &ids {
            db.set_review_status(*id, "rejected")?;
        }
        Ok(json!({ "ok": true, "rejected": ids.len() }))
    }

    pub(crate) fn fingerprint_plan(&self, body: &Value) -> Result<Value, String> {
        let req: fingerprint::WritebackRequest =
            serde_json::from_value(body.clone()).unwrap_or(fingerprint::WritebackRequest {
                target: "db".into(),
                paths: Vec::new(),
            });
        fingerprint::plan_writeback(&self.db()?, &req)
    }

    pub(crate) fn fingerprint_apply(&self, body: &Value) -> Result<Value, String> {
        let id = body
            .get("planId")
            .or_else(|| body.get("plan_id"))
            .and_then(Value::as_str)
            .ok_or("planId is required")?;
        let confirm = body
            .get("confirm")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        fingerprint::apply_writeback(&mut self.db()?, id, confirm)
    }

    pub(crate) fn fingerprint_undo(&self, body: &Value) -> Result<Value, String> {
        let id = body
            .get("planId")
            .or_else(|| body.get("plan_id"))
            .and_then(Value::as_str)
            .ok_or("planId is required")?;
        fingerprint::undo_writeback(&mut self.db()?, id)
    }

    pub(crate) fn fingerprint_art_plan(&self, body: &Value) -> Result<Value, String> {
        let path = body
            .get("path")
            .and_then(Value::as_str)
            .ok_or("path is required")?;
        let mb = fingerprint::musicbrainz::MbClient::new(
            self.fingerprint
                .mb_base
                .lock()
                .map(|s| s.clone())
                .unwrap_or_else(|_| fingerprint::musicbrainz::MB_BASE.into()),
            self.fingerprint
                .caa_base
                .lock()
                .map(|s| s.clone())
                .unwrap_or_else(|_| fingerprint::musicbrainz::CAA_BASE.into()),
        );
        let plan = fingerprint::art::plan_upgrade(&self.db()?, &mb, &self.data_dir, path)?;
        serde_json::to_value(plan).map_err(|e| e.to_string())
    }

    pub(crate) fn fingerprint_art_apply(&self, body: &Value) -> Result<Value, String> {
        let id = body
            .get("planId")
            .or_else(|| body.get("plan_id"))
            .and_then(Value::as_str)
            .ok_or("planId is required")?;
        let confirm = body
            .get("confirm")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let result = tags::apply(&mut self.db()?, id, confirm)?;
        serde_json::to_value(result).map_err(|e| e.to_string())
    }

    pub(crate) fn acoustid_status(&self) -> Value {
        fingerprint::auth::status_json(&self.data_dir)
    }

    pub(crate) fn acoustid_connect(
        &self,
        client_key: &str,
        user_key: &str,
    ) -> Result<Value, String> {
        fingerprint::auth::connect(&self.data_dir, client_key, user_key)?;
        Ok(self.acoustid_status())
    }

    pub(crate) fn acoustid_disconnect(&self) -> Result<Value, String> {
        fingerprint::auth::clear(&self.data_dir)?;
        Ok(self.acoustid_status())
    }

    pub(crate) fn fingerprint_quarantine_plan(&self, body: &Value) -> Result<Value, String> {
        let root = body
            .get("quarantineRoot")
            .or_else(|| body.get("quarantine_root"))
            .and_then(Value::as_str)
            .ok_or("quarantineRoot is required")?;
        let plan = fingerprint::plan_quarantine_extras(
            &self.db()?,
            &self.data_dir,
            root,
            &self.library_folders(),
        )?;
        serde_json::to_value(plan).map_err(|e| e.to_string())
    }

    fn apply_stats(&self, events: Vec<StatEvent>) {
        if events.is_empty() {
            return;
        }
        let Ok(db) = self.db() else { return };
        for event in events {
            let _ = match event {
                StatEvent::Played(path) => db.record_play(&path),
                StatEvent::Skipped(path) => db.record_skip(&path),
            };
        }
    }

    /// Looks at the player once and counts plays. Called a few times a second by a monitor thread.
    fn tick(&self) {
        let status = match self.player.lock() {
            Ok(slot) => slot.as_ref().map(Engine::status),
            Err(_) => return,
        };
        let events = match (self.tracker.lock(), status) {
            (Ok(mut tracker), Some(s)) if s.state != "stopped" && s.path.is_some() => {
                let path = s.path.clone().unwrap_or_default();
                tracker.observe(Some(Playing {
                    index: s.index.unwrap_or(0),
                    path: &path,
                    playing: s.state == "playing",
                    position: s.position_secs,
                    duration: s.duration_secs,
                }))
            }
            (Ok(mut tracker), _) => tracker.observe(None),
            _ => return,
        };
        self.apply_stats(events);
        self.publish_media();
    }

    /// The user is leaving the current track (next, or a new list): counts a skip if it is early.
    fn note_user_skip(&self) {
        self.tick();
        let event = self.tracker.lock().ok().and_then(|mut t| t.user_skip());
        self.apply_stats(event.into_iter().collect());
    }

    /// If the output device has gone away, stops playback and explains where the next play goes.
    fn check_device(&self) {
        let Ok(mut slot) = self.player.lock() else {
            return;
        };
        let Some(engine) = slot.as_ref() else { return };
        let devices = audio::list_output_devices();
        let gone = engine.is_lost()
            || devices
                .as_ref()
                .is_ok_and(|d| !d.iter().any(|x| x.name == engine.device_name()));
        if !gone {
            return;
        }
        let lost = engine.device_name().to_string();
        *slot = None; // drops the engine, which stops playback and closes the device
        drop(slot);
        let saved = self
            .settings
            .lock()
            .ok()
            .and_then(|s| s.audio_device.clone());
        let next = devices
            .ok()
            .and_then(|d| audio::resolve_device(saved.as_deref(), &d).ok());
        let text = match next {
            Some(r) => format!(
                "The audio output \"{lost}\" is no longer available, so playback stopped. The next play uses \"{}\"; your saved choice is kept.",
                r.device
            ),
            None => format!(
                "The audio output \"{lost}\" is no longer available and no other usable output was found."
            ),
        };
        if let Ok(mut notice) = self.audio_notice.lock() {
            *notice = Some(text);
        }
    }
}

/// Lists audio output devices.
#[tauri::command]
fn audio_devices() -> Result<Vec<audio::AudioDevice>, String> {
    audio::list_output_devices()
}

#[tauri::command]
fn get_settings(app: State<App>) -> Settings {
    app.settings.lock().map(|s| s.clone()).unwrap_or_default()
}

/// Saves the theme ("system", "light" or "dark").
#[tauri::command]
fn set_theme(app: State<App>, theme: String) -> Result<Settings, String> {
    let mut s = app.settings.lock().map_err(|_| "settings lock poisoned")?;
    s.theme = settings::normalize_theme(&theme);
    s.save(&app.data_dir)?;
    Ok(s.clone())
}

/// Turns session restore on or off.
#[tauri::command]
fn set_restore_session(app: State<App>, enabled: bool) -> Result<Settings, String> {
    let mut s = app.settings.lock().map_err(|_| "settings lock poisoned")?;
    s.restore_session = enabled;
    s.save(&app.data_dir)?;
    Ok(s.clone())
}

#[tauri::command]
fn get_session(app: State<App>) -> Session {
    app.session.lock().map(|s| s.clone()).unwrap_or_default()
}

#[tauri::command]
fn save_ui_session(app: State<App>, ui: UiSession) -> Result<(), String> {
    app.save_ui_session(ui)
}

#[tauri::command]
fn save_window_geom(app: State<App>, geom: WindowGeom) -> Result<(), String> {
    app.save_window_geom(geom)
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LibraryRoot {
    pub path: String,
    pub online: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppInfo {
    /// Set when the audio output in use is not the saved choice (shown to the user).
    audio_notice: Option<String>,
    /// The library folder is being watched for changes.
    watching: bool,
    /// Progress of the background hash pass (files done, files to do), while it runs.
    hashing: Option<HashingInfo>,
    /// Configured library roots and whether each is reachable.
    library_roots: Vec<LibraryRoot>,
}

#[derive(Serialize)]
struct HashingInfo {
    done: usize,
    total: usize,
}

#[tauri::command]
fn app_info(app: State<App>) -> AppInfo {
    AppInfo {
        audio_notice: app.audio_notice.lock().ok().and_then(|n| n.clone()),
        watching: app.watcher.lock().is_ok_and(|w| w.is_some()),
        hashing: app
            .hash_progress
            .lock()
            .ok()
            .and_then(|p| *p)
            .map(|(done, total)| HashingInfo { done, total }),
        library_roots: app.library_status(),
    }
}

/// Number of remembered files that are gone (their ratings, counts and playlist entries are kept
/// in case they come back or reappear under another name).
#[tauri::command]
fn orphan_count(app: State<App>) -> Result<i64, String> {
    app.db()?.orphan_count()
}

/// Forgets the history of files that have been gone for more than "older_than_days" days.
/// Only ever runs when asked. Returns how many were removed.
#[tauri::command]
fn purge_orphans(app: State<App>, older_than_days: i64) -> Result<usize, String> {
    app.db()?.purge_orphans(older_than_days)
}

/// The newest moved or copied file relinks, newest first.
#[tauri::command]
fn relink_log(app: State<App>, limit: i64) -> Result<Vec<db::RelinkLogRow>, String> {
    app.db()?.relink_log(limit.clamp(1, 500))
}

/// Chooses the output device by name (None = system default), saves the choice and reopens
/// the engine on it. Playback stops.
#[tauri::command]
fn set_audio_device(app: State<App>, name: Option<String>) -> Result<(), String> {
    app.set_device(name)
}

/// Starts, restarts or stops the local agent API to match the saved settings.
fn api_apply(handle: &tauri::AppHandle) {
    let app = handle.state::<App>();
    let (enabled, port) = app
        .settings
        .lock()
        .map(|s| (s.api_enabled, s.api_port))
        .unwrap_or((false, 0));
    if let Ok(mut slot) = app.api.lock()
        && let Some(server) = slot.take()
    {
        server.stop();
        api::mark_stopped(&app.data_dir);
    }
    if let Ok(mut e) = app.api_error.lock() {
        *e = None;
    }
    if !enabled {
        return;
    }
    let port = if port == 0 { api::DEFAULT_PORT } else { port };
    let started = api::load_or_create_token(&app.data_dir).and_then(|token| {
        let host = std::sync::Arc::new(TauriHost(handle.clone()));
        let server = api::server::Server::start(host, port, token.clone())?;
        api::write_connection(
            &app.data_dir,
            &api::Connection {
                port: server.port(),
                token,
                running: true,
                pid: std::process::id(),
            },
        )?;
        Ok(server)
    });
    match started {
        Ok(server) => {
            if let Ok(mut slot) = app.api.lock() {
                *slot = Some(server);
            }
        }
        Err(e) => {
            eprintln!("agent API did not start: {e}");
            if let Ok(mut slot) = app.api_error.lock() {
                *slot = Some(e);
            }
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ApiInfo {
    enabled: bool,
    port: u16,
    running: bool,
    error: Option<String>,
    /// The file the command-line tool reads to find the port and token.
    connection_file: String,
}

fn api_info_of(app: &App) -> ApiInfo {
    let s = app.settings.lock().map(|s| s.clone()).unwrap_or_default();
    ApiInfo {
        enabled: s.api_enabled,
        port: if s.api_port == 0 {
            api::DEFAULT_PORT
        } else {
            s.api_port
        },
        running: app.api.lock().is_ok_and(|a| a.is_some()),
        error: app.api_error.lock().ok().and_then(|e| e.clone()),
        connection_file: api::connection_file(&app.data_dir).display().to_string(),
    }
}

#[tauri::command]
fn api_info(app: State<App>) -> ApiInfo {
    api_info_of(&app)
}

/// Turns the local agent API on or off and sets its port (None keeps the current one).
#[tauri::command]
fn api_set(
    handle: tauri::AppHandle,
    app: State<App>,
    enabled: bool,
    port: Option<u16>,
) -> Result<ApiInfo, String> {
    {
        let mut s = app.settings.lock().map_err(|_| "settings lock poisoned")?;
        s.api_enabled = enabled;
        if let Some(p) = port {
            s.api_port = p;
        }
        s.save(&app.data_dir)?;
    }
    api_apply(&handle);
    Ok(api_info_of(&app))
}

/// Starts, restarts or stops the LAN media server to match the saved settings.
fn media_server_apply(app: &App) {
    if let Ok(mut slot) = app.media_server.lock()
        && let Some(mgr) = slot.take()
    {
        mgr.stop();
    }
    if let Ok(mut e) = app.media_server_error.lock() {
        *e = None;
    }
    let cfg = app
        .settings
        .lock()
        .ok()
        .map(|s| media_server::MediaConfig::from_settings(&s))
        .unwrap_or_default();
    if !cfg.enabled {
        return;
    }
    match media_server::Manager::start(app.data_dir.clone(), cfg, app.suno.clone()) {
        Ok(mgr) => {
            if let Ok(mut slot) = app.media_server.lock() {
                *slot = Some(mgr);
            }
        }
        Err(e) => {
            eprintln!("media server did not start: {e}");
            if let Ok(mut slot) = app.media_server_error.lock() {
                *slot = Some(e);
            }
        }
    }
}

pub(crate) fn media_server_status(app: &App) -> serde_json::Value {
    let cfg = app
        .settings
        .lock()
        .ok()
        .map(|s| media_server::MediaConfig::from_settings(&s))
        .unwrap_or_default();
    let mut body = if let Ok(slot) = app.media_server.lock()
        && let Some(mgr) = slot.as_ref()
    {
        mgr.status_json()
    } else {
        media_server::idle_status(&app.data_dir, &cfg)
    };
    if let Some(obj) = body.as_object_mut() {
        obj.insert("enabled".into(), json!(cfg.enabled));
        obj.insert("config".into(), media_server::config_json(&cfg));
        obj.insert(
            "users".into(),
            json!(media_server::users::public_list(&app.data_dir)),
        );
        obj.insert(
            "error".into(),
            json!(app.media_server_error.lock().ok().and_then(|e| e.clone())),
        );
        obj.insert(
            "allowOutsideWarning".into(),
            json!("Allowing addresses outside your network exposes the library beyond your Wi-Fi. Leave this off unless you understand the risk."),
        );
    }
    body
}

pub(crate) fn media_server_set_config(
    app: &App,
    patch: &Value,
) -> Result<serde_json::Value, String> {
    {
        let mut s = app.settings.lock().map_err(|_| "settings lock poisoned")?;
        if let Some(v) = patch.get("enabled").and_then(Value::as_bool) {
            s.media_server_enabled = v;
        }
        if let Some(v) = patch.get("dlna").and_then(Value::as_bool) {
            s.media_server_dlna = v;
        }
        if let Some(v) = patch.get("subsonic").and_then(Value::as_bool) {
            s.media_server_subsonic = v;
        }
        if let Some(v) = patch.get("friendlyName").and_then(Value::as_str) {
            s.media_server_name = v.to_string();
        }
        if let Some(v) = patch.get("port").and_then(Value::as_u64) {
            s.media_server_port = v as u16;
        }
        if let Some(v) = patch.get("interface").and_then(Value::as_str) {
            s.media_server_interface = v.to_string();
        }
        if let Some(v) = patch.get("includeHidden").and_then(Value::as_bool) {
            s.media_server_include_hidden = v;
        }
        if let Some(v) = patch.get("includeSuno").and_then(Value::as_bool) {
            s.media_server_include_suno = v;
        }
        if let Some(v) = patch.get("allowOutside").and_then(Value::as_bool) {
            s.media_server_allow_outside = v;
        }
        s.save(&app.data_dir)?;
    }
    media_server_apply(app);
    Ok(media_server_status(app))
}

#[tauri::command]
fn media_server_info(app: State<App>) -> serde_json::Value {
    media_server_status(&app)
}

#[tauri::command]
fn media_server_set(app: State<App>, config: Value) -> Result<serde_json::Value, String> {
    media_server_set_config(&app, &config)
}

#[tauri::command]
fn media_server_user_set(
    app: State<App>,
    username: String,
    password: String,
) -> Result<serde_json::Value, String> {
    media_server::users::upsert(&app.data_dir, &username, &password)?;
    Ok(media_server_status(&app))
}

#[tauri::command]
fn media_server_user_remove(
    app: State<App>,
    username: String,
) -> Result<serde_json::Value, String> {
    media_server::users::remove(&app.data_dir, &username)?;
    Ok(media_server_status(&app))
}

/// Makes a new API token; the old one stops working at once.
#[tauri::command]
fn api_reset_token(handle: tauri::AppHandle, app: State<App>) -> Result<ApiInfo, String> {
    api::write_connection(
        &app.data_dir,
        &api::Connection {
            port: 0,
            token: api::new_token()?,
            running: false,
            pid: 0,
        },
    )?;
    api_apply(&handle);
    Ok(api_info_of(&app))
}

/// Runs an incremental scan of every online library root unless one is already running.
/// Returns false when busy. A background run (from the folder watcher) reports nothing unless
/// something changed. Offline roots are skipped and their tracks are left alone.
fn scan_now(handle: &tauri::AppHandle, _folder: &str, background: bool) -> bool {
    let app = handle.state::<App>();
    if app.scanning.swap(true, Ordering::SeqCst) {
        if !background {
            let _ = handle.emit("scan-error", "a scan is already running");
        }
        return false;
    }
    let result = app.scan_configured(&|p| {
        if !background {
            let _ = handle.emit("scan-progress", p);
        }
    });
    app.scanning.store(false, Ordering::SeqCst);
    start_hash_pass(handle);
    match result {
        Ok(s) if background && s.added + s.updated + s.removed == 0 => {}
        Ok(s) => {
            let _ = handle.emit("scan-done", s);
        }
        Err(e) => {
            let _ = handle.emit("scan-error", e);
        }
    }
    true
}

/// Hashes the audio of every track that has no current hash, in the background and at low
/// priority, then relinks moved or copied files to their history. Does nothing when a pass is
/// already running (it picks up newly scanned files itself). Progress is part of "app_info";
/// "relinked" is emitted with a summary when history was carried over.
fn start_hash_pass(handle: &tauri::AppHandle) {
    let app = handle.state::<App>();
    if app.hashing.swap(true, Ordering::SeqCst) {
        return;
    }
    let handle = handle.clone();
    let spawned = std::thread::Builder::new()
        .name("tunecraft-hash".into())
        .spawn({
            let handle = handle.clone();
            move || {
                let app = handle.state::<App>();
                let mut total = hash::HashSummary::default();
                if let Ok(db) = app.db() {
                    let stop = AtomicBool::new(false);
                    loop {
                        let wait = || app.scanning.load(Ordering::SeqCst);
                        let progress = |p: hash::HashProgress| {
                            if let Ok(mut slot) = app.hash_progress.lock() {
                                *slot = Some((p.done, p.total));
                            }
                        };
                        match hash::run_pass(&db, 2, &stop, &wait, &progress) {
                            Ok(s) => {
                                let worked = s.hashed + s.unreadable > 0;
                                total.hashed += s.hashed;
                                total.moved += s.moved;
                                total.copied += s.copied;
                                // Files that appeared during the pass are picked up by another round.
                                if !worked || db.pending_hash_count().unwrap_or(0) == 0 {
                                    break;
                                }
                            }
                            Err(e) => {
                                eprintln!("hash pass failed: {e}");
                                break;
                            }
                        }
                    }
                }
                if let Ok(mut slot) = app.hash_progress.lock() {
                    *slot = None;
                }
                app.hashing.store(false, Ordering::SeqCst);
                if total.moved + total.copied > 0 {
                    let _ = handle.emit("relinked", total);
                }
            }
        });
    if spawned.is_err() {
        app.hashing.store(false, Ordering::SeqCst);
    }
}

/// (Re)starts watching every online library root. Offline roots are skipped; they are watched
/// again after they come back (the monitor checks) or after the next scan or restart.
fn restart_watcher(handle: &tauri::AppHandle) {
    let app = handle.state::<App>();
    let roots: Vec<PathBuf> = app
        .library_folders()
        .into_iter()
        .map(PathBuf::from)
        .filter(|p| library::root_online(p))
        .collect();
    let Ok(mut slot) = app.watcher.lock() else {
        return;
    };
    *slot = None;
    if let Ok(mut watched) = app.watched_online.lock() {
        *watched = roots
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
    }
    if roots.is_empty() {
        return;
    }
    let h = handle.clone();
    match watch::LibraryWatcher::start(&roots, Duration::from_secs(2), move || {
        scan_now(&h, "", true)
    }) {
        Ok(w) => *slot = Some(w),
        Err(e) => eprintln!("could not watch library folders: {e}"),
    }
}

/// If a previously offline root is reachable again, watch it and scan.
fn check_roots(handle: &tauri::AppHandle) {
    let app = handle.state::<App>();
    let online: Vec<String> = app
        .library_folders()
        .into_iter()
        .filter(|p| library::root_online(Path::new(p)))
        .collect();
    let previous = app
        .watched_online
        .lock()
        .ok()
        .map(|w| w.clone())
        .unwrap_or_default();
    if online != previous {
        restart_watcher(handle);
        if online.len() > previous.len() {
            scan_now(handle, "", true);
        }
    }
}

/// Problem files from the last scans (skipped, partial tags, wrong extension, DRM).
#[tauri::command]
fn scan_problems(
    app: State<App>,
    offset: Option<i64>,
    limit: Option<i64>,
) -> Result<Vec<crate::db::ScanProblem>, String> {
    let offset = offset.unwrap_or(0).max(0);
    let limit = limit.unwrap_or(5000).clamp(1, 5000);
    app.db()?.scan_problems("", offset, limit)
}

/// How many problem files are stored.
#[tauri::command]
fn scan_problem_count(app: State<App>) -> Result<i64, String> {
    app.db()?.scan_problem_count("")
}

/// Writes the problem list to a text file the user chose. Refuses a music-file extension so a
/// library file cannot be overwritten.
#[tauri::command]
fn export_scan_problems(app: State<App>, path: String) -> Result<i64, String> {
    let dest = Path::new(&path);
    let blocked = dest.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        let e = e.to_ascii_lowercase();
        library::EXTENSIONS.contains(&e.as_str()) || matches!(e.as_str(), "au" | "ape" | "mp2")
    });
    if blocked {
        return Err("refusing to overwrite a music file".into());
    }
    let db = app.db()?;
    let text = db.scan_problems_text()?;
    let count = db.scan_problem_count("")?;
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(dest, text).map_err(|e| e.to_string())?;
    Ok(count)
}

/// Ingest presets, options, and live runtime capabilities. Read-only.
#[tauri::command]
fn ingest_capabilities(app: State<App>) -> Value {
    app.ingest_capabilities()
}

/// Dry-run an ingest profile: validate paths, count files, confirm the pass is read-only.
#[tauri::command]
fn ingest_plan(app: State<App>, options: Value) -> Result<Value, String> {
    app.ingest_plan(&options)
}

/// Start a background ingest / audit job.
#[tauri::command]
fn ingest_run(app: State<App>, options: Value) -> Result<Value, String> {
    app.ingest_start(&options)
}

/// Progress of the running or last ingest job.
#[tauri::command]
fn ingest_status(app: State<App>) -> ingest::IngestStatus {
    app.ingest_status()
}

/// Exact and audio-identical duplicate groups.
#[tauri::command]
fn ingest_duplicates(app: State<App>) -> Result<db::DuplicateReport, String> {
    app.ingest_duplicates()
}

/// Export scan problems or duplicates as CSV or JSON text.
#[tauri::command]
fn ingest_export(app: State<App>, report: String, format: String) -> Result<String, String> {
    app.ingest_export(&report, &format)
}

/// Preview an organize / rename / copy / quarantine plan. Does not write music files.
#[tauri::command]
fn ingest_organize_plan(
    app: State<App>,
    options: Value,
) -> Result<ingest::organize::OrganizePlan, String> {
    app.organize_plan(&options)
}

/// Saved organize plans, newest first.
#[tauri::command]
fn ingest_organize_plans(
    app: State<App>,
    limit: Option<i64>,
) -> Result<Vec<db::OrganizePlanRow>, String> {
    app.organize_plans(limit.unwrap_or(50))
}

/// One saved organize plan.
#[tauri::command]
fn ingest_organize_get(
    app: State<App>,
    plan_id: String,
) -> Result<ingest::organize::OrganizePlan, String> {
    app.organize_get(&plan_id)
}

/// Apply a confirmed organize plan.
#[tauri::command]
fn ingest_organize_apply(
    app: State<App>,
    plan_id: String,
    confirm: bool,
) -> Result<ingest::organize::ApplyResult, String> {
    app.organize_apply(&plan_id, confirm)
}

/// Undo an applied organize plan.
#[tauri::command]
fn ingest_organize_undo(
    app: State<App>,
    plan_id: String,
) -> Result<ingest::organize::UndoResult, String> {
    app.organize_undo(&plan_id)
}

/// Files currently in quarantine.
#[tauri::command]
fn ingest_quarantine_list(app: State<App>) -> Result<Vec<db::QuarantineRow>, String> {
    app.quarantine_list()
}

/// Restore one quarantined file. `confirm` must be true.
#[tauri::command]
fn ingest_quarantine_restore(
    app: State<App>,
    id: i64,
    confirm: bool,
) -> Result<db::QuarantineRow, String> {
    app.quarantine_restore(id, confirm)
}

#[tauri::command]
fn fingerprint_status(app: State<App>) -> fingerprint::FpStatus {
    app.fingerprint_status()
}

#[tauri::command]
fn fingerprint_run(app: State<App>, options: Value) -> Result<Value, String> {
    app.fingerprint_run(&options)
}

#[tauri::command]
fn fingerprint_cancel(app: State<App>) -> Value {
    app.fingerprint_cancel()
}

#[tauri::command]
fn fingerprint_results(app: State<App>) -> Result<Value, String> {
    app.fingerprint_results()
}

#[tauri::command]
fn fingerprint_lookup(app: State<App>, options: Value) -> Result<Value, String> {
    app.fingerprint_lookup(&options)
}

#[tauri::command]
fn fingerprint_review_list(app: State<App>) -> Result<Value, String> {
    app.fingerprint_review_list()
}

#[tauri::command]
fn fingerprint_review_accept(app: State<App>, options: Value) -> Result<Value, String> {
    app.fingerprint_review_accept(&options)
}

#[tauri::command]
fn fingerprint_review_reject(app: State<App>, options: Value) -> Result<Value, String> {
    app.fingerprint_review_reject(&options)
}

#[tauri::command]
fn fingerprint_plan(app: State<App>, options: Value) -> Result<Value, String> {
    app.fingerprint_plan(&options)
}

#[tauri::command]
fn fingerprint_apply(app: State<App>, options: Value) -> Result<Value, String> {
    app.fingerprint_apply(&options)
}

#[tauri::command]
fn fingerprint_undo(app: State<App>, options: Value) -> Result<Value, String> {
    app.fingerprint_undo(&options)
}

#[tauri::command]
fn fingerprint_art_plan(app: State<App>, options: Value) -> Result<Value, String> {
    app.fingerprint_art_plan(&options)
}

#[tauri::command]
fn fingerprint_art_apply(app: State<App>, options: Value) -> Result<Value, String> {
    app.fingerprint_art_apply(&options)
}

#[tauri::command]
fn fingerprint_quarantine_plan(app: State<App>, options: Value) -> Result<Value, String> {
    app.fingerprint_quarantine_plan(&options)
}

#[tauri::command]
fn acoustid_status(app: State<App>) -> Value {
    app.acoustid_status()
}

#[tauri::command]
fn acoustid_connect(
    app: State<App>,
    client_key: String,
    user_key: Option<String>,
) -> Result<Value, String> {
    app.acoustid_connect(&client_key, user_key.as_deref().unwrap_or(""))
}

#[tauri::command]
fn acoustid_disconnect(app: State<App>) -> Result<Value, String> {
    app.acoustid_disconnect()
}

/// Writes a report the user chose a path for. Refuses a music-file extension.
#[tauri::command]
fn export_text_file(path: String, text: String) -> Result<(), String> {
    let dest = Path::new(&path);
    let blocked = dest.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        let e = e.to_ascii_lowercase();
        library::EXTENSIONS.contains(&e.as_str()) || matches!(e.as_str(), "au" | "ape" | "mp2")
    });
    if blocked {
        return Err("refusing to overwrite a music file".into());
    }
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(dest, text).map_err(|e| e.to_string())
}

/// Scans the configured library folders on a background thread and then keeps watching the
/// ones that are online. If `folder` is given it is added to the list first (the old single-folder
/// command). Progress arrives as "scan-progress" events, then "scan-done" or "scan-error".
#[tauri::command]
fn start_scan(
    handle: tauri::AppHandle,
    app: State<App>,
    folder: Option<String>,
) -> Result<(), String> {
    if let Some(folder) = folder.filter(|f| !f.trim().is_empty()) {
        app.add_library_folder(&folder)?;
    }
    if app.library_folders().is_empty() {
        return Err("no library folder chosen".into());
    }
    std::thread::spawn(move || {
        restart_watcher(&handle);
        scan_now(&handle, "", false);
    });
    Ok(())
}

#[tauri::command]
fn library_roots(app: State<App>) -> Vec<LibraryRoot> {
    app.library_status()
}

#[tauri::command]
fn add_library_folder(
    handle: tauri::AppHandle,
    app: State<App>,
    folder: String,
) -> Result<Vec<LibraryRoot>, String> {
    let roots = app.add_library_folder(&folder)?;
    restart_watcher(&handle);
    Ok(roots)
}

#[tauri::command]
fn remove_library_folder(
    handle: tauri::AppHandle,
    app: State<App>,
    folder: String,
) -> Result<Vec<LibraryRoot>, String> {
    let roots = app.remove_library_folder(&folder)?;
    restart_watcher(&handle);
    Ok(roots)
}

#[tauri::command]
fn browser_values(
    app: State<App>,
    column: String,
    search: String,
    genres: Vec<String>,
    artists: Vec<String>,
    albums: Vec<String>,
) -> Result<Vec<String>, String> {
    app.db()?.browser_values(
        &column,
        &db::BrowserFilter {
            search,
            genres,
            artists,
            albums,
            ..db::BrowserFilter::default()
        },
    )
}

/// Number of tracks in a source (the library with a search, an album, or a playlist).
#[tauri::command]
fn source_count(app: State<App>, source: Source) -> Result<i64, String> {
    app.db()?.source_count(&source)
}

#[tauri::command]
fn source_page(
    app: State<App>,
    source: Source,
    offset: i64,
    limit: i64,
) -> Result<Vec<TrackRow>, String> {
    app.db()?.source_page(&source, offset, limit.clamp(1, 1000))
}

/// Plays a source from row "offset" to its end through the gapless engine.
#[tauri::command]
fn source_play(app: State<App>, source: Source, offset: i64) -> Result<(), String> {
    let paths = app.db()?.source_paths_from(&source, offset)?;
    let db = app.db()?;
    let paths = suno::resolve_paths(&db, &app.data_dir, &app.suno, paths)?;
    // A WMA as the first track with FFmpeg off: say so now (the UI offers to enable it) instead of
    // silently starting on the next track.
    if ffmpeg::active().is_none()
        && let Some(first) = paths.first().filter(|p| ffmpeg::prefers_ffmpeg(p))
    {
        return Err(ffmpeg::needs_ffmpeg_message(first));
    }
    app.note_user_skip();
    app.with_engine(|e| e.play(paths, 0.0))
}

/// What the Settings page shows about the optional FFmpeg decoder.
#[tauri::command]
fn ffmpeg_status(app: State<App>) -> ffmpeg::setup::Status {
    let settings = app.settings.lock().map(|s| s.clone()).unwrap_or_default();
    ffmpeg::setup::status(
        &settings,
        &app.data_dir,
        app.ffmpeg_installing.load(Ordering::SeqCst),
    )
}

/// Downloads, checks and unpacks FFmpeg on a background thread and then turns it on. Progress
/// arrives as "ffmpeg-progress" events (phase downloading, verifying, extracting, done or error).
#[tauri::command]
fn ffmpeg_install(handle: tauri::AppHandle, app: State<App>) -> Result<(), String> {
    if app.ffmpeg_installing.swap(true, Ordering::SeqCst) {
        return Err("FFmpeg is already being downloaded".into());
    }
    app.ffmpeg_cancel.store(false, Ordering::SeqCst);
    std::thread::spawn(move || {
        let app = handle.state::<App>();
        let report = |phase: &str, done: u64, total: u64, message: Option<String>| {
            let _ = handle.emit("ffmpeg-progress", serde_json::json!({ "phase": phase, "done": done, "total": total, "message": message }));
        };
        let result = ffmpeg::install::install(&app.data_dir, &app.ffmpeg_cancel, &|p| {
            report(p.phase, p.done, p.total, None)
        });
        let outcome = result.and_then(|_| {
            let mut s = app
                .settings
                .lock()
                .map_err(|_| "settings lock poisoned".to_string())?;
            s.ffmpeg_source = Some("managed".into());
            s.save(&app.data_dir)?;
            ffmpeg::setup::apply(&s, &app.data_dir);
            Ok(())
        });
        app.ffmpeg_installing.store(false, Ordering::SeqCst);
        match outcome {
            Ok(()) => report("done", 1, 1, None),
            Err(e) => report("error", 0, 0, Some(e)),
        }
    });
    Ok(())
}

#[tauri::command]
fn ffmpeg_cancel(app: State<App>) {
    app.ffmpeg_cancel.store(true, Ordering::SeqCst);
}

/// Turns the FFmpeg fallback off and deletes the downloaded copy. Playback stops first (a running
/// ffmpeg.exe cannot be deleted).
#[tauri::command]
fn ffmpeg_remove(app: State<App>) -> Result<(), String> {
    if app.ffmpeg_installing.load(Ordering::SeqCst) {
        return Err("wait for the download to finish or cancel it".into());
    }
    ffmpeg::set_active(None);
    if let Ok(slot) = app.player.lock()
        && let Some(engine) = slot.as_ref()
    {
        engine.stop();
    }
    ffmpeg::install::remove(&app.data_dir)?;
    let mut s = app.settings.lock().map_err(|_| "settings lock poisoned")?;
    if s.ffmpeg_source.as_deref() == Some("managed") {
        s.ffmpeg_source = None;
    }
    s.save(&app.data_dir)?;
    ffmpeg::setup::apply(&s, &app.data_dir);
    Ok(())
}

/// Chooses where FFmpeg comes from: None (off), "managed", "system" or "custom" with a path.
#[tauri::command]
fn ffmpeg_use(
    app: State<App>,
    source: Option<String>,
    custom_path: Option<String>,
) -> Result<(), String> {
    let mut s = app.settings.lock().map_err(|_| "settings lock poisoned")?;
    let chosen = ffmpeg::setup::choose(s.clone(), &app.data_dir, source, custom_path)?;
    chosen.save(&app.data_dir)?;
    ffmpeg::setup::apply(&chosen, &app.data_dir);
    *s = chosen;
    Ok(())
}

/// "Don't ask again" for the dialog that offers to enable FFmpeg.
#[tauri::command]
fn ffmpeg_dont_ask(app: State<App>, value: bool) -> Result<(), String> {
    let mut s = app.settings.lock().map_err(|_| "settings lock poisoned")?;
    s.ffmpeg_dont_ask = value;
    s.save(&app.data_dir)
}

#[tauri::command]
fn album_count(app: State<App>, search: String) -> Result<i64, String> {
    app.db()?.album_count(&search)
}

/// One page of albums. Sort: artist (default), album, year or recent.
#[tauri::command]
fn albums(
    app: State<App>,
    search: String,
    sort: String,
    offset: i64,
    limit: i64,
) -> Result<Vec<AlbumRow>, String> {
    app.db()?
        .albums(&search, &sort, offset, limit.clamp(1, 500))
}

/// A JPEG thumbnail of the album cover (empty when there is no art), made on first request and
/// cached in the app data folder.
#[tauri::command]
async fn album_thumb(
    app: State<'_, App>,
    album_artist: String,
    album: String,
) -> Result<tauri::ipc::Response, String> {
    let data_dir = app.data_dir.clone();
    let db = app.db()?;
    let sources = db.album_art_sources(&album_artist, &album)?;
    let online = db.applied_online_art_file(&album_artist, &album)?;
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        art::album_thumb(&data_dir, &sources, online.as_deref())
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok(tauri::ipc::Response::new(bytes.unwrap_or_default()))
}

/// A JPEG thumbnail of the cover of the album that the track at "path" belongs to (empty when
/// there is none). Local art wins; an applied online cover is used only when there is no local art.
#[tauri::command]
async fn track_thumb(app: State<'_, App>, path: String) -> Result<tauri::ipc::Response, String> {
    let data_dir = app.data_dir.clone();
    let db = app.db()?;
    let Some((album_artist, album)) = db.album_of_path(&path)? else {
        return Ok(tauri::ipc::Response::new(Vec::new()));
    };
    let sources = db.album_art_sources(&album_artist, &album)?;
    let online = db.applied_online_art_file(&album_artist, &album)?;
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        art::album_thumb(&data_dir, &sources, online.as_deref())
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok(tauri::ipc::Response::new(bytes.unwrap_or_default()))
}
#[derive(Serialize)]
struct CacheInfo {
    files: u64,
    bytes: u64,
}

#[tauri::command]
fn art_cache_info(app: State<App>) -> CacheInfo {
    let (files, bytes) = art::cache_info(&app.data_dir);
    CacheInfo { files, bytes }
}

#[tauri::command]
fn playlists(app: State<App>) -> Result<Vec<PlaylistInfo>, String> {
    app.db()?.list_playlists()
}

#[tauri::command]
fn playlist_folders(app: State<App>) -> Result<Vec<PlaylistFolder>, String> {
    app.db()?.list_playlist_folders()
}

#[tauri::command]
fn playlist_folder_create(
    app: State<App>,
    name: String,
    parent_id: Option<i64>,
) -> Result<i64, String> {
    app.db()?.create_playlist_folder(&name, parent_id)
}

#[tauri::command]
fn playlist_folder_rename(app: State<App>, id: i64, name: String) -> Result<(), String> {
    app.db()?.rename_playlist_folder(id, &name)
}

#[tauri::command]
fn playlist_folder_delete(app: State<App>, id: i64) -> Result<(), String> {
    app.db()?.delete_playlist_folder(id)
}

#[tauri::command]
fn playlist_folder_move(app: State<App>, id: i64, parent_id: Option<i64>) -> Result<(), String> {
    app.db()?.move_playlist_folder(id, parent_id)
}

#[tauri::command]
fn playlist_set_folder(app: State<App>, id: i64, folder_id: Option<i64>) -> Result<(), String> {
    app.db()?.set_playlist_folder(id, folder_id)
}

/// Creates a manual playlist, or a smart one when "rules" is given. Returns its id.
#[tauri::command]
fn playlist_create(
    app: State<App>,
    name: String,
    rules: Option<SmartRules>,
) -> Result<i64, String> {
    app.db()?.create_playlist(&name, rules.as_ref())
}

#[tauri::command]
fn playlist_rename(app: State<App>, id: i64, name: String) -> Result<(), String> {
    app.db()?.rename_playlist(id, &name)
}

#[tauri::command]
fn playlist_delete(app: State<App>, id: i64) -> Result<(), String> {
    app.db()?.delete_playlist(id)
}

#[tauri::command]
fn playlist_set_rules(app: State<App>, id: i64, rules: SmartRules) -> Result<(), String> {
    app.db()?.set_playlist_rules(id, &rules)
}

#[tauri::command]
fn playlist_add(app: State<App>, id: i64, paths: Vec<String>) -> Result<(), String> {
    app.db()?.playlist_add(id, &paths)
}

/// Adds every track of a source (an album, the current search) to a manual playlist.
#[tauri::command]
fn playlist_add_source(app: State<App>, id: i64, source: Source) -> Result<usize, String> {
    app.db()?.playlist_add_source(id, &source)
}

#[tauri::command]
fn playlist_remove(app: State<App>, id: i64, positions: Vec<i64>) -> Result<(), String> {
    app.db()?.playlist_remove(id, &positions)
}

#[tauri::command]
fn playlist_move(app: State<App>, id: i64, from: i64, to: i64) -> Result<(), String> {
    app.db()?.playlist_move(id, from, to)
}

/// Imports an M3U or M3U8 file as a new manual playlist. Returns matched and unmatched counts.
#[tauri::command]
fn playlist_import_m3u(
    app: State<App>,
    path: String,
) -> Result<crate::import::m3u::M3uImport, String> {
    crate::import::m3u::import_m3u(&app.db()?, Path::new(&path))
}

/// Preview of an Apple Library.xml import. Does not change the database.
#[tauri::command]
fn itunes_preview(
    app: State<App>,
    path: String,
) -> Result<crate::import::itunes::ItunesPreview, String> {
    crate::import::itunes::preview(&app.db()?, Path::new(&path))
}

/// Applies a previously previewed Library.xml import (ratings, counts, playlists). Database only.
#[tauri::command]
fn itunes_apply(
    app: State<App>,
    path: String,
) -> Result<crate::import::itunes::ItunesPreview, String> {
    crate::import::itunes::apply(&app.db()?, Path::new(&path))
}

/// Writes the playlist as an M3U8 file at "dest" (chosen by the user) and returns the final path.
/// Refuses to write inside the music library folder.
#[tauri::command]
fn playlist_export(app: State<App>, id: i64, dest: String) -> Result<String, String> {
    let roots: Vec<PathBuf> = app
        .library_folders()
        .into_iter()
        .map(PathBuf::from)
        .collect();
    let dest = db::export_destination_in(Path::new(&dest), &roots)?;
    let text = app.db()?.playlist_m3u8(id)?;
    std::fs::write(&dest, text).map_err(|e| format!("{}: {e}", dest.display()))?;
    Ok(dest.display().to_string())
}

#[tauri::command]
fn suno_status(app: State<App>) -> Result<serde_json::Value, String> {
    let db = app.db()?;
    Ok(suno::status_json(&app.data_dir, &db, &app.suno))
}

#[tauri::command]
fn suno_connect(
    app: State<App>,
    token: Option<String>,
    kind: Option<String>,
    oauth: Option<bool>,
    finish_oauth: Option<bool>,
) -> Result<serde_json::Value, String> {
    if oauth.unwrap_or(false) {
        let (url, _, _) = suno::auth::start_oauth(&app.data_dir)?;
        return Ok(serde_json::json!({ "authorizeUrl": url }));
    }
    if finish_oauth.unwrap_or(false) {
        suno::auth::finish_oauth(&app.data_dir)?;
    } else if let Some(token) = token {
        suno::connect_token(&app.data_dir, &token, kind.as_deref().unwrap_or(""))?;
    } else {
        return Err("paste a token or start Suno sign-in".into());
    }
    let db = app.db()?;
    Ok(suno::status_json(&app.data_dir, &db, &app.suno))
}

#[tauri::command]
fn suno_disconnect(app: State<App>) -> Result<(), String> {
    suno::disconnect(&app.data_dir)
}

#[tauri::command]
fn suno_sync(
    app: State<App>,
    include_liked: Option<bool>,
) -> Result<suno::sync::SyncStatus, String> {
    let liked = include_liked.unwrap_or_else(|| {
        app.settings
            .lock()
            .ok()
            .map(|s| s.suno_include_liked)
            .unwrap_or(false)
    });
    suno::run_sync(&app.data_dir, &app.suno, liked)
}

#[tauri::command]
fn suno_clip(app: State<App>, id: String) -> Result<serde_json::Value, String> {
    suno::clip_json(&app.db()?, &id)
}

#[tauri::command]
fn suno_lyrics(app: State<App>, id: String) -> Result<serde_json::Value, String> {
    let db = app.db()?;
    let client = suno::client_for(&app.data_dir, &app.suno)?;
    suno::lyrics_json(&db, &client, &id)
}

#[tauri::command]
fn suno_download_plan(
    app: State<App>,
    request: suno::download::DownloadRequest,
) -> Result<suno::download::DownloadPlan, String> {
    suno::download::plan(&app.db()?, &request)
}

#[tauri::command]
fn suno_download_apply(
    app: State<App>,
    plan_id: String,
    confirm: bool,
    confirm_credit: Option<bool>,
) -> Result<suno::download::DownloadPlan, String> {
    let artist = app
        .settings
        .lock()
        .ok()
        .and_then(|s| s.suno_artist_name.clone());
    let client = suno::client_for(&app.data_dir, &app.suno)?;
    let mut db = app.db()?;
    suno::download::apply(
        &mut db,
        &client,
        &plan_id,
        confirm,
        confirm_credit.unwrap_or(false),
        artist.as_deref(),
    )
}

#[tauri::command]
fn suno_download_undo(app: State<App>, plan_id: String) -> Result<(), String> {
    suno::download::undo(&mut app.db()?, &plan_id)
}

#[tauri::command]
fn suno_hide(app: State<App>, path: String, hidden: bool) -> Result<(), String> {
    app.db()?.set_hidden_path(&path, hidden)
}

#[tauri::command]
fn set_hidden(app: State<App>, path: String, hidden: bool) -> Result<(), String> {
    app.db()?.set_hidden_path(&path, hidden)
}

#[tauri::command]
fn suno_settings(
    app: State<App>,
    interval_min: Option<u32>,
    include_liked: Option<bool>,
    download_folder: Option<String>,
    download_format: Option<String>,
    auto_hide_one_star: Option<bool>,
    artist_name: Option<String>,
) -> Result<Settings, String> {
    let mut s = app.settings.lock().map_err(|e| e.to_string())?;
    if let Some(v) = interval_min {
        s.suno_sync_interval_min = v;
    }
    if let Some(v) = include_liked {
        s.suno_include_liked = v;
    }
    if let Some(v) = download_folder {
        s.suno_download_folder = if v.is_empty() { None } else { Some(v) };
    }
    if let Some(v) = download_format {
        s.suno_download_format = if v == "wav" {
            "wav".into()
        } else {
            "mp3".into()
        };
    }
    if let Some(v) = auto_hide_one_star {
        s.auto_hide_one_star = v;
        if v {
            let _ = app.db()?.hide_one_star();
        }
    }
    if let Some(v) = artist_name {
        s.suno_artist_name = if v.is_empty() { None } else { Some(v) };
    }
    s.save(&app.data_dir)?;
    Ok(s.clone())
}

/// Builds a tag/cover edit plan (preview only; music files are not written).
#[tauri::command]
fn tags_plan(app: State<App>, request: tags::PlanRequest) -> Result<tags::TagEditPlan, String> {
    tags::plan(&app.db()?, &request)
}

/// Writes a previously previewed tag plan. `confirm` must be true.
#[tauri::command]
fn tags_apply(
    app: State<App>,
    plan_id: String,
    confirm: bool,
) -> Result<tags::ApplyResult, String> {
    tags::apply(&mut app.db()?, &plan_id, confirm)
}

/// Restores tags and covers from a batch. Empty `batch_id` undoes the latest applied batch.
#[tauri::command]
fn tags_undo(app: State<App>, batch_id: Option<String>) -> Result<tags::UndoResult, String> {
    tags::undo(&mut app.db()?, batch_id.as_deref())
}

/// Recent tag-edit batches, newest first.
#[tauri::command]
fn tags_history(app: State<App>, limit: Option<i64>) -> Result<Vec<db::TagBatchRow>, String> {
    tags::history(&app.db()?, limit.unwrap_or(50))
}

/// Sets a track's rating, 0-100 (20 per star, 10 per half star); None clears it.
/// Stored in the database only; the file's tags are never changed.
#[tauri::command]
fn set_rating(app: State<App>, path: String, rating: Option<i64>) -> Result<(), String> {
    let db = app.db()?;
    db.set_rating(&path, rating)?;
    let auto = app
        .settings
        .lock()
        .ok()
        .map(|s| s.auto_hide_one_star)
        .unwrap_or(false);
    if auto && rating == Some(20) {
        db.set_hidden_path(&path, true)?;
    }
    Ok(())
}

#[tauri::command]
fn set_favorite(app: State<App>, path: String, favorite: bool) -> Result<(), String> {
    app.db()?.set_favorite(&path, favorite)
}

/// Sets custom field "slot" (1 to 4); None or empty clears it.
#[tauri::command]
fn set_custom(
    app: State<App>,
    path: String,
    slot: u8,
    value: Option<String>,
) -> Result<(), String> {
    app.db()?.set_custom(&path, slot, value.as_deref())
}

#[tauri::command]
fn pause(app: State<App>) -> Result<(), String> {
    app.with_engine(|e| e.pause())
}

#[tauri::command]
fn resume(app: State<App>) -> Result<(), String> {
    app.with_engine(|e| e.resume())
}

#[tauri::command]
fn next(app: State<App>) -> Result<(), String> {
    app.note_user_skip();
    app.with_engine(|e| e.next())
}

#[tauri::command]
fn stop(app: State<App>) -> Result<(), String> {
    app.with_engine(|e| e.stop())
}

#[tauri::command]
fn seek(app: State<App>, secs: f64) -> Result<(), String> {
    app.with_engine(|e| e.seek(secs))
}

#[tauri::command]
fn set_volume(app: State<App>, volume: f32) -> Result<(), String> {
    app.with_engine(|e| e.set_volume(volume))
}

/// Playback state plus the current track's title, artist and rating, for the toolbar.
/// Never opens the audio device.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NowPlaying {
    #[serde(flatten)]
    status: Status,
    title: Option<String>,
    artist: Option<String>,
    rating: Option<i64>,
}

#[tauri::command]
fn status(app: State<App>) -> NowPlaying {
    let status = app.status();
    let track = status.path.as_deref().and_then(|path| {
        app.db()
            .ok()
            .and_then(|db| db.track_by_path(path).ok().flatten())
    });
    NowPlaying {
        title: track.as_ref().and_then(|t| t.title.clone()),
        artist: track.as_ref().and_then(|t| t.artist.clone()),
        rating: track.as_ref().and_then(|t| t.rating),
        status,
    }
}

#[tauri::command]
fn previous(app: State<App>) -> Result<(), String> {
    app.previous()
}

#[tauri::command]
fn set_shuffle(app: State<App>, on: bool) -> Result<(), String> {
    app.set_shuffle(on)
}

#[tauri::command]
fn set_repeat(app: State<App>, mode: String) -> Result<(), String> {
    app.set_repeat(Repeat::parse(&mode)?)
}

#[tauri::command]
fn set_replaygain(app: State<App>, mode: String, preamp: Option<f32>) -> Result<(), String> {
    let current = app.replaygain.lock().map(|c| c.preamp_db).unwrap_or(0.0);
    app.set_replaygain(ReplayGainMode::parse(&mode)?, preamp.unwrap_or(current))
}

/// Queue in play order, with library metadata when the file is indexed.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct QueueItem {
    position: usize,
    path: String,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    duration_ms: Option<i64>,
}

#[tauri::command]
fn queue_list(app: State<App>) -> Result<Vec<QueueItem>, String> {
    let paths = app.queue_paths();
    let db = app.db()?;
    let rows = db.tracks_by_paths(&paths)?;
    Ok(paths
        .into_iter()
        .zip(rows)
        .enumerate()
        .map(|(position, (path, row))| QueueItem {
            position,
            title: row.as_ref().and_then(|t| t.title.clone()),
            artist: row.as_ref().and_then(|t| t.artist.clone()),
            album: row.as_ref().and_then(|t| t.album.clone()),
            duration_ms: row.as_ref().and_then(|t| t.duration_ms),
            path,
        })
        .collect())
}

fn paths_from_list(paths: Vec<String>) -> Vec<PathBuf> {
    paths.into_iter().map(PathBuf::from).collect()
}

#[tauri::command]
fn queue_add(app: State<App>, paths: Vec<String>) -> Result<(), String> {
    let list = paths_from_list(paths);
    if list.is_empty() {
        return Ok(());
    }
    if app.status().state == "stopped" {
        app.note_user_skip();
        app.with_engine(|e| e.play(list, 0.0))
    } else {
        app.with_engine(|e| e.enqueue(list))
    }
}

#[tauri::command]
fn queue_play_next(app: State<App>, paths: Vec<String>) -> Result<(), String> {
    let list = paths_from_list(paths);
    if list.is_empty() {
        return Ok(());
    }
    if app.status().state == "stopped" {
        app.note_user_skip();
        app.with_engine(|e| e.play(list, 0.0))
    } else {
        app.with_engine(|e| e.play_next(list))
    }
}

#[tauri::command]
fn queue_remove(app: State<App>, position: usize) -> Result<(), String> {
    app.with_engine(|e| e.remove_at(position))
}

#[tauri::command]
fn queue_move(app: State<App>, from: usize, to: usize) -> Result<(), String> {
    app.with_engine(|e| e.move_item(from, to))
}

#[tauri::command]
fn queue_clear(app: State<App>) -> Result<(), String> {
    if app.status().state == "stopped" {
        return Ok(());
    }
    app.with_engine(|e| e.clear_upcoming())
}

#[tauri::command]
fn queue_jump(app: State<App>, position: usize) -> Result<(), String> {
    app.note_user_skip();
    app.with_engine(|e| e.jump(position))
}

fn monitor_rects(win: &tauri::WebviewWindow) -> Vec<session::MonitorRect> {
    win.available_monitors()
        .unwrap_or_default()
        .into_iter()
        .map(|m| {
            let pos = m.position();
            let size = m.size();
            session::MonitorRect {
                x: pos.x,
                y: pos.y,
                width: size.width,
                height: size.height,
            }
        })
        .collect()
}

fn restore_window(handle: &tauri::AppHandle) {
    let app = handle.state::<App>();
    if !app.restore_enabled() {
        return;
    }
    let Some(win) = handle.get_webview_window("main") else {
        return;
    };
    let saved = app
        .session
        .lock()
        .map(|s| s.window.clone())
        .unwrap_or_default();
    let geom = session::clamp_window(saved, &monitor_rects(&win));
    let _ = win.set_size(PhysicalSize::new(geom.width, geom.height));
    let _ = win.set_position(PhysicalPosition::new(geom.x, geom.y));
    if geom.maximized {
        let _ = win.maximize();
    }
}

fn capture_window(handle: &tauri::AppHandle) {
    let Some(win) = handle.get_webview_window("main") else {
        return;
    };
    let Ok(size) = win.outer_size() else {
        return;
    };
    // Mini-player is smaller than the main window minimum; keep the last main geometry.
    if size.width < session::MIN_WIDTH || size.height < session::MIN_HEIGHT {
        let app = handle.state::<App>();
        let _ = app.save_session();
        return;
    }
    let Ok(pos) = win.outer_position() else {
        return;
    };
    let geom = WindowGeom {
        width: size.width,
        height: size.height,
        x: pos.x,
        y: pos.y,
        maximized: win.is_maximized().unwrap_or(false),
    };
    let app = handle.state::<App>();
    let _ = app.save_window_geom(geom);
}

/// Builds and runs the Tauri application.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // TUNECRAFT_DATA_DIR keeps tests and portable setups away from the real library data.
            let data_dir = match std::env::var_os("TUNECRAFT_DATA_DIR") {
                Some(d) => PathBuf::from(d),
                None => app.path().app_data_dir()?,
            };
            std::fs::create_dir_all(&data_dir)?;
            app.manage(App::new(data_dir));
            {
                let app = app.state::<App>();
                if let Ok(s) = app.settings.lock() {
                    ffmpeg::setup::apply(&s, &app.data_dir);
                }
            }
            restore_window(app.handle());
            {
                let handle = app.handle().clone();
                if let Some(win) = handle.get_webview_window("main") {
                    let h = handle.clone();
                    win.on_window_event(move |event| {
                        if matches!(
                            event,
                            WindowEvent::Moved(_)
                                | WindowEvent::Resized(_)
                                | WindowEvent::CloseRequested { .. }
                                | WindowEvent::Destroyed
                        ) {
                            capture_window(&h);
                        }
                    });
                }
            }
            {
                let app = app.state::<App>();
                if let Err(e) = app.restore_playback() {
                    eprintln!("session playback was not restored: {e}");
                }
            }
            {
                let handle = app.handle().clone();
                let hwnd = app
                    .get_webview_window("main")
                    .as_ref()
                    .and_then(media::window_hwnd);
                let data_dir = handle.state::<App>().data_dir.clone();
                let session = media::Session::start(handle.clone(), &data_dir, hwnd);
                if let Ok(mut slot) = handle.state::<App>().media.lock() {
                    *slot = session;
                }
            }
            let handle = app.handle().clone();
            api_apply(&handle);
            media_server_apply(&handle.state::<App>());
            restart_watcher(&handle);
            start_hash_pass(&handle);
            // Monitor: counts plays and skips, and notices when the output device disappears.
            std::thread::Builder::new()
                .name("tunecraft-monitor".into())
                .spawn(move || {
                    let mut rounds = 0u32;
                    loop {
                        std::thread::sleep(Duration::from_millis(250));
                        let app = handle.state::<App>();
                        app.tick();
                        rounds = rounds.wrapping_add(1);
                        if rounds.is_multiple_of(8) {
                            app.check_device();
                            check_roots(&handle);
                            let _ = app.save_session();
                        }
                    }
                })?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            audio_devices,
            get_settings,
            set_theme,
            set_restore_session,
            get_session,
            save_ui_session,
            save_window_geom,
            app_info,
            ffmpeg_status,
            ffmpeg_install,
            ffmpeg_cancel,
            ffmpeg_remove,
            ffmpeg_use,
            ffmpeg_dont_ask,
            orphan_count,
            purge_orphans,
            relink_log,
            set_audio_device,
            start_scan,
            library_roots,
            add_library_folder,
            remove_library_folder,
            browser_values,
            playlist_import_m3u,
            itunes_preview,
            itunes_apply,
            scan_problems,
            scan_problem_count,
            export_scan_problems,
            ingest_capabilities,
            ingest_plan,
            ingest_run,
            ingest_status,
            ingest_duplicates,
            ingest_export,
            ingest_organize_plan,
            ingest_organize_plans,
            ingest_organize_get,
            ingest_organize_apply,
            ingest_organize_undo,
            ingest_quarantine_list,
            ingest_quarantine_restore,
            fingerprint_status,
            fingerprint_run,
            fingerprint_cancel,
            fingerprint_results,
            fingerprint_lookup,
            fingerprint_review_list,
            fingerprint_review_accept,
            fingerprint_review_reject,
            fingerprint_plan,
            fingerprint_apply,
            fingerprint_undo,
            fingerprint_art_plan,
            fingerprint_art_apply,
            fingerprint_quarantine_plan,
            acoustid_status,
            acoustid_connect,
            acoustid_disconnect,
            export_text_file,
            source_count,
            source_page,
            source_play,
            album_count,
            albums,
            album_thumb,
            track_thumb,
            art_cache_info,
            playlists,
            playlist_folders,
            playlist_folder_create,
            playlist_folder_rename,
            playlist_folder_delete,
            playlist_folder_move,
            playlist_set_folder,
            playlist_create,
            playlist_rename,
            playlist_delete,
            playlist_set_rules,
            playlist_add,
            playlist_add_source,
            playlist_remove,
            playlist_move,
            playlist_export,
            set_rating,
            set_favorite,
            set_custom,
            tags_plan,
            tags_apply,
            tags_undo,
            tags_history,
            coverart::set_online_art,
            coverart::cover_album_info,
            coverart::cover_search,
            coverart::cover_preview,
            coverart::cover_apply,
            coverart::cover_accept,
            coverart::cover_reject,
            coverart::cover_review_list,
            coverart::cover_review_image,
            coverart::cover_job_status,
            coverart::cover_job_start,
            coverart::cover_job_cancel,
            pause,
            resume,
            previous,
            next,
            stop,
            set_shuffle,
            set_repeat,
            set_replaygain,
            queue_list,
            queue_add,
            queue_play_next,
            queue_remove,
            queue_move,
            queue_clear,
            queue_jump,
            seek,
            set_volume,
            status,
            api_info,
            api_set,
            api_reset_token,
            media_server_info,
            media_server_set,
            media_server_user_set,
            media_server_user_remove,
            suno_status,
            suno_connect,
            suno_disconnect,
            suno_sync,
            suno_clip,
            suno_lyrics,
            suno_download_plan,
            suno_download_apply,
            suno_download_undo,
            suno_hide,
            suno_settings,
            set_hidden
        ])
        .run(tauri::generate_context!())
        .expect("error while running TuneCraft");
}
