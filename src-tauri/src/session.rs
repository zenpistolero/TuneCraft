//! Session restore: window geometry, the last library view, and the paused play queue.
//!
//! Saved as `session.json` in the app data directory. Playback is restored paused so a relaunch
//! never starts audio on its own. Window positions that fall off every connected monitor (a
//! disconnected display, or a headless test with no monitors) are clamped back onto a visible
//! screen, or left at a safe default size when no monitor list is available.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::db::SortKey;

/// Smallest main-window size (matches the Tauri config).
pub const MIN_WIDTH: u32 = 640;
pub const MIN_HEIGHT: u32 = 420;
/// Default size when nothing usable was saved.
pub const DEFAULT_WIDTH: u32 = 1000;
pub const DEFAULT_HEIGHT: u32 = 680;

/// One monitor's usable rectangle, in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Saved main-window geometry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct WindowGeom {
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub maximized: bool,
}

impl Default for WindowGeom {
    fn default() -> Self {
        Self {
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            x: 80,
            y: 80,
            maximized: false,
        }
    }
}

/// Last library view and related UI choices.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct UiSession {
    /// "songs", "albums", "album", "playlist" or "playlists".
    pub view: String,
    pub album_artist: String,
    pub album: String,
    pub album_year: Option<i64>,
    pub playlist_id: Option<i64>,
    pub search: String,
    pub sorts: Vec<SortKey>,
    pub album_sort: String,
    pub show_browser: bool,
    pub genres: Vec<String>,
    pub artists: Vec<String>,
    pub albums: Vec<String>,
    pub queue_open: bool,
}

impl Default for UiSession {
    fn default() -> Self {
        Self {
            view: "songs".into(),
            album_artist: String::new(),
            album: String::new(),
            album_year: None,
            playlist_id: None,
            search: String::new(),
            sorts: vec![SortKey {
                key: "artist".into(),
                desc: false,
            }],
            album_sort: "artist".into(),
            show_browser: false,
            genres: Vec::new(),
            artists: Vec::new(),
            albums: Vec::new(),
            queue_open: false,
        }
    }
}

/// Last queue, restored paused.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct PlaybackSession {
    /// Play-order paths.
    pub queue: Vec<String>,
    pub index: usize,
    pub position_secs: f64,
    pub volume: f32,
}

/// Everything remembered for the next launch.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Session {
    pub window: WindowGeom,
    pub ui: UiSession,
    pub playback: PlaybackSession,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            window: WindowGeom::default(),
            ui: UiSession::default(),
            playback: PlaybackSession {
                volume: 1.0,
                ..PlaybackSession::default()
            },
        }
    }
}

fn file(dir: &Path) -> PathBuf {
    dir.join("session.json")
}

impl Session {
    /// Reads the saved session; a missing or damaged file gives the defaults.
    pub fn load(dir: &Path) -> Self {
        std::fs::read_to_string(file(dir))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(file(dir), json).map_err(|e| e.to_string())
    }
}

fn overlaps(win: &WindowGeom, mon: &MonitorRect) -> bool {
    let wx2 = win.x.saturating_add(win.width as i32);
    let wy2 = win.y.saturating_add(win.height as i32);
    let mx2 = mon.x.saturating_add(mon.width as i32);
    let my2 = mon.y.saturating_add(mon.height as i32);
    win.x < mx2 && wx2 > mon.x && win.y < my2 && wy2 > mon.y
}

fn clamp_to_monitor(mut win: WindowGeom, mon: &MonitorRect) -> WindowGeom {
    let max_w = mon.width.max(MIN_WIDTH);
    let max_h = mon.height.max(MIN_HEIGHT);
    win.width = win.width.clamp(MIN_WIDTH, max_w);
    win.height = win.height.clamp(MIN_HEIGHT, max_h);
    let max_x = mon.x + mon.width as i32 - win.width as i32;
    let max_y = mon.y + mon.height as i32 - win.height as i32;
    win.x = win.x.clamp(mon.x, max_x.max(mon.x));
    win.y = win.y.clamp(mon.y, max_y.max(mon.y));
    win
}

/// Fits a saved window onto the connected monitors. With no monitors (headless tests) the size
/// is still clamped to the minimum and the position is left alone if it looks usable.
pub fn clamp_window(saved: WindowGeom, monitors: &[MonitorRect]) -> WindowGeom {
    let mut win = saved;
    if win.width < MIN_WIDTH {
        win.width = MIN_WIDTH;
    }
    if win.height < MIN_HEIGHT {
        win.height = MIN_HEIGHT;
    }
    if monitors.is_empty() {
        return win;
    }
    if let Some(mon) = monitors.iter().find(|m| overlaps(&win, m)) {
        return clamp_to_monitor(win, mon);
    }
    // Saved onto a monitor that is gone: centre on the first remaining screen.
    let mon = &monitors[0];
    win.width = win.width.min(mon.width.max(MIN_WIDTH)).max(MIN_WIDTH);
    win.height = win.height.min(mon.height.max(MIN_HEIGHT)).max(MIN_HEIGHT);
    win.x = mon.x + ((mon.width as i32 - win.width as i32) / 2).max(0);
    win.y = mon.y + ((mon.height as i32 - win.height as i32) / 2).max(0);
    win
}

