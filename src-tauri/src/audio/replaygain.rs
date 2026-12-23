//! ReplayGain: read loudness tags, turn them into a linear gain, and keep peaks from clipping.
//!
//! Tags are read from the file (never written). Track/album gain is in dB; peaks are linear
//! sample values (1.0 = full scale). Opus `R128_*` gains are Q7.8 integers referenced to
//! −23 LUFS; ReplayGain is referenced to −18 LUFS, so 5 dB is added after dividing by 256.

use std::path::Path;

use lofty::file::TaggedFileExt;
use lofty::probe::Probe;
use lofty::tag::{ItemKey, Tag};

/// How ReplayGain is applied during playback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Off,
    Track,
    Album,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Track => "track",
            Self::Album => "album",
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "off" => Ok(Self::Off),
            "track" => Ok(Self::Track),
            "album" => Ok(Self::Album),
            _ => Err("replayGain must be off, track or album".into()),
        }
    }
}

/// ReplayGain values stored for one file. Gains are dB; peaks are linear.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Tags {
    pub track_gain: Option<f32>,
    pub track_peak: Option<f32>,
    pub album_gain: Option<f32>,
    pub album_peak: Option<f32>,
}

/// Playback settings: mode plus a pre-amp in dB (added before peak limiting).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    pub mode: Mode,
    pub preamp_db: f32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mode: Mode::Off,
            preamp_db: 0.0,
        }
    }
}

impl Config {
    /// Linear gain for these tags. 1.0 means no change.
    pub fn linear_gain(self, tags: &Tags) -> f32 {
        if self.mode == Mode::Off {
            return 1.0;
        }
        let (gain, peak) = match self.mode {
            Mode::Album => (
                tags.album_gain.or(tags.track_gain),
                tags.album_peak.or(tags.track_peak),
            ),
            _ => (
                tags.track_gain.or(tags.album_gain),
                tags.track_peak.or(tags.album_peak),
            ),
        };
        linear_gain(gain.unwrap_or(0.0), peak, self.preamp_db)
    }
}

/// Parses a ReplayGain gain string such as `"-6.50 dB"` or `"+1.2"`.
pub fn parse_gain(s: &str) -> Option<f32> {
    let t = s.trim();
    let t = t
        .strip_suffix("dB")
        .or_else(|| t.strip_suffix("db"))
        .or_else(|| t.strip_suffix("DB"))
        .unwrap_or(t)
        .trim();
    t.parse::<f32>().ok().filter(|v| v.is_finite())
}

/// Parses a peak string such as `"0.988831"` or `"1.0"`.
pub fn parse_peak(s: &str) -> Option<f32> {
    s.trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
}

/// Opus R128 gain is a Q7.8 integer (dB × 256) at −23 LUFS. Convert to ReplayGain dB (−18 LUFS).
pub fn r128_to_db(q78: f32) -> f32 {
    q78 / 256.0 + 5.0
}

/// `10^((gain_db + preamp) / 20)`, reduced so `gain * peak` does not exceed 1.0 when a peak is known.
pub fn linear_gain(gain_db: f32, peak: Option<f32>, preamp_db: f32) -> f32 {
    let db = gain_db + preamp_db;
    let mut g = 10f32.powf(db / 20.0);
    if !g.is_finite() || g < 0.0 {
        return 1.0;
    }
    if let Some(p) = peak
        && p > 0.0
        && g * p > 1.0
    {
        g = 1.0 / p;
    }
    g
}

/// Multiplies interleaved samples by `gain` and clamps to [−1, 1] so integer output cannot wrap.
pub fn apply(samples: &mut [f32], gain: f32) {
    if (gain - 1.0).abs() < 1e-8 {
        return;
    }
    for s in samples {
        *s = (*s * gain).clamp(-1.0, 1.0);
    }
}

/// Reads ReplayGain (and Opus R128) tags from a file. Missing or unreadable tags give defaults.
pub fn read_file(path: &Path) -> Tags {
    if let Ok(info) = crate::asf::read(path)
        && info.replaygain != Tags::default()
    {
        return info.replaygain;
    }
    let Ok(tagged) = Probe::open(path).and_then(|p| p.read()) else {
        return Tags::default();
    };
    tagged
        .primary_tag()
        .or_else(|| tagged.first_tag())
        .map(from_lofty)
        .unwrap_or_default()
}

