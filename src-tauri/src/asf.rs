//! A small reader for the ASF container (Windows Media Audio, .wma and .asf files), written from
//! Microsoft's public "Advanced Systems Format (ASF) Specification" (revision 01.20.06). lofty has
//! no ASF support, so this gives the library what it needs from a WMA file:
//!
//! - tags from the Content Description Object (title, author, copyright, description, rating)
//!   and the Extended Content Description Object (the WM/... attributes), plus the Metadata and
//!   Metadata Library Objects inside the Header Extension Object, where large values such as
//!   WM/Picture live;
//! - duration from the File Properties Object, and codec, sample rate, channels, bit depth and
//!   bitrate from the audio Stream Properties Object (a WAVEFORMATEX);
//! - the position of the Data Object, whose payload is hashed for moved-file tracking, and the
//!   embedded cover picture for the album art pipeline.
//!
//! Only the header is parsed, and files are only ever opened for reading.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Header Object, as the 16 bytes it has in a file.
pub const HEADER_GUID: [u8; 16] = guid(
    0x75B22630,
    0x668E,
    0x11CF,
    [0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE, 0x6C],
);
const FILE_PROPERTIES: [u8; 16] = guid(
    0x8CABDCA1,
    0xA947,
    0x11CF,
    [0x8E, 0xE4, 0x00, 0xC0, 0x0C, 0x20, 0x53, 0x65],
);
const STREAM_PROPERTIES: [u8; 16] = guid(
    0xB7DC0791,
    0xA9B7,
    0x11CF,
    [0x8E, 0xE6, 0x00, 0xC0, 0x0C, 0x20, 0x53, 0x65],
);
const AUDIO_MEDIA: [u8; 16] = guid(
    0xF8699E40,
    0x5B4D,
    0x11CF,
    [0xA8, 0xFD, 0x00, 0x80, 0x5F, 0x5C, 0x44, 0x2B],
);
const CONTENT_DESCRIPTION: [u8; 16] = guid(
    0x75B22633,
    0x668E,
    0x11CF,
    [0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE, 0x6C],
);
const EXTENDED_CONTENT: [u8; 16] = guid(
    0xD2D0A440,
    0xE307,
    0x11D2,
    [0x97, 0xF0, 0x00, 0xA0, 0xC9, 0x5E, 0xA8, 0x50],
);
const HEADER_EXTENSION: [u8; 16] = guid(
    0x5FBF03B5,
    0xA92E,
    0x11CF,
    [0x8E, 0xE3, 0x00, 0xC0, 0x0C, 0x20, 0x53, 0x65],
);
const METADATA: [u8; 16] = guid(
    0xC5F8CBEA,
    0x5BAF,
    0x4877,
    [0x84, 0x67, 0xAA, 0x8C, 0x44, 0xFA, 0x4C, 0xCA],
);
const METADATA_LIBRARY: [u8; 16] = guid(
    0x44231C94,
    0x9498,
    0x49D1,
    [0xA1, 0x41, 0x1D, 0x13, 0x4E, 0x45, 0x7E, 0x54],
);
const DATA_OBJECT: [u8; 16] = guid(
    0x75B22636,
    0x668E,
    0x11CF,
    [0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE, 0x6C],
);
/// Content Encryption Object (ASF specification): the file's packets are encrypted.
const CONTENT_ENCRYPTION: [u8; 16] = guid(
    0x2211B3FB,
    0xBD23,
    0x11D2,
    [0xB4, 0xB7, 0x00, 0xA0, 0xC9, 0x55, 0xFC, 0x6E],
);
/// Extended Content Encryption Object (ASF specification), usually inside the Header Extension.
/// Windows Media DRM files carry this instead of, or as well as, the Content Encryption Object.
const EXTENDED_CONTENT_ENCRYPTION: [u8; 16] = guid(
    0x298AE614,
    0x2622,
    0x4C17,
    [0xB9, 0x35, 0xDA, 0xE0, 0x7E, 0xE9, 0x28, 0x9C],
);

/// Size of the header (GUID and size) every object starts with.
const OBJECT_HEADER: usize = 24;
/// The Data Object has 26 more bytes (file id, packet count, reserved) before the packets.
const DATA_FIXED: u64 = 50;
/// A header larger than this is not trusted (headers carrying cover art are a few MB at most).
const MAX_HEADER: u64 = 64 << 20;

