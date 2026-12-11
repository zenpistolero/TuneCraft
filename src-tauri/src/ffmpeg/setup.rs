//! The settings side of the FFmpeg fallback: which executable is in use and what the Settings page
//! shows about it.

use std::path::{Path, PathBuf};

use serde::Serialize;

use super::install::{self, DownloadInfo};
use crate::settings::Settings;

/// The FFmpeg executable the settings point at, if it exists.
pub fn resolve(settings: &Settings, data_dir: &Path) -> Option<PathBuf> {
    match settings.ffmpeg_source.as_deref()? {
        "managed" => install::managed_exe(data_dir),
        "system" => super::find_on_path(),
        "custom" => settings
            .ffmpeg_custom_path
            .as_deref()
            .map(PathBuf::from)
            .filter(|p| p.is_file()),
        _ => None,
    }
}

/// Makes the settings take effect for every track opened from now on.
pub fn apply(settings: &Settings, data_dir: &Path) {
    super::set_active(resolve(settings, data_dir));
}

/// What the Settings page shows.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// FFmpeg is on and will be used for files symphonia cannot decode.
    pub enabled: bool,
    /// "managed", "system" or "custom" when enabled or chosen.
    pub source: Option<String>,
    pub path: Option<String>,
    pub version: Option<String>,
    pub managed_installed: bool,
    pub managed_version: Option<String>,
    /// An ffmpeg found on the PATH (whether or not it is chosen).
    pub system_path: Option<String>,
    pub custom_path: Option<String>,
    pub dont_ask: bool,
    /// What the download button would fetch on this computer (None: nothing is listed for it).
    pub download: Option<DownloadInfo>,
    pub installing: bool,
    pub platform: String,
    /// Why the chosen source cannot be used, if it cannot.
    pub problem: Option<String>,
}

pub fn status(settings: &Settings, data_dir: &Path, installing: bool) -> Status {
    let exe = resolve(settings, data_dir);
    let source = settings.ffmpeg_source.clone();
    let mut problem = None;
    let version = match &exe {
        Some(p) => match super::version(p) {
            Ok(v) => Some(v),
            Err(e) => {
                problem = Some(e);
                None
            }
        },
        None => {
            if source.is_some() {
                problem = Some(match source.as_deref() {
                    Some("managed") => {
                        "the downloaded FFmpeg is missing; download it again".to_string()
                    }
                    Some("system") => "no ffmpeg was found on the PATH".to_string(),
                    _ => "the chosen ffmpeg file does not exist".to_string(),
                });
            }
            None
        }
    };
    let managed =
        install::installed_info(data_dir).filter(|_| install::managed_exe(data_dir).is_some());
    Status {
        enabled: exe.is_some() && problem.is_none(),
        source,
        path: exe.map(|p| p.to_string_lossy().into_owned()),
        version,
        managed_installed: managed.is_some(),
        managed_version: managed.map(|m| m.version),
        system_path: super::find_on_path().map(|p| p.to_string_lossy().into_owned()),
        custom_path: settings.ffmpeg_custom_path.clone(),
        dont_ask: settings.ffmpeg_dont_ask,
        download: install::download_info(),
        installing,
        platform: install::platform_key(),
        problem,
    }
}

/// Checks a choice before saving it and returns the settings with it applied.
pub fn choose(
    mut settings: Settings,
    data_dir: &Path,
    source: Option<String>,
    custom_path: Option<String>,
) -> Result<Settings, String> {
    match source.as_deref() {
        None => {}
        Some("managed") => {
            if install::managed_exe(data_dir).is_none() {
                return Err("FFmpeg has not been downloaded yet".into());
            }
        }
        Some("system") => {
            let p = super::find_on_path().ok_or("no ffmpeg was found on the PATH")?;
            super::version(&p)?;
        }
        Some("custom") => {
            let path = custom_path
                .clone()
                .filter(|p| !p.trim().is_empty())
                .ok_or("choose the ffmpeg file first")?;
            super::version(Path::new(path.trim()))?;
            settings.ffmpeg_custom_path = Some(path.trim().to_string());
        }
        Some(other) => return Err(format!("unknown FFmpeg source: {other}")),
    }
    settings.ffmpeg_source = source;
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_are_validated_and_resolved() {
        let dir = std::env::temp_dir().join(format!("tunecraft-ffsetup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let off = Settings::default();
        assert_eq!(resolve(&off, &dir), None);
        assert!(!status(&off, &dir, false).enabled);
        assert!(
            choose(off.clone(), &dir, Some("managed".into()), None).is_err(),
            "nothing downloaded yet"
        );
        assert!(choose(off.clone(), &dir, Some("custom".into()), None).is_err());
        assert!(
            choose(
                off.clone(),
                &dir,
                Some("custom".into()),
                Some(dir.join("nope").to_string_lossy().into_owned())
            )
            .is_err()
        );
        assert!(choose(off.clone(), &dir, Some("bogus".into()), None).is_err());
        let still_off = choose(off, &dir, None, None).unwrap();
        assert_eq!(still_off.ffmpeg_source, None);
        // A chosen source that has gone missing is reported, not silently used.
        let gone = Settings {
            ffmpeg_source: Some("managed".into()),
            ..Settings::default()
        };
        let s = status(&gone, &dir, false);
        assert!(!s.enabled && s.problem.is_some());
        std::fs::remove_dir_all(dir).ok();
    }
}
