//! OS media controls: SMTC on Windows, Now Playing on macOS, MPRIS on Linux.
//!
//! TuneCraft publishes now-playing metadata and answers hardware / OS media keys. When no
//! session, D-Bus, or window handle is available (headless CI, tests), every call is a no-op
//! and never panics.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
};
use tauri::{AppHandle, Manager};

use crate::App;

/// Live OS media session, or a stub when the platform refused to create one.
pub(crate) struct Session {
    controls: Mutex<Option<MediaControls>>,
    art_path: PathBuf,
    last_path: Mutex<Option<String>>,
}

impl Session {
    /// Tries to attach to the OS media session. Failure is silent: playback still works.
    pub(crate) fn start(
        handle: AppHandle,
        data_dir: &Path,
        hwnd: Option<*mut std::ffi::c_void>,
    ) -> Self {
        let art_path = data_dir.join("nowplaying.jpg");
        let controls = create_controls(hwnd).and_then(|mut c| {
            let h = handle.clone();
            c.attach(move |event| dispatch(&h, event)).ok()?;
            Some(c)
        });
        Self {
            controls: Mutex::new(controls),
            art_path,
            last_path: Mutex::new(None),
        }
    }

    /// A session that does nothing (tests, missing window, missing D-Bus).
    pub(crate) fn noop() -> Self {
        Self {
            controls: Mutex::new(None),
            art_path: PathBuf::new(),
            last_path: Mutex::new(None),
        }
    }

    /// Publishes the current playback state. Safe to call when inactive.
    pub(crate) fn publish(&self, app: &App) {
        let Ok(mut slot) = self.controls.lock() else {
            return;
        };
        let Some(controls) = slot.as_mut() else {
            return;
        };
        let status = app.status();
        let progress = Some(MediaPosition(Duration::from_secs_f64(
            status.position_secs.max(0.0),
        )));
        let playback = match status.state {
            "playing" => MediaPlayback::Playing { progress },
            "paused" => MediaPlayback::Paused { progress },
            _ => MediaPlayback::Stopped,
        };
        let _ = controls.set_playback(playback);

        let path = status.path.clone();
        let path_changed = self
            .last_path
            .lock()
            .ok()
            .is_none_or(|p| p.as_deref() != path.as_deref());
        if path_changed {
            if let Ok(mut last) = self.last_path.lock() {
                *last = path.clone();
            }
            let (title, artist, album, duration) = metadata_for(app, path.as_deref(), &status);
            let cover = path
                .as_deref()
                .and_then(|p| write_cover(app, p, &self.art_path));
            let cover_url = cover.as_ref().map(|p| file_url(p));
            let meta = MediaMetadata {
                title: title.as_deref(),
                artist: artist.as_deref(),
                album: album.as_deref(),
                cover_url: cover_url.as_deref(),
                duration: duration.map(Duration::from_secs_f64),
            };
            let _ = controls.set_metadata(meta);
        }
    }
}

fn create_controls(hwnd: Option<*mut std::ffi::c_void>) -> Option<MediaControls> {
    #[cfg(target_os = "windows")]
    {
        let hwnd = hwnd?;
        MediaControls::new(PlatformConfig {
            dbus_name: "tunecraft",
            display_name: "TuneCraft",
            hwnd: Some(hwnd),
        })
        .ok()
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        MediaControls::new(PlatformConfig {
            dbus_name: "tunecraft",
            display_name: "TuneCraft",
            hwnd: None,
        })
        .ok()
    }
}

