//! TuneCraft core library.
//!
//! The Tauri shell in [`run`] wires the Rust core to the UI. Modules:
//! - [`audio`]: gapless playback engine and output devices
//! - [`library`]: folder scanning (lofty tags, incremental, parallel)
//! - [`db`]: SQLite track index with full-text search and migrations
//! - [`settings`]: small JSON settings in the app data directory
//! - [`tags`]: tag and cover-art writing with plan + undo (stub)

pub mod audio;
pub mod db;
pub mod library;
pub mod settings;
pub mod tags;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{Emitter, Manager, State};

use audio::{Engine, Status};
use db::{Db, SortKey, TrackRow};
use settings::Settings;

/// Everything the commands share.
struct App {
    data_dir: PathBuf,
    settings: Mutex<Settings>,
    /// The playback engine, opened on first use so the app starts even without a sound card.
    player: Mutex<Option<Engine>>,
    scanning: AtomicBool,
}

impl App {
    fn with_engine<R>(&self, f: impl FnOnce(&Engine) -> R) -> Result<R, String> {
        let mut slot = self
            .player
            .lock()
            .map_err(|_| "player lock poisoned".to_string())?;
        if slot.is_none() {
            let device = self
                .settings
                .lock()
                .map_err(|_| "settings lock poisoned")?
                .audio_device
                .clone();
            *slot = Some(Engine::open(device.as_deref())?);
        }
        Ok(f(slot.as_ref().expect("engine was just created")))
    }

    fn db(&self) -> Result<Db, String> {
        Db::open(&self.data_dir.join("library.db"))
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

/// Chooses the output device by name (`None` = system default), saves the choice and reopens
/// the engine on it. Playback stops.
#[tauri::command]
fn set_audio_device(app: State<App>, name: Option<String>) -> Result<(), String> {
    if let Some(n) = &name
        && !audio::list_output_devices()?.iter().any(|d| &d.name == n)
    {
        return Err(format!("audio output device not found: {n}"));
    }
    let mut settings = app.settings.lock().map_err(|_| "settings lock poisoned")?;
    settings.audio_device = name;
    settings.save(&app.data_dir)?;
    *app.player.lock().map_err(|_| "player lock poisoned")? = None; // drops the old engine
    Ok(())
}

/// Scans a music folder on a background thread. Progress arrives as `scan-progress` events, then
/// `scan-done` (with a summary) or `scan-error`.
#[tauri::command]
fn start_scan(handle: tauri::AppHandle, app: State<App>, folder: String) -> Result<(), String> {
    if app.scanning.swap(true, Ordering::SeqCst) {
        return Err("a scan is already running".into());
    }
    {
        let mut settings = app.settings.lock().map_err(|_| "settings lock poisoned")?;
        settings.library_folder = Some(folder.clone());
        settings.save(&app.data_dir)?;
    }
    std::thread::spawn(move || {
        let app = handle.state::<App>();
        let result = app.db().and_then(|mut db| {
            library::scan(&mut db, Path::new(&folder), &|p| {
                let _ = handle.emit("scan-progress", p);
            })
        });
        app.scanning.store(false, Ordering::SeqCst);
        let _ = match result {
            Ok(summary) => handle.emit("scan-done", summary),
            Err(e) => handle.emit("scan-error", e),
        };
    });
    Ok(())
}

#[tauri::command]
fn track_count(app: State<App>, search: String) -> Result<i64, String> {
    app.db()?.count(&search)
}

#[tauri::command]
fn track_page(
    app: State<App>,
    search: String,
    sorts: Vec<SortKey>,
    offset: i64,
    limit: i64,
) -> Result<Vec<TrackRow>, String> {
    app.db()?
        .page(&search, &sorts, offset, limit.clamp(1, 1000))
}

/// Plays the songs table from row `offset` to the end through the gapless engine.
#[tauri::command]
fn play_from(
    app: State<App>,
    search: String,
    sorts: Vec<SortKey>,
    offset: i64,
) -> Result<(), String> {
    let paths = app.db()?.paths_from(&search, &sorts, offset)?;
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    app.with_engine(|e| e.play(paths, 0.0))
}

/// Sets a track's rating, 0-100 (20 per star, 10 per half star); `None` clears it.
/// Stored in the database only; the file's tags are never changed.
#[tauri::command]
fn set_rating(app: State<App>, path: String, rating: Option<i64>) -> Result<(), String> {
    app.db()?.set_rating(&path, rating)
}

#[tauri::command]
fn set_favorite(app: State<App>, path: String, favorite: bool) -> Result<(), String> {
    app.db()?.set_favorite(&path, favorite)
}

/// Sets custom field `slot` (1 to 4); `None` or empty clears it.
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

/// Current playback state for the UI to poll. Never opens the audio device.
#[tauri::command]
fn status(app: State<App>) -> Status {
    let slot = app.player.lock().ok();
    match slot.as_deref().and_then(|s| s.as_ref()) {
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
        },
    }
}

/// Builds and runs the Tauri application.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            app.manage(App {
                settings: Mutex::new(Settings::load(&data_dir)),
                data_dir,
                player: Mutex::new(None),
                scanning: AtomicBool::new(false),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            audio_devices,
            get_settings,
            set_audio_device,
            start_scan,
            track_count,
            track_page,
            play_from,
            set_rating,
            set_favorite,
            set_custom,
            pause,
            resume,
            next,
            stop,
            seek,
            set_volume,
            status
        ])
        .run(tauri::generate_context!())
        .expect("error while running TuneCraft");
}
