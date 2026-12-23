//! Duration of a WAV file from its RIFF `fmt ` and `data` chunks.
//!
//! Used when lofty (or a salvage read) leaves duration empty, for example because an INFO or
//! ID3 chunk is malformed. The file is only opened for reading.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Duration in milliseconds, or `None` when the file is not a readable WAV with audio data.
pub fn wav_duration_ms(path: &Path) -> Option<i64> {
    wav_info(path).and_then(|i| i.duration_ms)
}

/// Sample rate, channels, bit depth and duration from the WAV header.
pub fn wav_info(path: &Path) -> Option<WavInfo> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if len < 12 {
        return None;
    }
    let mut riff = [0u8; 12];
    file.read_exact(&mut riff).ok()?;
    let kind = &riff[0..4];
    if (kind != b"RIFF" && kind != b"RF64") || &riff[8..12] != b"WAVE" {
        return None;
    }
    walk_chunks(&mut file, len).or_else(|| scan_chunks(path, len))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WavInfo {
    pub duration_ms: Option<i64>,
    pub sample_rate: Option<i64>,
    pub channels: Option<i64>,
    pub bit_depth: Option<i64>,
}

fn walk_chunks(file: &mut File, file_len: u64) -> Option<WavInfo> {
    let mut fmt: Option<Fmt> = None;
    let mut data_size: Option<u64> = None;
    let mut pos = 12u64;
    while pos + 8 <= file_len {
        file.seek(SeekFrom::Start(pos)).ok()?;
        let mut hdr = [0u8; 8];
        file.read_exact(&mut hdr).ok()?;
        let id = [hdr[0], hdr[1], hdr[2], hdr[3]];
        let size = u32::from_le_bytes(hdr[4..8].try_into().ok()?) as u64;
        let data_at = pos + 8;
        if data_at > file_len {
            break;
        }
        if &id == b"fmt " {
            fmt = read_fmt(file, size.min(64) as usize);
        } else if &id == b"data" {
            let available = file_len.saturating_sub(data_at);
            data_size = Some(if size == 0 || size > available {
                available
            } else {
                size
            });
            break;
        }
        // A lying chunk size (common with a damaged ID3/INFO block) would skip past `data`.
        let next = data_at.saturating_add(size).saturating_add(size % 2);
        if next <= pos || next > file_len + 1 {
            return None;
        }
        pos = next;
    }
    finish(fmt, data_size)
}

/// When a chunk size is wrong, look for `fmt ` and `data` by scanning the bytes.
fn scan_chunks(path: &Path, file_len: u64) -> Option<WavInfo> {
    let bytes = std::fs::read(path).ok()?;
    let fmt = find_chunk(&bytes, b"fmt ").and_then(|(at, size)| {
        let end = (at + size).min(bytes.len());
        parse_fmt(&bytes[at..end])
    });
    let data_size = find_chunk(&bytes, b"data").map(|(at, size)| {
        let available = file_len.saturating_sub(at as u64);
        if size == 0 || size as u64 > available {
            available
        } else {
            size as u64
        }
    });
    finish(fmt, data_size)
}

fn find_chunk(bytes: &[u8], id: &[u8; 4]) -> Option<(usize, usize)> {
    let mut i = 12usize;
    while i + 8 <= bytes.len() {
        if &bytes[i..i + 4] == id {
            let size = u32::from_le_bytes(bytes[i + 4..i + 8].try_into().ok()?) as usize;
            return Some((i + 8, size));
        }
        i += 1;
    }
    None
}

#[derive(Clone, Copy)]
struct Fmt {
    sample_rate: u32,
    byte_rate: u32,
    block_align: u16,
    channels: u16,
    bits: u16,
}

fn read_fmt(file: &mut File, n: usize) -> Option<Fmt> {
    if n < 16 {
        return None;
    }
    let mut buf = vec![0u8; n];
    file.read_exact(&mut buf).ok()?;
    parse_fmt(&buf)
}

fn parse_fmt(buf: &[u8]) -> Option<Fmt> {
    if buf.len() < 16 {
        return None;
    }
    Some(Fmt {
        channels: u16::from_le_bytes(buf[2..4].try_into().ok()?),
        sample_rate: u32::from_le_bytes(buf[4..8].try_into().ok()?),
        byte_rate: u32::from_le_bytes(buf[8..12].try_into().ok()?),
        block_align: u16::from_le_bytes(buf[12..14].try_into().ok()?),
        bits: u16::from_le_bytes(buf[14..16].try_into().ok()?),
    })
}

fn finish(fmt: Option<Fmt>, data_size: Option<u64>) -> Option<WavInfo> {
    let fmt = fmt?;
    let data = data_size?;
    let rate = if fmt.byte_rate > 0 {
        fmt.byte_rate as u64
    } else if fmt.sample_rate > 0 && fmt.block_align > 0 {
        fmt.sample_rate as u64 * fmt.block_align as u64
    } else {
        0
    };
    let duration_ms = (rate > 0 && data > 0).then(|| ((data * 1000 + rate / 2) / rate) as i64);
    Some(WavInfo {
        duration_ms: duration_ms.filter(|ms| *ms > 0),
        sample_rate: (fmt.sample_rate > 0).then_some(fmt.sample_rate as i64),
        channels: (fmt.channels > 0).then_some(fmt.channels as i64),
        bit_depth: (fmt.bits > 0).then_some(fmt.bits as i64),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn duration_from_fmt_and_data() {
        let dir = std::env::temp_dir().join(format!("tunecraft-wavdur-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tone.wav");
        write_wav(&path, 4410); // 0.1 s
        let ms = wav_duration_ms(&path).unwrap();
        assert!((90..=110).contains(&ms), "got {ms}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn duration_survives_a_malformed_id3_chunk_size() {
        let dir = std::env::temp_dir().join(format!("tunecraft-wavbad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tagged.wav");
        write_wav(&path, 4410);
        let mut bytes = std::fs::read(&path).unwrap();
        // Insert an ID3 chunk whose declared size runs past the end of the file.
        let mut chunk = Vec::new();
        chunk.extend_from_slice(b"ID3 ");
        chunk.extend_from_slice(&0x00FF_FFFFu32.to_le_bytes());
        chunk.extend_from_slice(b"ID3\x03\x00\x00\x00\x00\x00\x00");
        bytes.splice(12..12, chunk);
        let riff = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&riff.to_le_bytes());
        std::fs::write(&path, bytes).unwrap();
        let ms = wav_duration_ms(&path).expect("duration from fmt/data even with a bad ID3 size");
        assert!((90..=110).contains(&ms), "got {ms}");
        std::fs::remove_dir_all(dir).ok();
    }
}