fn dispatch(handle: &AppHandle, event: MediaControlEvent) {
    let app = handle.state::<App>();
    match event {
        MediaControlEvent::Play => {
            let _ = app.with_engine(|e| e.resume());
        }
        MediaControlEvent::Pause => {
            if let Ok(slot) = app.player.lock()
                && let Some(engine) = slot.as_ref()
            {
                engine.pause();
            }
        }
        MediaControlEvent::Toggle => {
            let status = app.status();
            if status.state == "playing" {
                if let Ok(slot) = app.player.lock()
                    && let Some(engine) = slot.as_ref()
                {
                    engine.pause();
                }
            } else if status.state == "paused" {
                let _ = app.with_engine(|e| e.resume());
            }
        }
        MediaControlEvent::Next => {
            app.note_user_skip();
            if let Ok(slot) = app.player.lock()
                && let Some(engine) = slot.as_ref()
            {
                engine.next();
            }
        }
        MediaControlEvent::Previous => {
            let _ = app.previous();
        }
        MediaControlEvent::Stop => {
            if let Ok(slot) = app.player.lock()
                && let Some(engine) = slot.as_ref()
            {
                engine.stop();
            }
        }
        MediaControlEvent::SetPosition(MediaPosition(pos)) => {
            if let Ok(slot) = app.player.lock()
                && let Some(engine) = slot.as_ref()
            {
                engine.seek(pos.as_secs_f64());
            }
        }
        MediaControlEvent::SeekBy(dir, amount) => {
            let status = app.status();
            let delta = match dir {
                souvlaki::SeekDirection::Forward => amount.as_secs_f64(),
                souvlaki::SeekDirection::Backward => -amount.as_secs_f64(),
            };
            if let Ok(slot) = app.player.lock()
                && let Some(engine) = slot.as_ref()
            {
                engine.seek((status.position_secs + delta).max(0.0));
            }
        }
        MediaControlEvent::SetVolume(v) => {
            if let Ok(slot) = app.player.lock()
                && let Some(engine) = slot.as_ref()
            {
                engine.set_volume(v as f32);
            }
        }
        _ => {}
    }
}

fn metadata_for(
    app: &App,
    path: Option<&str>,
    status: &crate::audio::Status,
) -> (Option<String>, Option<String>, Option<String>, Option<f64>) {
    let track = path.and_then(|p| {
        app.db()
            .ok()
            .and_then(|db| db.track_by_path(p).ok().flatten())
    });
    let title = track
        .as_ref()
        .and_then(|t| t.title.clone())
        .or_else(|| path.map(|p| p.rsplit(['/', '\\']).next().unwrap_or(p).to_string()));
    let artist = track.as_ref().and_then(|t| t.artist.clone());
    let album = track.as_ref().and_then(|t| t.album.clone());
    (title, artist, album, status.duration_secs)
}

fn write_cover(app: &App, path: &str, dest: &Path) -> Option<PathBuf> {
    let db = app.db().ok()?;
    let (album_artist, album) = db.album_of_path(path).ok().flatten()?;
    let sources = db.album_art_sources(&album_artist, &album).ok()?;
    let online = db
        .applied_online_art_file(&album_artist, &album)
        .ok()
        .flatten();
    let bytes = crate::art::album_thumb(&app.data_dir, &sources, online.as_deref())?;
    std::fs::write(dest, bytes).ok()?;
    Some(dest.to_path_buf())
}

fn file_url(path: &Path) -> String {
    let s = path.display().to_string().replace('\\', "/");
    if s.starts_with('/') {
        format!("file://{s}")
    } else {
        format!("file:///{s}")
    }
}

/// Windows HWND from a Tauri window, or None on other platforms / when unavailable.
pub(crate) fn window_hwnd(window: &tauri::WebviewWindow) -> Option<*mut std::ffi::c_void> {
    #[cfg(target_os = "windows")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let handle = window.window_handle().ok()?;
        match handle.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get() as *mut std::ffi::c_void),
            _ => None,
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_session_is_a_noop() {
        let s = Session::noop();
        assert!(s.controls.lock().unwrap().is_none());
        // Creating controls without a window / bus must not panic. A real session may
        // succeed on a developer machine with D-Bus; either outcome is fine.
        let created = create_controls(None);
        let _ = created;
    }
}
