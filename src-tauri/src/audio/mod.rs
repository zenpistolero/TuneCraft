//! Audio: output devices and the gapless playback engine.
//!
//! - [`decode`]: one file as f32 samples at the device rate and channel count (symphonia + rubato)
//! - [`pipeline`]: the track queue; pre-opens the next track so samples flow with no gap
//! - [`engine`]: worker thread plus the cpal output callback, with play/pause/next/seek/volume
//!
//! Still to come: ReplayGain, shuffle and repeat, device selection, exclusive mode (WASAPI /
//! CoreAudio). Playback must stay in Rust, never in the webview.

pub mod decode;
pub mod engine;
pub mod pipeline;

pub use engine::{Engine, Status, Transition};

use cpal::traits::{DeviceTrait, HostTrait};
use serde::Serialize;

/// An audio output device as shown to the UI.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AudioDevice {
    /// Human-readable device name.
    pub name: String,
    /// True when this is the operating system's default output device.
    pub is_default: bool,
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
            AudioDevice { name, is_default }
        })
        .collect())
}

fn device_name(device: &cpal::Device) -> String {
    device
        .description()
        .map(|d| d.name().to_string())
        .unwrap_or_else(|_| "Unknown device".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
