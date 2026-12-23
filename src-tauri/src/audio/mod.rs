//! Audio: output devices and the gapless playback engine.
//!
//! - [`decode`]: one file as f32 samples at the device rate and channel count (symphonia + rubato)
//! - [`pipeline`]: the track queue; pre-opens the next track so samples flow with no gap
//! - [`engine`]: worker thread plus the cpal output callback, with play/pause/next/previous/seek/volume/shuffle/repeat
//!
//! ReplayGain is applied per track from file tags. Still to come: exclusive-mode output (WASAPI / CoreAudio).
//! Playback must stay in Rust, never in the webview.

pub mod decode;
pub mod engine;
pub mod pipeline;
pub mod replaygain;

pub use engine::{Engine, Status, Transition};
pub use replaygain::{Config as ReplayGainConfig, Mode as ReplayGainMode};

use cpal::traits::{DeviceTrait, HostTrait};
use serde::Serialize;

/// How playback continues after the queue's last track.
///
/// `All` replays the current play order (a shuffled order stays shuffled until shuffle is
/// toggled). `One` restarts the current track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
#[repr(u8)]
pub enum Repeat {
    #[default]
    Off = 0,
    All = 1,
    One = 2,
}

impl Repeat {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::All,
            2 => Self::One,
            _ => Self::Off,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::All => "all",
            Self::One => "one",
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "off" => Ok(Self::Off),
            "all" => Ok(Self::All),
            "one" => Ok(Self::One),
            _ => Err("repeat must be off, all or one".into()),
        }
    }
}

/// Where the Previous control goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrevAction {
    /// Seek to the start of the current track.
    Restart,
    /// Jump to this position in the play order.
    Jump(usize),
}

/// Past 3 seconds, Previous restarts the current track. Otherwise it steps back one
/// position in the play order. With repeat-all, the first track wraps to the last.
pub fn previous_target(
    position_secs: f64,
    index: usize,
    queue_len: usize,
    repeat: Repeat,
) -> Result<PrevAction, String> {
    if queue_len == 0 {
        return Err("nothing is playing".into());
    }
    let index = index.min(queue_len - 1);
    if position_secs > 3.0 {
        return Ok(PrevAction::Restart);
    }
    if index > 0 {
        return Ok(PrevAction::Jump(index - 1));
    }
    if repeat == Repeat::All && queue_len > 1 {
        return Ok(PrevAction::Jump(queue_len - 1));
    }
    Ok(PrevAction::Restart)
}

/// An audio output device as shown to the UI.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AudioDevice {
    /// Human-readable device name.
    pub name: String,
    /// True when this is the operating system's default output device.
    pub is_default: bool,
    /// True when the name looks like an HDMI / DisplayPort / monitor output.
    pub is_hdmi: bool,
}

/// True when a device name looks like an HDMI / DisplayPort / monitor output.
///
/// Tests and examples must never play through these (see AGENTS.md).
pub fn is_hdmi_like(name: &str) -> bool {
    let n = name.to_lowercase();
    [
        "hdmi",
        "displayport",
        "display",
        "monitor",
        "nvidia high definition",
        "amd high definition",
        "digital output",
    ]
    .iter()
    .any(|k| n.contains(k))
}

/// The first output device that is not HDMI-like, for tests and examples.
pub fn first_non_hdmi_device() -> Option<String> {
    list_output_devices()
        .ok()?
        .into_iter()
        .map(|d| d.name)
        .find(|n| !is_hdmi_like(n))
}

/// Returns every output device on the default audio host.
///
/// An empty list is not an error (for example a headless CI machine has no sound card).
pub fn list_output_devices() -> Result<Vec<AudioDevice>, String> {
    let host = cpal::default_host();
    let default_name = host.default_output_device().map(|d| device_name(&d));
    let devices = host.output_devices().map_err(|e| e.to_string())?;

    Ok(devices
        .map(|d| {
            let name = device_name(&d);
            let is_default = default_name.as_deref() == Some(name.as_str());
            let is_hdmi = is_hdmi_like(&name);
            AudioDevice {
                name,
                is_default,
                is_hdmi,
            }
        })
        .collect())
}

/// Which output to open, and a notice for the user when it is not the one they asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub device: String,
    pub notice: Option<String>,
}

/// Picks the output device to open. The saved choice wins when it is connected. Otherwise (it is
/// missing, or "system default" was chosen) this falls back to the system default output, unless
/// that looks like HDMI / a monitor, and then to the first output that does not. The saved choice
/// itself is never changed here, so it applies again when the device returns.
pub fn resolve_device(saved: Option<&str>, devices: &[AudioDevice]) -> Result<Resolved, String> {
    let allowed = |d: &&AudioDevice| !is_hdmi_like(&d.name);
    let fallback = || {
        devices
            .iter()
            .filter(allowed)
            .find(|d| d.is_default)
            .or_else(|| devices.iter().find(allowed))
            .ok_or("no usable audio output found (HDMI and display outputs are never chosen automatically)")
    };
    let resolved = |device: &str, notice: Option<String>| Resolved {
        device: device.to_string(),
        notice,
    };
    match saved {
        Some(name) if devices.iter().any(|d| d.name == name) => Ok(resolved(name, None)),
        Some(name) => {
            let fallback = fallback()?;
            Ok(resolved(
                &fallback.name,
                Some(format!(
                    "The saved audio output \"{name}\" is not connected. Using \"{}\" for now; your choice is kept for when it returns.",
                    fallback.name
                )),
            ))
        }
        None => match devices.iter().find(|d| d.is_default) {
            Some(d) if is_hdmi_like(&d.name) => {
                let fallback = fallback()?;
                Ok(resolved(
                    &fallback.name,
                    Some(format!(
                        "The system default output \"{}\" looks like an HDMI or display output, so TuneCraft is using \"{}\" instead.",
                        d.name, fallback.name
                    )),
                ))
            }
            _ => Ok(resolved(&fallback()?.name, None)),
        },
    }
}