/// Pulls ReplayGain values out of a lofty tag (ID3 TXXX, Vorbis comments, MP4 freeform).
pub fn from_lofty(tag: &Tag) -> Tags {
    let text = |k: ItemKey| {
        tag.get_string(k)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    let mut tags = Tags {
        track_gain: text(ItemKey::ReplayGainTrackGain).and_then(|s| parse_gain(&s)),
        track_peak: text(ItemKey::ReplayGainTrackPeak).and_then(|s| parse_peak(&s)),
        album_gain: text(ItemKey::ReplayGainAlbumGain).and_then(|s| parse_gain(&s)),
        album_peak: text(ItemKey::ReplayGainAlbumPeak).and_then(|s| parse_peak(&s)),
    };
    if tags.track_gain.is_none()
        && let Some(raw) = text(ItemKey::R128TrackGain).and_then(|s| s.parse::<f32>().ok())
    {
        tags.track_gain = Some(r128_to_db(raw));
    }
    if tags.album_gain.is_none()
        && let Some(raw) = text(ItemKey::R128AlbumGain).and_then(|s| s.parse::<f32>().ok())
    {
        tags.album_gain = Some(r128_to_db(raw));
    }
    tags
}

/// Builds tags from a name → value map (Vorbis/FLAC/Opus comments, ID3 TXXX descriptions).
pub fn from_map<'a, I>(items: I) -> Tags
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
{
    let mut tags = Tags::default();
    let mut r128_track = None;
    let mut r128_album = None;
    for (key, value) in items {
        let k = key.trim();
        let v = value.trim();
        if k.eq_ignore_ascii_case("REPLAYGAIN_TRACK_GAIN")
            || k.eq_ignore_ascii_case("replaygain_track_gain")
        {
            tags.track_gain = parse_gain(v);
        } else if k.eq_ignore_ascii_case("REPLAYGAIN_TRACK_PEAK")
            || k.eq_ignore_ascii_case("replaygain_track_peak")
        {
            tags.track_peak = parse_peak(v);
        } else if k.eq_ignore_ascii_case("REPLAYGAIN_ALBUM_GAIN")
            || k.eq_ignore_ascii_case("replaygain_album_gain")
        {
            tags.album_gain = parse_gain(v);
        } else if k.eq_ignore_ascii_case("REPLAYGAIN_ALBUM_PEAK")
            || k.eq_ignore_ascii_case("replaygain_album_peak")
        {
            tags.album_peak = parse_peak(v);
        } else if k.eq_ignore_ascii_case("R128_TRACK_GAIN") {
            r128_track = v.parse::<f32>().ok();
        } else if k.eq_ignore_ascii_case("R128_ALBUM_GAIN") {
            r128_album = v.parse::<f32>().ok();
        }
    }
    if tags.track_gain.is_none()
        && let Some(raw) = r128_track
    {
        tags.track_gain = Some(r128_to_db(raw));
    }
    if tags.album_gain.is_none()
        && let Some(raw) = r128_album
    {
        tags.album_gain = Some(r128_to_db(raw));
    }
    tags
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn parses_gain_and_peak_strings() {
        assert_eq!(parse_gain("-6.50 dB"), Some(-6.50));
        assert_eq!(parse_gain("+1.2"), Some(1.2));
        assert_eq!(parse_gain("  0 dB "), Some(0.0));
        assert!(parse_gain("loud").is_none());
        assert_eq!(parse_peak("0.988831"), Some(0.988831));
        assert!(parse_peak("-0.1").is_none());
        assert!((r128_to_db(-256.0) - 4.0).abs() < 1e-5); // -1 dB R128 → +4 dB RG
    }

    #[test]
    fn map_reads_replaygain_and_r128() {
        let tags = from_map([
            ("REPLAYGAIN_TRACK_GAIN", "-7.00 dB"),
            ("REPLAYGAIN_TRACK_PEAK", "0.95"),
            ("REPLAYGAIN_ALBUM_GAIN", "-8.10 dB"),
            ("REPLAYGAIN_ALBUM_PEAK", "0.99"),
        ]);
        assert_eq!(tags.track_gain, Some(-7.0));
        assert_eq!(tags.album_peak, Some(0.99));

        let opus = from_map([("R128_TRACK_GAIN", "-512"), ("R128_ALBUM_GAIN", "0")]);
        assert!((opus.track_gain.unwrap() - 3.0).abs() < 1e-5); // -2 + 5
        assert!((opus.album_gain.unwrap() - 5.0).abs() < 1e-5);

        let prefer = from_map([
            ("REPLAYGAIN_TRACK_GAIN", "-3 dB"),
            ("R128_TRACK_GAIN", "-512"),
        ]);
        assert_eq!(prefer.track_gain, Some(-3.0));
    }

    #[test]
    fn clipping_prevention_respects_peak() {
        // +6 dB is about 2×; a peak of 0.8 would clip, so gain is capped at 1/0.8.
        let g = linear_gain(6.0, Some(0.8), 0.0);
        assert!((g - 1.0 / 0.8).abs() < 1e-5, "{g}");
        // Without a peak the raw gain is used.
        let raw = linear_gain(6.0, None, 0.0);
        assert!((raw - 10f32.powf(6.0 / 20.0)).abs() < 1e-5);
        // Pre-amp is added first.
        let with_pre = linear_gain(-6.0, None, 6.0);
        assert!((with_pre - 1.0).abs() < 1e-5);
        // Quiet track with headroom keeps the requested gain.
        let quiet = linear_gain(-6.0, Some(0.5), 0.0);
        assert!((quiet - 10f32.powf(-6.0 / 20.0)).abs() < 1e-5);
    }

    #[test]
    fn album_mode_falls_back_to_track_gain() {
        let tags = Tags {
            track_gain: Some(-4.0),
            track_peak: Some(0.9),
            album_gain: None,
            album_peak: None,
        };
        let cfg = Config {
            mode: Mode::Album,
            preamp_db: 0.0,
        };
        let g = cfg.linear_gain(&tags);
        assert!((g - 10f32.powf(-4.0 / 20.0)).abs() < 1e-5);
        assert_eq!(
            Config {
                mode: Mode::Off,
                preamp_db: 12.0
            }
            .linear_gain(&tags),
            1.0
        );
    }

    #[test]
    fn apply_scales_and_clamps() {
        let mut s = [0.6, -0.6, 0.9];
        apply(&mut s, 2.0);
        assert_eq!(s, [1.0, -1.0, 1.0]);
        let mut unity = [0.3, -0.2];
        apply(&mut unity, 1.0);
        assert_eq!(unity, [0.3, -0.2]);
    }

    fn write_wav(path: &Path, samples: &[i16]) {
        let data_len = (samples.len() * 2) as u32;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data_len).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&44100u32.to_le_bytes());
        b.extend_from_slice(&(44100u32 * 4).to_le_bytes());
        b.extend_from_slice(&4u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data_len.to_le_bytes());
        for s in samples {
            b.extend_from_slice(&s.to_le_bytes());
        }
        std::fs::write(path, b).unwrap();
    }

    #[test]
    fn lofty_roundtrip_reads_id3_replaygain_from_a_wav() {
        use lofty::config::WriteOptions;
        use lofty::tag::{ItemValue, Tag, TagExt, TagItem, TagType};

        let dir = std::env::temp_dir().join(format!("tunecraft-rg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path: PathBuf = dir.join("rg.wav");
        write_wav(&path, &[0i16; 200]);

        let mut tag = Tag::new(TagType::Id3v2);
        tag.insert(TagItem::new(
            ItemKey::ReplayGainTrackGain,
            ItemValue::Text("-6.50 dB".into()),
        ));
        tag.insert(TagItem::new(
            ItemKey::ReplayGainTrackPeak,
            ItemValue::Text("0.812345".into()),
        ));
        tag.insert(TagItem::new(
            ItemKey::ReplayGainAlbumGain,
            ItemValue::Text("-7.00 dB".into()),
        ));
        tag.insert(TagItem::new(
            ItemKey::ReplayGainAlbumPeak,
            ItemValue::Text("0.900000".into()),
        ));
        tag.save_to_path(&path, WriteOptions::default())
            .expect("write ID3 ReplayGain tags onto a temp WAV");

        let tags = read_file(&path);
        assert_eq!(tags.track_gain, Some(-6.50));
        assert!((tags.track_peak.unwrap() - 0.812345).abs() < 1e-5);
        assert_eq!(tags.album_gain, Some(-7.00));
        std::fs::remove_dir_all(dir).ok();
    }
}
