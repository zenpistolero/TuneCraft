//! Small user settings saved as JSON in the app data directory.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

fn default_theme() -> String {
    "system".into()
}

/// What the app remembers between runs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Chosen audio output device name; `None` means the system default.
    pub audio_device: Option<String>,
    /// The music folder that was scanned last. Kept so older settings files still load; the
    /// live list is `library_folders`.
    pub library_folder: Option<String>,
    /// Every configured library root folder. Empty until the user chooses one.
    pub library_folders: Vec<String>,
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
    /// Shuffle the play queue. Remembered between runs.
    pub shuffle: bool,
    /// Repeat mode: "off", "all" or "one".
    pub repeat: String,
    /// ReplayGain: "off", "track" or "album".
    pub replaygain: String,
    /// Pre-amp in dB added on top of ReplayGain.
    pub replaygain_preamp: f32,
    /// "system", "light" or "dark". Default follows the operating system.
    #[serde(default = "default_theme")]
    pub theme: String,
    /// Restore the window, view and paused queue on the next launch. On by default.
    #[serde(default = "default_true")]
    pub restore_session: bool,
    /// Minutes between automatic Suno syncs. 0 means only on start or when asked.
    pub suno_sync_interval_min: u32,
    /// Also import songs the user liked by other creators (marked not-owned).
    pub suno_include_liked: bool,
    /// Folder for optional Suno downloads.
    pub suno_download_folder: Option<String>,
    /// Default download format: mp3 or wav.
    pub suno_download_format: String,
    /// Hide tracks rated exactly 1 star. Off by default. Rating 0 stays unrated.
    pub auto_hide_one_star: bool,
    /// Artist name written into downloaded Suno files; empty uses the Suno handle.
    pub suno_artist_name: Option<String>,
    /// LAN media server. Off by default.
    pub media_server_enabled: bool,
    /// DLNA / UPnP AV adapter. On when the media server is on, unless the user turns it off.
    #[serde(default = "default_true")]
    pub media_server_dlna: bool,
    /// OpenSubsonic adapter. On when the media server is on, unless the user turns it off.
    #[serde(default = "default_true")]
    pub media_server_subsonic: bool,
    /// Name shown to TVs and phone apps.
    pub media_server_name: String,
    /// HTTP port; 0 means 8200.
    pub media_server_port: u16,
    /// Interface name or IP to bind; empty means every private LAN address.
    pub media_server_interface: String,
    /// Include Hidden tracks in the media server. Off by default.
    pub media_server_include_hidden: bool,
    /// Include Suno cloud tracks. On by default.
    #[serde(default = "default_true")]
    pub media_server_include_suno: bool,
    /// Allow clients that are not on a private LAN address. Off by default.
    pub media_server_allow_outside: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            audio_device: None,
            library_folder: None,
            library_folders: Vec::new(),
            api_enabled: false,
            api_port: 0,
            ffmpeg_source: None,
            ffmpeg_custom_path: None,
            ffmpeg_dont_ask: false,
            online_art: false,
            shuffle: false,
            repeat: String::new(),
            replaygain: String::new(),
            replaygain_preamp: 0.0,
            theme: default_theme(),
            restore_session: true,
            suno_sync_interval_min: 0,
            suno_include_liked: false,
            suno_download_folder: None,
            suno_download_format: "mp3".into(),
            auto_hide_one_star: false,
            suno_artist_name: None,
            media_server_enabled: false,
            media_server_dlna: true,
            media_server_subsonic: true,
            media_server_name: "TuneCraft".into(),
            media_server_port: 0,
            media_server_interface: String::new(),
            media_server_include_hidden: false,
            media_server_include_suno: true,
            media_server_allow_outside: false,
        }
    }
}

/// "system", "light" or "dark". Anything else becomes "system".
pub fn normalize_theme(theme: &str) -> String {
    match theme.trim().to_ascii_lowercase().as_str() {
        "light" => "light".into(),
        "dark" => "dark".into(),
        _ => "system".into(),
    }
}

fn file(dir: &Path) -> PathBuf {
    dir.join("settings.json")
}