/// Drops queue entries whose files are gone and keeps the current index on a remaining track.
pub fn sanitize_playback(playback: &PlaybackSession) -> PlaybackSession {
    let mut kept = Vec::new();
    let mut new_index = 0usize;
    let mut found_current = false;
    for (i, path) in playback.queue.iter().enumerate() {
        if Path::new(path).is_file() {
            if i == playback.index {
                new_index = kept.len();
                found_current = true;
            } else if !found_current && i < playback.index {
                new_index = kept.len() + 1;
            }
            kept.push(path.clone());
        }
    }
    if kept.is_empty() {
        return PlaybackSession {
            volume: playback.volume.clamp(0.0, 1.0),
            ..PlaybackSession::default()
        };
    }
    if new_index >= kept.len() {
        new_index = kept.len() - 1;
    }
    PlaybackSession {
        queue: kept,
        index: new_index,
        position_secs: if found_current {
            playback.position_secs.max(0.0)
        } else {
            0.0
        },
        volume: playback.volume.clamp(0.0, 1.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(x: i32, y: i32, w: u32, h: u32) -> MonitorRect {
        MonitorRect {
            x,
            y,
            width: w,
            height: h,
        }
    }

    #[test]
    fn session_round_trip() {
        let dir = std::env::temp_dir().join(format!("tunecraft-session-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(Session::load(&dir), Session::default());
        let s = Session {
            window: WindowGeom {
                width: 1200,
                height: 800,
                x: 40,
                y: 50,
                maximized: true,
            },
            ui: UiSession {
                view: "albums".into(),
                search: "miles".into(),
                show_browser: true,
                genres: vec!["Jazz".into()],
                ..UiSession::default()
            },
            playback: PlaybackSession {
                queue: vec!["/m/a.mp3".into()],
                index: 0,
                position_secs: 12.5,
                volume: 0.4,
            },
        };
        s.save(&dir).unwrap();
        assert_eq!(Session::load(&dir), s);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn clamp_keeps_a_window_on_its_monitor() {
        let monitors = [mon(0, 0, 1920, 1080)];
        let win = WindowGeom {
            width: 1000,
            height: 680,
            x: 100,
            y: 80,
            maximized: false,
        };
        assert_eq!(clamp_window(win.clone(), &monitors), win);
    }

    #[test]
    fn clamp_recentres_when_the_saved_monitor_is_gone() {
        let monitors = [mon(0, 0, 1280, 720)];
        let win = WindowGeom {
            width: 1000,
            height: 680,
            x: 3000,
            y: 200,
            maximized: false,
        };
        let clamped = clamp_window(win, &monitors);
        assert!(clamped.x >= 0 && clamped.x + clamped.width as i32 <= 1280);
        assert!(clamped.y >= 0 && clamped.y + clamped.height as i32 <= 720);
        assert!(clamped.width >= MIN_WIDTH && clamped.height >= MIN_HEIGHT);
    }

    #[test]
    fn clamp_without_monitors_is_safe_for_headless_tests() {
        let win = WindowGeom {
            width: 100,
            height: 50,
            x: -4000,
            y: -2000,
            maximized: true,
        };
        let clamped = clamp_window(win, &[]);
        assert_eq!(clamped.width, MIN_WIDTH);
        assert_eq!(clamped.height, MIN_HEIGHT);
        assert!(clamped.maximized);
    }

    #[test]
    fn clamp_shrinks_a_window_larger_than_the_screen() {
        let monitors = [mon(0, 0, 800, 600)];
        let win = WindowGeom {
            width: 2000,
            height: 1500,
            x: -20,
            y: -10,
            maximized: false,
        };
        let clamped = clamp_window(win, &monitors);
        assert_eq!((clamped.width, clamped.height), (800, 600));
        assert_eq!((clamped.x, clamped.y), (0, 0));
    }

    #[test]
    fn sanitize_drops_missing_files_and_keeps_a_live_index() {
        let dir = std::env::temp_dir().join(format!("tunecraft-session-q-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.wav");
        let c = dir.join("c.wav");
        std::fs::write(&a, b"x").unwrap();
        std::fs::write(&c, b"x").unwrap();
        let playback = PlaybackSession {
            queue: vec![
                a.to_string_lossy().into_owned(),
                dir.join("missing.wav").to_string_lossy().into_owned(),
                c.to_string_lossy().into_owned(),
            ],
            index: 2,
            position_secs: 9.0,
            volume: 0.7,
        };
        let clean = sanitize_playback(&playback);
        assert_eq!(clean.queue.len(), 2);
        assert_eq!(clean.index, 1);
        assert_eq!(clean.position_secs, 9.0);
        std::fs::remove_dir_all(dir).ok();
    }
}
