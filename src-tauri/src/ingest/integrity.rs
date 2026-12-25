//! Deep-decode integrity: walk every audio packet with symphonia and flag truncated or
//! corrupt streams that still have a readable header. DRM and formats symphonia cannot
//! decode are skipped cleanly. Files are only opened for reading.

use std::fs::File;
use std::path::Path;

use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// Outcome of one deep check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeepResult {
    Ok,
    Truncated(String),
    Corrupt(String),
    Drm,
    Unsupported(String),
}

impl DeepResult {
    pub fn health(&self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Truncated(_) => "truncated",
            Self::Corrupt(_) => "corrupt",
            Self::Drm => "drm",
            Self::Unsupported(_) => "unsupported",
        }
    }

    pub fn problem(&self) -> Option<(&'static str, String)> {
        match self {
            Self::Ok => None,
            Self::Truncated(d) => Some(("unreadable or corrupt", d.clone())),
            Self::Corrupt(d) => Some(("unreadable or corrupt", d.clone())),
            Self::Drm => Some((
                "DRM-protected",
                "the file is protected by DRM and cannot be played".into(),
            )),
            Self::Unsupported(d) => Some(("unsupported format", d.clone())),
        }
    }
}

/// Fast check: header and magic bytes only (the ordinary scan already does this).
pub fn fast_check(path: &Path, size: i64) -> DeepResult {
    if size == 0 {
        return DeepResult::Corrupt("zero-byte file".into());
    }
    if crate::magic::sniff(path).is_none() {
        return DeepResult::Corrupt("header or magic bytes not recognised".into());
    }
    DeepResult::Ok
}

/// Decodes the audio stream. Truncated files often open and then fail mid-stream.
pub fn deep_check(path: &Path) -> DeepResult {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();

    if matches!(ext.as_str(), "wma" | "asf") {
        if let Ok(meta) = crate::asf::read(path)
            && meta.drm
        {
            return DeepResult::Drm;
        }
        if crate::ffmpeg::active().is_none() {
            return DeepResult::Unsupported(
                "WMA/ASF needs the optional FFmpeg decoder for a deep check".into(),
            );
        }
    }
    if matches!(ext.as_str(), "caf" | "mka" | "mkv" | "webm") {
        return DeepResult::Unsupported(format!(".{ext} has no deep-decode path in this version"));
    }

    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) => return DeepResult::Corrupt(format!("cannot open: {e}")),
    };
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if !ext.is_empty() {
        hint.with_extension(&ext);
    }
    let mut format = match symphonia::default::get_probe().probe(
        &hint,
        mss,
        FormatOptions::default(),
        MetadataOptions::default(),
    ) {
        Ok(f) => f,
        Err(e) => return DeepResult::Corrupt(format!("could not open the audio stream ({e})")),
    };
    let track = match format.default_track(TrackType::Audio) {
        Some(t) => t,
        None => return DeepResult::Corrupt("no audio track".into()),
    };
    let track_id = track.id;
    let expected_frames = track.num_frames;
    let mut decoder = {
        let params = match track.codec_params.as_ref().and_then(|p| p.audio()) {
            Some(p) => p,
            None => return DeepResult::Corrupt("no audio parameters".into()),
        };
        match symphonia::default::get_codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default())
        {
            Ok(d) => d,
            Err(e) => {
                return DeepResult::Unsupported(format!("no decoder for this codec ({e})"));
            }
        }
    };

    let mut decoded_frames = 0u64;
    let mut packets = 0u64;
    let mut decode_errors = 0u32;
    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                return DeepResult::Truncated(
                    "the stream ended before the container said it would".into(),
                );
            }
            Err(SymError::ResetRequired) => break,
            Err(e) => {
                return DeepResult::Corrupt(format!("read error ({e})"));
            }
        };
        if packet.track_id != track_id {
            continue;
        }
        packets += 1;
        match decoder.decode(&packet) {
            Ok(buf) => decoded_frames += buf.frames() as u64,
            Err(SymError::DecodeError(_)) | Err(SymError::IoError(_)) => {
                decode_errors += 1;
            }
            Err(e) => return DeepResult::Corrupt(format!("decode error ({e})")),
        }
    }
    if packets == 0 || decoded_frames == 0 {
        return DeepResult::Corrupt("no audio frames decoded".into());
    }
    if decode_errors > 0 && decode_errors * 4 > packets as u32 {
        return DeepResult::Corrupt(format!("{decode_errors} damaged packet(s) while decoding"));
    }
    if let Some(expected) = expected_frames
        && expected > 0
        && decoded_frames + decoded_frames / 10 < expected
    {
        return DeepResult::Truncated(format!(
            "decoded {decoded_frames} frames, header says {expected}"
        ));
    }
    DeepResult::Ok
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_wav(path: &Path, samples: u32) {
        let data_len = samples * 2;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data_len).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&44100u32.to_le_bytes());
        b.extend_from_slice(&88200u32.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data_len.to_le_bytes());
        b.resize(b.len() + data_len as usize, 0);
        std::fs::write(path, b).unwrap();
    }

    #[test]
    fn deep_decode_accepts_a_good_wav_and_flags_a_truncated_one() {
        let dir = std::env::temp_dir().join(format!("tunecraft-deep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let good = dir.join("good.wav");
        write_wav(&good, 4410);
        assert_eq!(deep_check(&good), DeepResult::Ok);

        let truncated = dir.join("truncated.wav");
        write_wav(&truncated, 4410);
        let mut bytes = std::fs::read(&truncated).unwrap();
        bytes.truncate(bytes.len() / 3);
        std::fs::write(&truncated, bytes).unwrap();
        let result = deep_check(&truncated);
        assert!(
            matches!(result, DeepResult::Truncated(_) | DeepResult::Corrupt(_)),
            "truncated wav should fail deep decode, got {result:?}"
        );

        let junk = dir.join("junk.wav");
        let mut f = std::fs::File::create(&junk).unwrap();
        f.write_all(b"not audio at all").unwrap();
        assert!(matches!(
            deep_check(&junk),
            DeepResult::Corrupt(_) | DeepResult::Unsupported(_)
        ));
        std::fs::remove_dir_all(dir).ok();
    }
}
