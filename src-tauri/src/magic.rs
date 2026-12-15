//! Container detection from a file's contents.
//!
//! The scan used to trust the file extension. A `.wma` that is really a WAV, or a `.wav` that is
//! really an MP3, was handed to the wrong reader and dropped. This module looks at the leading
//! bytes (skipping a prepended ID3v2 tag) and names the container actually in the file. It only
//! reads a header. It never writes.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::asf;

/// A container recognised from magic bytes. Not all of these can be played.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Container {
    Mpeg,
    Mp4,
    Aac,
    Flac,
    Ogg,
    Wav,
    Aiff,
    Caf,
    /// Matroska, WebM or MKA. The header is the same; the extension tells them apart.
    Mkv,
    Asf,
    /// Monkey's Audio. Recognised so it can be reported, not played.
    Ape,
    /// Sun/NeXT AU. Recognised so it can be reported, not played.
    Au,
}

impl Container {
    /// Short name for messages ("MP3", "WAV", ...).
    pub fn label(self) -> &'static str {
        match self {
            Self::Mpeg => "MP3",
            Self::Mp4 => "M4A",
            Self::Aac => "AAC",
            Self::Flac => "FLAC",
            Self::Ogg => "Ogg",
            Self::Wav => "WAV",
            Self::Aiff => "AIFF",
            Self::Caf => "CAF",
            Self::Mkv => "Matroska",
            Self::Asf => "WMA",
            Self::Ape => "Monkey's Audio",
            Self::Au => "AU",
        }
    }

    /// Symphonia/lofty hint extension for this container.
    pub fn hint_ext(self) -> &'static str {
        match self {
            Self::Mpeg => "mp3",
            Self::Mp4 => "m4a",
            Self::Aac => "aac",
            Self::Flac => "flac",
            Self::Ogg => "ogg",
            Self::Wav => "wav",
            Self::Aiff => "aiff",
            Self::Caf => "caf",
            Self::Mkv => "mkv",
            Self::Asf => "wma",
            Self::Ape => "ape",
            Self::Au => "au",
        }
    }

    /// TuneCraft can index and play this container (CAF and Matroska by file name; WMA when the
    /// header can be read). Monkey's Audio and AU cannot.
    pub fn playable(self) -> bool {
        !matches!(self, Self::Ape | Self::Au)
    }

    /// lofty has no tag reader for these. They are indexed from the file name.
    pub fn name_only(self) -> bool {
        matches!(self, Self::Caf | Self::Mkv)
    }

    /// The lofty file type to force, when lofty can read this container. Ogg is left unset so
    /// lofty can tell Vorbis from Opus. CAF, Matroska, WMA, APE and AU are not lofty types here.
    pub fn lofty_type(self) -> Option<lofty::file::FileType> {
        use lofty::file::FileType;
        Some(match self {
            Self::Mpeg => FileType::Mpeg,
            Self::Mp4 => FileType::Mp4,
            Self::Aac => FileType::Aac,
            Self::Flac => FileType::Flac,
            Self::Wav => FileType::Wav,
            Self::Aiff => FileType::Aiff,
            Self::Ogg | Self::Caf | Self::Mkv | Self::Asf | Self::Ape | Self::Au => return None,
        })
    }
}

/// The container a file extension claims, for the extensions the scanner knows.
pub fn from_extension(ext: &str) -> Option<Container> {
    Some(match ext {
        "mp3" => Container::Mpeg,
        "m4a" | "mp4" | "m4b" => Container::Mp4,
        "aac" => Container::Aac,
        "flac" => Container::Flac,
        "ogg" | "oga" => Container::Ogg,
        "wav" => Container::Wav,
        "aif" | "aiff" | "aifc" => Container::Aiff,
        "caf" => Container::Caf,
        "mka" | "mkv" | "webm" => Container::Mkv,
        "wma" | "asf" => Container::Asf,
        "ape" => Container::Ape,
        "au" => Container::Au,
        _ => return None,
    })
}

/// The container at the start of `bytes` (no ID3 skip; [`sniff`] does that).
pub fn sniff_header(bytes: &[u8]) -> Option<Container> {
    if asf::is_asf(bytes) {
        return Some(Container::Asf);
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        return Some(Container::Wav);
    }
    if bytes.len() >= 12
        && &bytes[..4] == b"FORM"
        && (&bytes[8..12] == b"AIFF" || &bytes[8..12] == b"AIFC")
    {
        return Some(Container::Aiff);
    }
    if bytes.len() >= 8 && &bytes[4..8] == b"ftyp" {
        return Some(Container::Mp4);
    }
    if bytes.starts_with(b"fLaC") {
        return Some(Container::Flac);
    }
    if bytes.starts_with(b"OggS") {
        return Some(Container::Ogg);
    }
    if bytes.starts_with(b"caff") {
        return Some(Container::Caf);
    }
    if bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        return Some(Container::Mkv);
    }
    if bytes.starts_with(b"MAC ") {
        return Some(Container::Ape);
    }
    if bytes.starts_with(b".snd") || bytes.starts_with(b"dns.") {
        return Some(Container::Au);
    }
    if bytes.len() >= 2
        && let Some(kind) = mpeg_or_aac(bytes[0], bytes[1])
    {
        return Some(kind);
    }
    None
}