impl Settings {
    /// Reads settings; a missing or damaged file gives the defaults. A single `libraryFolder`
    /// from an older install is copied into `libraryFolders`.
    pub fn load(dir: &Path) -> Self {
        let mut s: Self = std::fs::read_to_string(file(dir))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        s.migrate_folders();
        if s.repeat.is_empty() {
            s.repeat = "off".into();
        }
        if s.replaygain.is_empty() {
            s.replaygain = "off".into();
        }
        s.theme = normalize_theme(&s.theme);
        s
    }

    pub fn save(&self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(file(dir), json).map_err(|e| e.to_string())
    }

    /// Fills `library_folders` from the old single-folder field, and keeps `library_folder`
    /// equal to the first root so older readers still see a folder.
    pub fn migrate_folders(&mut self) {
        if self.library_folders.is_empty()
            && let Some(folder) = self
                .library_folder
                .as_ref()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        {
            self.library_folders.push(folder);
        }
        self.library_folders.retain(|p| !p.trim().is_empty());
        self.library_folders.dedup();
        self.library_folder = self.library_folders.first().cloned();
    }

    /// Adds a root if it is not already listed. Returns true when the list changed.
    pub fn add_folder(&mut self, path: &str) -> bool {
        let path = path.trim();
        if path.is_empty() {
            return false;
        }
        if self.library_folders.iter().any(|p| same_folder(p, path)) {
            return false;
        }
        self.library_folders.push(path.to_string());
        self.library_folder = self.library_folders.first().cloned();
        true
    }

    /// Removes a root. Returns true when it was listed.
    pub fn remove_folder(&mut self, path: &str) -> bool {
        let before = self.library_folders.len();
        self.library_folders.retain(|p| !same_folder(p, path));
        self.library_folder = self.library_folders.first().cloned();
        self.library_folders.len() != before
    }
}

fn same_folder(a: &str, b: &str) -> bool {
    let norm = |s: &str| s.replace('\\', "/").trim_end_matches('/').to_string();
    let (a, b) = (norm(a), norm(b));
    if cfg!(windows) {
        a.eq_ignore_ascii_case(&b)
    } else {
        a == b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_default() {
        let dir = std::env::temp_dir().join(format!("tunecraft-settings-{}", std::process::id()));
        let defaults = Settings {
            repeat: "off".into(),
            replaygain: "off".into(),
            ..Settings::default()
        };
        assert_eq!(Settings::load(&dir), defaults);
        assert!(defaults.restore_session);
        assert_eq!(defaults.theme, "system");
        let s = Settings {
            audio_device: Some("Speakers".into()),
            library_folder: None,
            library_folders: vec![],
            api_enabled: true,
            api_port: 7801,
            ffmpeg_source: Some("managed".into()),
            ffmpeg_custom_path: None,
            ffmpeg_dont_ask: true,
            online_art: true,
            shuffle: true,
            repeat: "all".into(),
            replaygain: "track".into(),
            replaygain_preamp: 1.5,
            theme: "dark".into(),
            restore_session: false,
            ..Settings::default()
        };
        s.save(&dir).unwrap();
        assert_eq!(Settings::load(&dir), s);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_single_library_folder_migrates_to_the_list() {
        let dir =
            std::env::temp_dir().join(format!("tunecraft-settings-mig-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("settings.json"),
            r#"{"libraryFolder":"/music/one"}"#,
        )
        .unwrap();
        let s = Settings::load(&dir);
        assert_eq!(s.library_folders, vec!["/music/one".to_string()]);
        assert_eq!(s.library_folder.as_deref(), Some("/music/one"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn missing_theme_and_restore_use_defaults() {
        let dir =
            std::env::temp_dir().join(format!("tunecraft-settings-theme-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.json"), r#"{"shuffle":true}"#).unwrap();
        let s = Settings::load(&dir);
        assert_eq!(s.theme, "system");
        assert!(s.restore_session);
        assert!(s.shuffle);
        std::fs::remove_dir_all(dir).ok();
    }
}
