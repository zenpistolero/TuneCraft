//! TuneCraft core library.
//!
//! The Tauri shell in [`run`] wires the Rust core to the UI. Modules:
//! - [`audio`]: gapless playback engine and output devices
//! - [`library`]: folder scanning and importing (stub)
//! - [`tags`]: tag and cover-art reading/writing with plan + undo (stub)
//! - [`db`]: SQLite storage and search (stub)

pub mod audio;
pub mod db;
pub mod library;
pub mod tags;

use std::path::PathBuf;
use std::sync::Mutex;

use audio::{Engine, Status};

/// The playback engine, opened on first use so the app starts even without a sound card.
#[derive(Default)]
struct Player(Mutex<Option<Engine>>);

impl Player {
    fn with<R>(&self, f: impl FnOnce(&Engine) -> R) -> Result<R, String> {
        let mut slot = self
            .0
            .lock()
            .map_err(|_| "player lock poisoned".to_string())?;
        if slot.is_none() {
            *slot = Some(Engine::new()?);
        }
        Ok(f(slot.as_ref().expect("engine was just created")))
    }
}

/// Lists audio output devices so the UI (and humans) can confirm the audio stack works.
#[tauri::command]
fn audio_devices() -> Result<Vec<audio::AudioDevice>, String> {
    audio::list_output_devices()
}

/// Replaces the queue with these files and starts playing from the first one.
#[tauri::command]
fn play_files(player: tauri::State<Player>, paths: Vec<String>) -> Result<(), String> {
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    player.with(|e| e.play(paths, 0.0))
}

#[tauri::command]
fn pause(player: tauri::State<Player>) -> Result<(), String> {
    player.with(|e| e.pause())
}

#[tauri::command]
fn resume(player: tauri::State<Player>) -> Result<(), String> {
    player.with(|e| e.resume())
}

#[tauri::command]
fn next(player: tauri::State<Player>) -> Result<(), String> {
    player.with(|e| e.next())
}

#[tauri::command]
fn stop(player: tauri::State<Player>) -> Result<(), String> {
    player.with(|e| e.stop())
}

#[tauri::command]
fn seek(player: tauri::State<Player>, secs: f64) -> Result<(), String> {
    player.with(|e| e.seek(secs))
}

#[tauri::command]
fn set_volume(player: tauri::State<Player>, volume: f32) -> Result<(), String> {
    player.with(|e| e.set_volume(volume))
}

/// Current playback state for the UI to poll. Never opens the audio device.
#[tauri::command]
fn status(player: tauri::State<Player>) -> Status {
    let slot = player.0.lock().ok();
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
        .manage(Player::default())
        .invoke_handler(tauri::generate_handler![
            audio_devices,
            play_files,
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