/// MPEG audio (any layer) versus AAC in an ADTS stream. Both start with an 11- or 12-bit sync.
fn mpeg_or_aac(b0: u8, b1: u8) -> Option<Container> {
    if b0 != 0xFF || b1 & 0xE0 != 0xE0 {
        return None;
    }
    // Layer bits: 01 layer III, 10 layer II, 11 layer I. 00 is reserved in MPEG audio and is
    // what ADTS uses, so a .aac file is not mistaken for an MP3.
    let layer = (b1 >> 1) & 0x03;
    if layer == 0 {
        if b1 & 0xF0 == 0xF0 {
            return Some(Container::Aac);
        }
        return None;
    }
    Some(Container::Mpeg)
}

/// ID3v2 tag size is a 28-bit synchsafe integer.
fn synchsafe(b: &[u8]) -> Option<u64> {
    if b.len() < 4 || b[..4].iter().any(|x| x & 0x80 != 0) {
        return None;
    }
    Some(
        (u64::from(b[0]) << 21)
            | (u64::from(b[1]) << 14)
            | (u64::from(b[2]) << 7)
            | u64::from(b[3]),
    )
}

/// The container in `path`, skipping a prepended ID3v2 tag so a tagged WAV is still a WAV.
/// None when the file cannot be opened or the bytes match nothing we know.
pub fn sniff(path: &Path) -> Option<Container> {
    let mut file = File::open(path).ok()?;
    let mut buf = [0u8; 16];
    let n = file.read(&mut buf).ok()?;
    if n >= 10 && &buf[..3] == b"ID3" {
        let size = synchsafe(&buf[6..10])?;
        let footer = if buf[5] & 0x10 != 0 { 10 } else { 0 };
        let skip = 10 + size + footer;
        // A pathological tag size is treated as MP3 (ID3 lives on MPEG files) rather than
        // seeking gigabytes into a damaged header.
        if skip > 32 * 1024 * 1024 {
            return Some(Container::Mpeg);
        }
        file.seek(SeekFrom::Start(skip)).ok()?;
        let n = file.read(&mut buf).ok()?;
        if n >= 3 && &buf[..3] == b"ID3" {
            return Some(Container::Mpeg);
        }
        return sniff_header(&buf[..n]);
    }
    sniff_header(&buf[..n])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_name_the_container() {
        assert_eq!(sniff_header(b"fLaC........"), Some(Container::Flac));
        assert_eq!(sniff_header(b"OggS........"), Some(Container::Ogg));
        assert_eq!(sniff_header(b".snd........"), Some(Container::Au));
        assert_eq!(sniff_header(b"MAC ........"), Some(Container::Ape));
        assert_eq!(sniff_header(b"caff........"), Some(Container::Caf));
        assert_eq!(
            sniff_header(&[0x1A, 0x45, 0xDF, 0xA3, 0, 0, 0, 0]),
            Some(Container::Mkv)
        );
        let mut wav = b"RIFF....WAVE".to_vec();
        wav.extend_from_slice(&[0; 4]);
        assert_eq!(sniff_header(&wav), Some(Container::Wav));
        assert_eq!(sniff_header(b"\0\0\0\x14ftypM4A "), Some(Container::Mp4));
        assert_eq!(
            sniff_header(&[0xFF, 0xFB, 0x90, 0x00]),
            Some(Container::Mpeg)
        );
        assert_eq!(
            sniff_header(&[0xFF, 0xF1, 0x50, 0x80]),
            Some(Container::Aac)
        );
        assert_eq!(sniff_header(b"not audio"), None);
        assert_eq!(from_extension("wma"), Some(Container::Asf));
        assert_eq!(from_extension("mp3"), Some(Container::Mpeg));
    }

    #[test]
    fn a_prepended_id3_tag_does_not_hide_the_wav() {
        let dir = std::env::temp_dir().join(format!("tunecraft-magic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tagged.wav");
        // ID3v2.3 header, empty body (synchsafe size 0), then a WAV.
        let mut bytes = b"ID3\x03\x00\x00\x00\x00\x00\x00".to_vec();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&36u32.to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(sniff(&path), Some(Container::Wav));
        std::fs::remove_dir_all(dir).ok();
    }
}