pub(crate) fn device_name(device: &cpal::Device) -> String {
    device
        .description()
        .map(|d| d.name().to_string())
        .unwrap_or_else(|_| "Unknown device".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hdmi_names_are_recognized() {
        assert!(is_hdmi_like("3 - 2757 (AMD High Definition Audio Device)"));
        assert!(is_hdmi_like("LG ULTRAGEAR (NVIDIA High Definition Audio)"));
        assert!(is_hdmi_like("HDMI Output"));
        assert!(!is_hdmi_like("Speakers (Realtek(R) Audio)"));
    }

    fn dev(name: &str, is_default: bool) -> AudioDevice {
        AudioDevice {
            name: name.into(),
            is_default,
            is_hdmi: is_hdmi_like(name),
        }
    }

    #[test]
    fn saved_device_is_used_when_connected_even_if_not_the_default() {
        let devices = [dev("Speakers", true), dev("USB DAC", false)];
        let r = resolve_device(Some("USB DAC"), &devices).unwrap();
        assert_eq!(
            r,
            Resolved {
                device: "USB DAC".into(),
                notice: None
            }
        );
    }

    #[test]
    fn missing_saved_device_falls_back_with_a_notice_and_keeps_the_choice() {
        let devices = [
            dev("HDMI Output", true),
            dev("Speakers", false),
            dev("Headset", false),
        ];
        let r = resolve_device(Some("USB DAC"), &devices).unwrap();
        assert_eq!(
            r.device, "Speakers",
            "the default is HDMI, so the first allowed device"
        );
        let notice = r.notice.unwrap();
        assert!(
            notice.contains("USB DAC") && notice.contains("Speakers") && notice.contains("kept")
        );

        // When the default is fine, the default wins over earlier devices.
        let devices = [dev("Headset", false), dev("Speakers", true)];
        assert_eq!(
            resolve_device(Some("USB DAC"), &devices).unwrap().device,
            "Speakers"
        );
    }

    #[test]
    fn system_default_that_is_hdmi_is_replaced_and_explained() {
        let devices = [
            dev("3 - 2757 (AMD High Definition Audio Device)", true),
            dev("Speakers", false),
        ];
        let r = resolve_device(None, &devices).unwrap();
        assert_eq!(r.device, "Speakers");
        assert!(r.notice.unwrap().contains("HDMI"));
        let devices = [dev("Speakers", true), dev("HDMI Output", false)];
        assert_eq!(
            resolve_device(None, &devices).unwrap(),
            Resolved {
                device: "Speakers".into(),
                notice: None
            }
        );
    }

    #[test]
    fn no_allowed_output_is_an_error_never_hdmi() {
        let devices = [
            dev("HDMI Output", true),
            dev("LG ULTRAGEAR (NVIDIA High Definition Audio)", false),
        ];
        assert!(resolve_device(None, &devices).is_err());
        assert!(resolve_device(Some("gone"), &devices).is_err());
        assert!(resolve_device(None, &[]).is_err());
        // An explicit choice of a connected HDMI device is still the user's call.
        assert_eq!(
            resolve_device(Some("HDMI Output"), &[dev("HDMI Output", true)])
                .unwrap()
                .device,
            "HDMI Output"
        );
    }

    /// Proves the cpal audio stack links and can be queried. Passes with zero devices (CI).
    #[test]
    fn lists_output_devices_without_error() {
        let devices = list_output_devices().expect("device enumeration should not fail");
        println!("TuneCraft found {} output device(s):", devices.len());
        for d in &devices {
            println!(
                "  {}{}",
                d.name,
                if d.is_default { "  [default]" } else { "" }
            );
        }
        assert!(devices.iter().filter(|d| d.is_default).count() <= 1);
    }

    #[test]
    fn previous_restarts_after_three_seconds_and_wraps_only_on_repeat_all() {
        assert_eq!(
            previous_target(10.0, 2, 5, Repeat::Off).unwrap(),
            PrevAction::Restart
        );
        assert_eq!(
            previous_target(3.0, 2, 5, Repeat::Off).unwrap(),
            PrevAction::Jump(1)
        );
        assert_eq!(
            previous_target(0.5, 0, 5, Repeat::Off).unwrap(),
            PrevAction::Restart
        );
        assert_eq!(
            previous_target(0.5, 0, 5, Repeat::All).unwrap(),
            PrevAction::Jump(4)
        );
        assert_eq!(
            previous_target(0.0, 0, 1, Repeat::All).unwrap(),
            PrevAction::Restart
        );
        assert_eq!(
            previous_target(1.0, 3, 4, Repeat::One).unwrap(),
            PrevAction::Jump(2)
        );
        assert!(previous_target(0.0, 0, 0, Repeat::Off).is_err());
        assert_eq!(Repeat::parse("ALL").unwrap(), Repeat::All);
        assert!(Repeat::parse("song").is_err());
        assert_eq!(Repeat::from_u8(9), Repeat::Off);
        assert_eq!(Repeat::One.as_str(), "one");
    }
}