/// A GUID in the byte order ASF files store it (the first three fields little-endian).
const fn guid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> [u8; 16] {
    let a = d1.to_le_bytes();
    let b = d2.to_le_bytes();
    let c = d3.to_le_bytes();
    [
        a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], d4[0], d4[1], d4[2], d4[3], d4[4], d4[5],
        d4[6], d4[7],
    ]
}

/// What the library needs from an ASF audio file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AsfInfo {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub genre: Option<String>,
    pub composer: Option<String>,
    pub comment: Option<String>,
    pub grouping: Option<String>,
    pub year: Option<i64>,
    pub track_no: Option<i64>,
    pub disc_no: Option<i64>,
    pub bpm: Option<i64>,
    /// 0-100 (WM/SharedUserRating mapped to 20 per star).
    pub rating: Option<i64>,
    pub duration_ms: Option<i64>,
    pub sample_rate: Option<i64>,
    pub channels: Option<i64>,
    pub bit_depth: Option<i64>,
    /// Kilobits per second.
    pub bitrate: Option<i64>,
    /// "WMA", "WMA Pro", "WMA Lossless", "WMA Voice" or "ASF" (anything else).
    pub codec: Option<String>,
    pub has_art: bool,
    /// Where the Data Object's payload (the packets) starts and how long it is.
    pub data_offset: u64,
    pub data_len: u64,
    /// The front cover (or the first picture), when asked for with read_with_picture.
    pub picture: Option<Vec<u8>>,
    /// True when the file is DRM-protected and cannot be decoded. Set when the header contains a
    /// Content Encryption or Extended Content Encryption object, or an Is_Protected attribute.
    pub drm: bool,
    /// ReplayGain tags, when the file has them.
    pub replaygain: crate::audio::replaygain::Tags,
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}
fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}
fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// UTF-16LE text up to the first NUL (or all of it).
fn utf16(b: &[u8]) -> String {
    let (pairs, _) = b.as_chunks::<2>();
    let units: Vec<u16> = pairs
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units).trim().to_string()
}

fn non_empty(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

/// One name/value attribute (from an extended content or metadata record).
struct Attr<'a> {
    name: String,
    kind: u16,
    value: &'a [u8],
}

impl Attr<'_> {
    /// The value as text; byte arrays have none.
    fn text(&self) -> Option<String> {
        match self.kind {
            0 => non_empty(utf16(self.value)),
            2 => Some(
                u32_at(self.value, 0)
                    .or_else(|| u16_at(self.value, 0).map(u32::from))?
                    .min(1)
                    .to_string(),
            ),
            3 => u32_at(self.value, 0).map(|v| v.to_string()),
            4 => u64_at(self.value, 0).map(|v| v.to_string()),
            5 => u16_at(self.value, 0).map(|v| v.to_string()),
            _ => None,
        }
    }

    /// The leading digits of the text ("7", "7/12" and "1999-05-01" give 7, 7 and 1999).
    fn number(&self) -> Option<i64> {
        let t = self.text()?;
        let digits: String = t.trim().chars().take_while(char::is_ascii_digit).collect();
        digits.parse().ok()
    }
}

/// Splits a run of objects (GUID, u64 size) into (guid, body) pairs; stops at a bad size.
fn objects(mut b: &[u8]) -> Vec<([u8; 16], &[u8])> {
    let mut out = Vec::new();
    while b.len() >= OBJECT_HEADER {
        let size = u64_at(b, 16).unwrap_or(0) as usize;
        if size < OBJECT_HEADER || size > b.len() {
            break;
        }
        out.push((b[..16].try_into().unwrap(), &b[OBJECT_HEADER..size]));
        b = &b[size..];
    }
    out
}

fn parse_extended_content<'a>(b: &'a [u8], out: &mut Vec<Attr<'a>>) {
    let Some(count) = u16_at(b, 0) else { return };
    let mut at = 2;
    for _ in 0..count {
        let Some(name_len) = u16_at(b, at).map(usize::from) else {
            return;
        };
        let Some(name) = b.get(at + 2..at + 2 + name_len) else {
            return;
        };
        at += 2 + name_len;
        let (Some(kind), Some(len)) = (u16_at(b, at), u16_at(b, at + 2).map(usize::from)) else {
            return;
        };
        let Some(value) = b.get(at + 4..at + 4 + len) else {
            return;
        };
        at += 4 + len;
        out.push(Attr {
            name: utf16(name),
            kind,
            value,
        });
    }
}

