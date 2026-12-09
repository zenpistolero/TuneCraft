//! TuneCraft core library.
//!
//! The Tauri shell in [`run`] wires the Rust core to the UI. Modules:
//! - [`audio`]: playback engine and output devices
//! - [`library`]: folder scanning and importing (stub)
//! - [`tags`]: tag and cover-art reading/writing with plan + undo (stub)
//! - [`db`]: SQLite storage and search (stub)

pub mod audio;
pub mod db;
pub mod library;
pub mod tags;

/// Lists audio output devices so the UI (and humans) can confirm the audio stack works.
#[tauri::command]
fn audio_devices() -> Result<Vec<audio::AudioDevice>, String> {
    audio::list_output_devices()
}

/// Builds and runs the Tauri application.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![audio_devices])
        .run(tauri::generate_context!())
        .expect("error while running TuneCraft");
}
