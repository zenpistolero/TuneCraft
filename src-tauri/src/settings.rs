//! Small user settings saved as JSON in the app data directory.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// What the app remembers between runs.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Chosen audio output device name; `None` means the system default.
    pub audio_device: Option<String>,
    /// The music folder that was scanned last.
    pub library_folder: Option<String>,
    /// The local agent API (HTTP on 127.0.0.1) is switched on. Off by default.
    pub api_enabled: bool,
    /// Port of the local agent API; 0 means the default (7766).
    pub api_port: u16,
    /// Where the optional FFmpeg fallback decoder comes from: "managed" (downloaded into the app
    /// data folder), "system" (the first ffmpeg on the PATH) or "custom" (ffmpeg_custom_path).
    /// None means extra formats are off.
    pub ffmpeg_source: Option<String>,
    pub ffmpeg_custom_path: Option<String>,
    /// "Don't ask again": do not offer to enable FFmpeg when a file needs it.
    pub ffmpeg_dont_ask: bool,
    /// Look up missing album covers online (MusicBrainz and the Cover Art Archive). Off by default:
    /// nothing is sent anywhere until the user turns it on.
    pub online_art: bool,
}

fn file(dir: &Path) -> PathBuf {
    dir.join("settings.json")
}

impl Settings {
    /// Reads settings; a missing or damaged file gives the defaults.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_default() {
        let dir = std::env::temp_dir().join(format!("tunecraft-settings-{}", std::process::id()));
        assert_eq!(Settings::load(&dir), Settings::default());
        let s = Settings {
            audio_device: Some("Speakers".into()),
            library_folder: None,
            api_enabled: true,
            api_port: 7801,
            ffmpeg_source: Some("managed".into()),
            ffmpeg_custom_path: None,
            ffmpeg_dont_ask: true,
            online_art: true,
        };
        s.save(&dir).unwrap();
        assert_eq!(Settings::load(&dir), s);
        std::fs::remove_dir_all(dir).ok();
    }
}