/// Metadata Object and Metadata Library Object share one record layout.
fn parse_metadata<'a>(b: &'a [u8], out: &mut Vec<Attr<'a>>) {
    let Some(count) = u16_at(b, 0) else { return };
    let mut at = 2;
    for _ in 0..count {
        let (Some(name_len), Some(kind), Some(len)) = (
            u16_at(b, at + 4).map(usize::from),
            u16_at(b, at + 6),
            u32_at(b, at + 8).map(|l| l as usize),
        ) else {
            return;
        };
        let Some(name) = b.get(at + 12..at + 12 + name_len) else {
            return;
        };
        let Some(value) = b.get(at + 12 + name_len..at + 12 + name_len + len) else {
            return;
        };
        at += 12 + name_len + len;
        out.push(Attr {
            name: utf16(name),
            kind,
            value,
        });
    }
}

fn parse_content_description(b: &[u8]) -> [Option<String>; 5] {
    let mut lens = [0usize; 5];
    for (i, l) in lens.iter_mut().enumerate() {
        *l = u16_at(b, i * 2).map_or(0, usize::from);
    }
    let mut out: [Option<String>; 5] = Default::default();
    let mut at = 10;
    for (i, l) in lens.iter().enumerate() {
        if let Some(s) = b.get(at..at + l) {
            out[i] = non_empty(utf16(s));
        }
        at += l;
    }
    out
}

/// WM/SharedUserRating: 0 unrated, then 1, 25, 50, 75 and 99 for one to five stars.
fn rating_from_shared(v: i64) -> Option<i64> {
    match v {
        i64::MIN..=0 => None,
        1..=12 => Some(20),
        13..=37 => Some(40),
        38..=62 => Some(60),
        63..=87 => Some(80),
        _ => Some(100),
    }
}

/// The picture inside a WM/Picture value: type, size, UTF-16 MIME type and description (each
/// NUL-terminated), then the image bytes. Returns (picture type, bytes).
fn parse_picture(v: &[u8]) -> Option<(u8, &[u8])> {
    let kind = *v.first()?;
    let len = u32_at(v, 1)? as usize;
    let mut at = 5;
    for _ in 0..2 {
        loop {
            let unit = u16_at(v, at)?;
            at += 2;
            if unit == 0 {
                break;
            }
        }
    }
    let data = v.get(at..at + len).or_else(|| v.get(at..))?;
    (!data.is_empty()).then_some((kind, data))
}

fn codec_name(format_tag: u16) -> &'static str {
    match format_tag {
        0x0162 => "WMA Pro",
        0x0163 => "WMA Lossless",
        0x000A | 0x0160 | 0x0161 => "WMA",
        0x0164 => "WMA Voice",
        _ => "ASF",
    }
}

/// Reads the header of an ASF file. Err when it is not one.
pub fn read(path: &Path) -> Result<AsfInfo, String> {
    read_inner(path, false)
}

/// Like read, and also returns the best embedded picture.
pub fn read_with_picture(path: &Path) -> Result<AsfInfo, String> {
    read_inner(path, true)
}

