//! Chromaprint-compatible fingerprints via the MIT `rusty-chromaprint` crate.
//!
//! Audio is decoded with the existing symphonia pipeline. The Chromaprint C library and
//! `fpcalc` are not used: Chromaprint is LGPL.

use std::path::Path;

use rusty_chromaprint::{Configuration, FingerprintCompressor, Fingerprinter, match_fingerprints};

use crate::audio::decode::TrackSource;

/// Sample rate Chromaprint resamples to internally. Decoding here avoids a second resample.
const FP_RATE: u32 = 11025;

/// Computed fingerprint for one file.
#[derive(Debug, Clone)]
pub struct Computed {
    pub duration_ms: i64,
    pub duration_sec: i64,
    /// AcoustID compressed fingerprint (URL-safe base64).
    pub encoded: String,
    /// Raw 32-bit items, little-endian bytes, for local similarity.
    pub raw: Vec<u8>,
}

/// Decode `path` and compute an AcoustID-compatible fingerprint.
pub fn fingerprint_file(path: &Path) -> Result<Computed, String> {
    let mut src = TrackSource::open(path, FP_RATE, 1)?;
    let mut pcm = Vec::new();
    while !src.is_finished() {
        src.read(&mut pcm, 4096)?;
    }
    if pcm.is_empty() {
        return Err("no audio samples".into());
    }
    let duration_ms = ((pcm.len() as f64 / FP_RATE as f64) * 1000.0).round() as i64;
    let duration_sec = ((duration_ms as f64) / 1000.0).round().max(1.0) as i64;
    let samples: Vec<i16> = pcm
        .iter()
        .map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16)
        .collect();
    let config = Configuration::preset_test2();
    let mut printer = Fingerprinter::new(&config);
    printer
        .start(FP_RATE, 1)
        .map_err(|e| format!("fingerprinter: {e}"))?;
    printer.consume(&samples);
    printer.finish();
    let raw_items = printer.fingerprint();
    if raw_items.is_empty() {
        return Err("fingerprint is empty (track too short)".into());
    }
    let compressed = FingerprintCompressor::from(&config).compress(raw_items);
    let encoded = encode_fingerprint(&compressed);
    let mut raw = Vec::with_capacity(raw_items.len() * 4);
    for item in raw_items {
        raw.extend_from_slice(&item.to_le_bytes());
    }
    Ok(Computed {
        duration_ms,
        duration_sec,
        encoded,
        raw,
    })
}

/// Unpack stored little-endian u32 items.
pub fn raw_items(raw: &[u8]) -> Vec<u32> {
    raw.as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect()
}

/// Similarity 0..1 from Chromaprint matching. 1 means the same recording.
pub fn similarity(a: &[u8], b: &[u8]) -> f64 {
    let fa = raw_items(a);
    let fb = raw_items(b);
    if fa.is_empty() || fb.is_empty() {
        return 0.0;
    }
    let config = Configuration::preset_test2();
    let Ok(segments) = match_fingerprints(&fa, &fb, &config) else {
        return 0.0;
    };
    let matched: usize = segments.iter().map(|s| s.items_count).sum();
    let denom = fa.len().max(fb.len()) as f64;
    (matched as f64 / denom).clamp(0.0, 1.0)
}

/// Chromaprint's URL-safe base64 (no padding), as AcoustID expects.
pub fn encode_fingerprint(data: &[u8]) -> String {
    const ALPH: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    let mut i = 0;
    while i < data.len() {
        let b0 = data[i];
        let b1 = if i + 1 < data.len() { data[i + 1] } else { 0 };
        let b2 = if i + 2 < data.len() { data[i + 2] } else { 0 };
        out.push(ALPH[(b0 >> 2) as usize] as char);
        out.push(ALPH[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if i + 1 < data.len() {
            out.push(ALPH[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        }
        if i + 2 < data.len() {
            out.push(ALPH[(b2 & 0x3f) as usize] as char);
        }
        i += 3;
    }
    out
}

/// Decode Chromaprint URL-safe base64. Used by tests.
#[cfg(test)]
pub fn decode_fingerprint(text: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u8> {
        match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'-' => Some(62),
            b'_' => Some(63),
            _ => None,
        }
    }
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let a = val(bytes[i])?;
        let b = val(*bytes.get(i + 1)?)?;
        out.push((a << 2) | (b >> 4));
        if let Some(&cch) = bytes.get(i + 2) {
            let c = val(cch)?;
            out.push((b << 4) | (c >> 2));
            if let Some(&dch) = bytes.get(i + 3) {
                let d = val(dch)?;
                out.push((c << 6) | d);
            }
        }
        i += 4;
    }
    Some(out)
}

/// Write a mono 16-bit WAV of a sine tone. Tests only; never a user library.
#[cfg(test)]
pub fn write_tone(path: &Path, hz: f32, secs: f32, rate: u32) {
    let n = (secs * rate as f32) as u32;
    let data_len = n * 2;
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for i in 0..n {
        let t = i as f32 / rate as f32;
        let s = (t * hz * std::f32::consts::TAU).sin();
        let v = (s * 16000.0) as i16;
        b.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_of_a_generated_tone_is_deterministic() {
        let dir = std::env::temp_dir().join(format!("tunecraft-fp-tone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tone.wav");
        write_tone(&path, 440.0, 8.0, 44100);
        let a = fingerprint_file(&path).unwrap();
        let b = fingerprint_file(&path).unwrap();
        assert_eq!(a.encoded, b.encoded);
        assert_eq!(a.raw, b.raw);
        assert!(
            a.duration_sec >= 7 && a.duration_sec <= 9,
            "{}",
            a.duration_sec
        );
        assert!(!a.encoded.is_empty());
        let decoded = decode_fingerprint(&a.encoded).unwrap();
        assert!(!decoded.is_empty());
        assert!(similarity(&a.raw, &b.raw) > 0.95);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn encoded_fingerprint_round_trips_base64() {
        let raw = [1u8, 2, 3, 4, 5];
        let encoded = encode_fingerprint(&raw);
        assert_eq!(decode_fingerprint(&encoded).unwrap(), raw);
    }
}