fn read_inner(path: &Path, want_picture: bool) -> Result<AsfInfo, String> {
    let mut f = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let file_len = f.metadata().map_err(|e| e.to_string())?.len();
    let mut head = [0u8; 30];
    f.read_exact(&mut head)
        .map_err(|_| "too short to be an ASF file".to_string())?;
    if head[..16] != HEADER_GUID {
        return Err("not an ASF file".into());
    }
    let header_size = u64_at(&head, 16).unwrap_or(0);
    if !(30..=MAX_HEADER).contains(&header_size) || header_size > file_len {
        return Err("damaged ASF header".into());
    }
    let mut body = vec![0u8; (header_size - 30) as usize];
    f.read_exact(&mut body)
        .map_err(|_| "damaged ASF header".to_string())?;
    // The header body starts after the object count (u32) and two reserved bytes.
    let mut info = parse_header(body.get(0..).unwrap_or(&[]), want_picture);

    // The Data Object normally follows the header immediately; walk top-level objects if not.
    let mut at = header_size;
    let mut hdr = [0u8; OBJECT_HEADER];
    while at + (OBJECT_HEADER as u64) <= file_len {
        f.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
        if f.read_exact(&mut hdr).is_err() {
            break;
        }
        let size = u64_at(&hdr, 16).unwrap_or(0);
        if size < OBJECT_HEADER as u64 {
            break;
        }
        if hdr[..16] == DATA_OBJECT {
            let end = (at + size).min(file_len);
            info.data_offset = at + DATA_FIXED;
            info.data_len = end.saturating_sub(info.data_offset);
            break;
        }
        at += size;
    }
    if info.data_offset == 0 {
        return Err("no data object".into());
    }
    if info.bitrate.is_none()
        && let Some(ms) = info.duration_ms.filter(|&d| d > 0)
    {
        info.bitrate = Some((info.data_len as f64 * 8.0 / ms as f64).round() as i64);
    }
    Ok(info)
}

/// Fills an AsfInfo from the body of the Header Object (everything after its 30 bytes: object
/// count and reserved bytes are part of the 30, so this is the run of child objects).
fn parse_header(body: &[u8], want_picture: bool) -> AsfInfo {
    let mut info = AsfInfo::default();
    let mut attrs: Vec<Attr> = Vec::new();
    let mut content: [Option<String>; 5] = Default::default();
    let mut preroll_ms = 0u64;
    let mut play_100ns = 0u64;
    let mut stack = objects(body);
    let mut i = 0;
    while i < stack.len() {
        let (id, b) = stack[i];
        i += 1;
        if id == FILE_PROPERTIES {
            play_100ns = u64_at(b, 40).unwrap_or(0);
            preroll_ms = u64_at(b, 56).unwrap_or(0);
        } else if id == STREAM_PROPERTIES {
            if b.get(..16) == Some(&AUDIO_MEDIA[..]) && info.sample_rate.is_none() {
                let type_len = u32_at(b, 40).unwrap_or(0) as usize;
                if let Some(w) = b.get(54..54 + type_len)
                    && w.len() >= 16
                {
                    let tag = u16_at(w, 0).unwrap_or(0);
                    info.codec = Some(codec_name(tag).to_string());
                    info.channels = u16_at(w, 2).map(i64::from);
                    info.sample_rate = u32_at(w, 4).map(i64::from);
                    info.bitrate = u32_at(w, 8).map(|b| (i64::from(b) * 8 + 500) / 1000);
                    info.bit_depth = u16_at(w, 14).map(i64::from).filter(|&b| b > 0);
                }
            }
        } else if id == CONTENT_DESCRIPTION {
            content = parse_content_description(b);
        } else if id == EXTENDED_CONTENT {
            parse_extended_content(b, &mut attrs);
        } else if id == HEADER_EXTENSION {
            // 16 reserved GUID bytes, 2 reserved, then a u32 size and the nested objects.
            if let Some(size) = u32_at(b, 18).map(|s| s as usize)
                && let Some(inner) = b.get(22..22 + size)
            {
                stack.extend(objects(inner));
            }
        } else if id == METADATA || id == METADATA_LIBRARY {
            parse_metadata(b, &mut attrs);
        } else if id == CONTENT_ENCRYPTION || id == EXTENDED_CONTENT_ENCRYPTION {
            info.drm = true;
        }
    }

    let get = |name: &str| attrs.iter().find(|a| a.name.eq_ignore_ascii_case(name));
    let text = |name: &str| get(name).and_then(Attr::text);
    info.title = content[0].clone();
    info.artist = content[1].clone().or_else(|| text("Author"));
    info.comment = content[3].clone().or_else(|| text("Description"));
    info.album = text("WM/AlbumTitle");
    info.album_artist = text("WM/AlbumArtist");
    info.genre = text("WM/Genre");
    info.composer = text("WM/Composer");
    info.grouping = text("WM/ContentGroupDescription");
    // FFmpeg's muxer writes the year as a plain "date" attribute; Windows tools write WM/Year.
    info.year = get("WM/Year")
        .or_else(|| get("date"))
        .or_else(|| get("year"))
        .and_then(Attr::number)
        .filter(|&y| y > 0);
    info.track_no = get("WM/TrackNumber")
        .and_then(Attr::number)
        .or_else(|| get("WM/Track").and_then(Attr::number).map(|t| t + 1))
        .filter(|&t| t > 0);
    info.disc_no = get("WM/PartOfSet")
        .and_then(Attr::number)
        .filter(|&d| d > 0);
    info.bpm = get("WM/BeatsPerMinute")
        .and_then(Attr::number)
        .filter(|&b| b > 0);
    info.rating = get("WM/SharedUserRating")
        .and_then(Attr::number)
        .and_then(rating_from_shared);
    // Windows Media writes Is_Protected (a boolean) on DRM files that may omit the encryption
    // objects above. "1" and "true" both count; "0" does not.
    if !info.drm && protected_attribute(&attrs) {
        info.drm = true;
    }
    let rg_pairs: Vec<(String, String)> = attrs
        .iter()
        .filter_map(|a| a.text().map(|v| (a.name.clone(), v)))
        .collect();
    info.replaygain =
        crate::audio::replaygain::from_map(rg_pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())));

    let mut best: Option<(u8, &[u8])> = None;
    for a in attrs
        .iter()
        .filter(|a| a.name.eq_ignore_ascii_case("WM/Picture") && a.kind == 1)
    {
        if let Some((kind, data)) = parse_picture(a.value) {
            info.has_art = true;
            if best.is_none_or(|(k, _)| kind == 3 && k != 3) {
                best = Some((kind, data));
            }
        }
    }
    if want_picture {
        info.picture = best.map(|(_, d)| d.to_vec());
    }

    let play_ms = play_100ns / 10_000;
    if play_ms > 0 {
        info.duration_ms = Some(play_ms.saturating_sub(preroll_ms) as i64);
    }
    info
}

/// True when the named attribute says the file is protected.
fn protected_attribute(attrs: &[Attr<'_>]) -> bool {
    attrs.iter().any(|a| {
        (a.name.eq_ignore_ascii_case("Is_Protected")
            || a.name.eq_ignore_ascii_case("WM/Is_Protected"))
            && a.text()
                .is_some_and(|t| t == "1" || t.eq_ignore_ascii_case("true"))
    })
}

/// True when the file is a DRM-protected WMA/ASF. A file that is not ASF, or that cannot be
/// read, is not reported as protected (playback then fails for the ordinary reason).
pub fn is_drm_protected(path: &Path) -> bool {
    read(path).is_ok_and(|info| info.drm)
}

/// The embedded picture of an ASF file (front cover preferred).
pub fn picture(path: &Path) -> Option<Vec<u8>> {
    read_with_picture(path).ok()?.picture
}

/// True when a file starts with the ASF header GUID.
pub fn is_asf(first_bytes: &[u8]) -> bool {
    first_bytes.len() >= 16 && first_bytes[..16] == HEADER_GUID
}

/// Calls "each" with the payload of the Data Object (the packets, without any tags) in pieces.
pub fn for_each_payload_chunk(path: &Path, mut each: impl FnMut(&[u8])) -> Result<(), String> {
    let info = read(path)?;
    let mut f = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    f.seek(SeekFrom::Start(info.data_offset))
        .map_err(|e| e.to_string())?;
    let mut left = info.data_len;
    let mut buf = vec![0u8; 1 << 20];
    while left > 0 {
        let want = left.min(buf.len() as u64) as usize;
        let n = f.read(&mut buf[..want]).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        each(&buf[..n]);
        left -= n as u64;
    }
    Ok(())
}

/// Builds small synthetic ASF files for tests (here and in the hash and library tests).
#[cfg(test)]
pub mod testing {
    use super::*;

    pub fn utf16z(s: &str) -> Vec<u8> {
        s.encode_utf16()
            .chain(std::iter::once(0))
            .flat_map(u16::to_le_bytes)
            .collect()
    }

    pub fn object(id: [u8; 16], body: &[u8]) -> Vec<u8> {
        let mut o = id.to_vec();
        o.extend_from_slice(&((body.len() + OBJECT_HEADER) as u64).to_le_bytes());
        o.extend_from_slice(body);
        o
    }

    /// A WMA-like file: File Properties, one audio stream, tags and a data object of "packets".
    pub struct Builder {
        pub title: &'static str,
        pub artist: &'static str,
        pub album: &'static str,
        pub extra: Vec<(&'static str, u16, Vec<u8>)>,
        pub library: Vec<(&'static str, u16, Vec<u8>)>,
        pub format_tag: u16,
        pub packets: Vec<u8>,
        /// Insert a Content Encryption Object (the file is DRM-protected).
        pub content_encryption: bool,
        /// Insert an Extended Content Encryption Object inside the Header Extension.
        pub extended_encryption: bool,
    }

    impl Default for Builder {
        fn default() -> Self {
            Self {
                title: "A Title",
                artist: "An Artist",
                album: "An Album",
                extra: Vec::new(),
                library: Vec::new(),
                format_tag: 0x0161,
                packets: (0..4000u32).map(|i| (i * 31 % 251) as u8).collect(),
                content_encryption: false,
                extended_encryption: false,
            }
        }
    }

    impl Builder {
        pub fn build(&self) -> Vec<u8> {
            let mut fp = vec![0u8; 80];
            fp[40..48].copy_from_slice(&(125_000_000u64).to_le_bytes()); // play duration: 12.5 s
            fp[56..64].copy_from_slice(&(2500u64).to_le_bytes()); // preroll 2.5 s
            let mut sp = Vec::new();
            sp.extend_from_slice(&AUDIO_MEDIA);
            sp.extend_from_slice(&[0u8; 16]); // error correction type
            sp.extend_from_slice(&0u64.to_le_bytes()); // time offset
            sp.extend_from_slice(&18u32.to_le_bytes()); // type-specific length
            sp.extend_from_slice(&0u32.to_le_bytes()); // error correction length
            sp.extend_from_slice(&1u16.to_le_bytes()); // flags: stream 1
            sp.extend_from_slice(&0u32.to_le_bytes()); // reserved
            sp.extend_from_slice(&self.format_tag.to_le_bytes());
            sp.extend_from_slice(&2u16.to_le_bytes()); // channels
            sp.extend_from_slice(&44100u32.to_le_bytes());
            sp.extend_from_slice(&16000u32.to_le_bytes()); // bytes per second = 128 kbps
            sp.extend_from_slice(&4u16.to_le_bytes());
            sp.extend_from_slice(&16u16.to_le_bytes());
            sp.extend_from_slice(&0u16.to_le_bytes());

            let mut cd = Vec::new();
            let strs = [self.title, self.artist, "", "", ""]
                .map(|s| if s.is_empty() { Vec::new() } else { utf16z(s) });
            for s in &strs {
                cd.extend_from_slice(&(s.len() as u16).to_le_bytes());
            }
            for s in &strs {
                cd.extend_from_slice(s);
            }

            let mut ec = Vec::new();
            let mut attrs: Vec<(&str, u16, Vec<u8>)> =
                vec![("WM/AlbumTitle", 0, utf16z(self.album))];
            attrs.extend(self.extra.iter().map(|(n, t, v)| (*n, *t, v.clone())));
            ec.extend_from_slice(&(attrs.len() as u16).to_le_bytes());
            for (name, kind, value) in &attrs {
                let n = utf16z(name);
                ec.extend_from_slice(&(n.len() as u16).to_le_bytes());
                ec.extend_from_slice(&n);
                ec.extend_from_slice(&kind.to_le_bytes());
                ec.extend_from_slice(&(value.len() as u16).to_le_bytes());
                ec.extend_from_slice(value);
            }

            let mut ml = Vec::new();
            ml.extend_from_slice(&(self.library.len() as u16).to_le_bytes());
            for (name, kind, value) in &self.library {
                let n = utf16z(name);
                ml.extend_from_slice(&0u16.to_le_bytes()); // language index
                ml.extend_from_slice(&0u16.to_le_bytes()); // stream
                ml.extend_from_slice(&(n.len() as u16).to_le_bytes());
                ml.extend_from_slice(&kind.to_le_bytes());
                ml.extend_from_slice(&(value.len() as u32).to_le_bytes());
                ml.extend_from_slice(&n);
                ml.extend_from_slice(value);
            }
            let mut nested = object(METADATA_LIBRARY, &ml);
            if self.extended_encryption {
                nested.extend(object(EXTENDED_CONTENT_ENCRYPTION, &[]));
            }
            let mut he = vec![0u8; 16]; // reserved GUID
            he.extend_from_slice(&6u16.to_le_bytes());
            he.extend_from_slice(&(nested.len() as u32).to_le_bytes());
            he.extend_from_slice(&nested);

            let mut count = 5u32;
            let mut encrypted = Vec::new();
            if self.content_encryption {
                encrypted.extend(object(CONTENT_ENCRYPTION, &[]));
                count += 1;
            }
            let mut header_body = count.to_le_bytes().to_vec(); // object count
            header_body.extend_from_slice(&[1, 2]); // reserved
            header_body.extend(object(FILE_PROPERTIES, &fp));
            header_body.extend(object(STREAM_PROPERTIES, &sp));
            header_body.extend(object(CONTENT_DESCRIPTION, &cd));
            header_body.extend(object(EXTENDED_CONTENT, &ec));
            header_body.extend(object(HEADER_EXTENSION, &he));
            header_body.extend(encrypted);
            let mut file = object(HEADER_GUID, &header_body);
            let mut data = vec![0u8; 26];
            data.extend_from_slice(&self.packets);
            file.extend(object(DATA_OBJECT, &data));
            file
        }
    }

    pub fn picture_value(kind: u8, image: &[u8]) -> Vec<u8> {
        let mut v = vec![kind];
        v.extend_from_slice(&(image.len() as u32).to_le_bytes());
        v.extend(utf16z("image/jpeg"));
        v.extend(utf16z("front"));
        v.extend_from_slice(image);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    fn write(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("tunecraft-asf-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn reads_tags_stream_properties_and_duration() {
        let jpeg = [0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3, 4];
        let b = Builder {
            extra: vec![
                ("WM/AlbumArtist", 0, utf16z("The Band")),
                ("WM/TrackNumber", 0, utf16z("7")),
                ("WM/Year", 0, utf16z("1999-05-01")),
                ("WM/Genre", 0, utf16z("Rock")),
                ("WM/Composer", 0, utf16z("Some Composer")),
                ("WM/PartOfSet", 0, utf16z("2/3")),
                ("WM/BeatsPerMinute", 3, 120u32.to_le_bytes().to_vec()),
                ("WM/SharedUserRating", 3, 75u32.to_le_bytes().to_vec()),
            ],
            library: vec![("WM/Picture", 1, picture_value(3, &jpeg))],
            format_tag: 0x0163,
            ..Builder::default()
        };
        let p = write("tags.wma", &b.build());
        let i = read_with_picture(&p).unwrap();
        assert_eq!(i.title.as_deref(), Some("A Title"));
        assert_eq!(i.artist.as_deref(), Some("An Artist"));
        assert_eq!(i.album.as_deref(), Some("An Album"));
        assert_eq!(i.album_artist.as_deref(), Some("The Band"));
        assert_eq!(
            (i.track_no, i.disc_no, i.year, i.bpm),
            (Some(7), Some(2), Some(1999), Some(120))
        );
        assert_eq!(i.genre.as_deref(), Some("Rock"));
        assert_eq!(i.composer.as_deref(), Some("Some Composer"));
        assert_eq!(i.rating, Some(80));
        assert_eq!(
            i.duration_ms,
            Some(10_000),
            "12.5 s play duration minus 2.5 s preroll"
        );
        assert_eq!(
            (i.sample_rate, i.channels, i.bit_depth, i.bitrate),
            (Some(44100), Some(2), Some(16), Some(128))
        );
        assert_eq!(i.codec.as_deref(), Some("WMA Lossless"));
        assert!(i.has_art);
        assert_eq!(i.picture.as_deref(), Some(&jpeg[..]));
        assert_eq!(i.data_len, 4000, "the data object payload is the packets");
        assert_eq!(picture(&p).as_deref(), Some(&jpeg[..]));
        assert!(
            read(&p).unwrap().picture.is_none(),
            "no picture unless asked for"
        );
    }

    /// The fixture was written by FFmpeg's ASF muxer, so this covers a real file, not just ours.
    #[test]
    fn reads_a_real_file_written_by_ffmpeg() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tone.wma");
        let i = read(&p).unwrap();
        assert_eq!(i.title.as_deref(), Some("Test Tone"));
        assert_eq!(
            (
                i.artist.as_deref(),
                i.album.as_deref(),
                i.album_artist.as_deref()
            ),
            (Some("TuneCraft"), Some("Fixtures"), Some("TuneCraft Band"))
        );
        assert_eq!(
            (i.genre.as_deref(), i.year, i.track_no),
            (Some("Test"), Some(2026), Some(3))
        );
        assert_eq!(
            (i.sample_rate, i.channels, i.codec.as_deref()),
            (Some(22050), Some(1), Some("WMA"))
        );
        assert!(
            i.duration_ms.is_some_and(|d| (500..700).contains(&d)),
            "{:?}",
            i.duration_ms
        );
        assert!(!i.has_art && i.data_len > 1000);
    }

    #[test]
    fn plain_files_and_bad_files() {
        let p = write("plain.wma", &Builder::default().build());
        let i = read(&p).unwrap();
        assert_eq!(
            (i.codec.as_deref(), i.has_art, i.rating, i.track_no, i.drm),
            (Some("WMA"), false, None, None, false)
        );
        assert!(!is_drm_protected(&p));
        assert!(
            read(&write(
                "junk.wma",
                b"RIFF not asf at all, just some bytes here"
            ))
            .is_err()
        );
        let b = Builder::default().build();
        assert!(
            read(&write("cut.wma", &b[..60])).is_err(),
            "cut inside the header"
        );
        let mut no_data = b.clone();
        let header = u64::from_le_bytes(no_data[16..24].try_into().unwrap()) as usize;
        no_data.truncate(header);
        assert!(
            read(&write("nodata.wma", &no_data)).is_err(),
            "header without a data object"
        );
        assert!(is_asf(&b) && !is_asf(b"RIFF"));
        assert!(!is_drm_protected(&write(
            "not-asf.wma",
            b"this is not an asf file"
        )));
    }

    #[test]
    fn drm_protection_is_detected_and_a_clear_flag_is_not() {
        let content = Builder {
            content_encryption: true,
            ..Builder::default()
        };
        let p = write("content-enc.wma", &content.build());
        assert!(read(&p).unwrap().drm && is_drm_protected(&p));

        let extended = Builder {
            extended_encryption: true,
            ..Builder::default()
        };
        let p = write("ext-enc.wma", &extended.build());
        assert!(read(&p).unwrap().drm, "extended encryption object");

        let flag = Builder {
            extra: vec![("Is_Protected", 2, 1u32.to_le_bytes().to_vec())],
            ..Builder::default()
        };
        assert!(read(&write("flag.wma", &flag.build())).unwrap().drm);

        let clear = Builder {
            extra: vec![("Is_Protected", 2, 0u32.to_le_bytes().to_vec())],
            ..Builder::default()
        };
        assert!(
            !read(&write("clear.wma", &clear.build())).unwrap().drm,
            "Is_Protected = 0 is not DRM"
        );
    }

    #[test]
    fn rating_scale_and_picture_choice() {
        assert_eq!(
            [0, 1, 25, 50, 75, 99].map(rating_from_shared),
            [None, Some(20), Some(40), Some(60), Some(80), Some(100)]
        );
        let back = picture_value(4, &[1, 2, 3]);
        let front = picture_value(3, &[9, 9, 9, 9]);
        let b = Builder {
            library: vec![("WM/Picture", 1, back), ("WM/Picture", 1, front)],
            ..Builder::default()
        };
        let p = write("pics.wma", &b.build());
        assert_eq!(
            picture(&p).as_deref(),
            Some(&[9u8, 9, 9, 9][..]),
            "front cover wins over the first picture"
        );
    }

    #[test]
    fn payload_chunks_are_the_packets_only() {
        let a = Builder::default();
        let b = Builder {
            title: "Changed title",
            extra: vec![("WM/Genre", 0, utf16z("Jazz"))],
            ..Builder::default()
        };
        let (pa, pb) = (write("a.wma", &a.build()), write("b.wma", &b.build()));
        let collect = |p: &Path| {
            let mut v = Vec::new();
            for_each_payload_chunk(p, |c| v.extend_from_slice(c)).unwrap();
            v
        };
        assert_eq!(collect(&pa), a.packets);
        assert_eq!(
            collect(&pa),
            collect(&pb),
            "tags are not part of the payload"
        );
    }
}
