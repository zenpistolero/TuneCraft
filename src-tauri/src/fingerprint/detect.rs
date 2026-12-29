//! Compare existing tags and filenames against the best AcoustID / MusicBrainz match.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::musicbrainz::RecordingMeta;
use crate::db::TrackRow;

/// One flagged mismatch.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Mismatch {
    pub field: String,
    pub current: Option<String>,
    pub proposed: Option<String>,
    pub reason: String,
}

/// Default AcoustID score below which a match is ignored.
pub const DEFAULT_THRESHOLD: f64 = 0.80;

fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .flat_map(|c| c.to_lowercase())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn differs(current: Option<&str>, proposed: Option<&str>) -> bool {
    match (current.map(str::trim).filter(|s| !s.is_empty()), proposed) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some(a), Some(b)) => norm(a) != norm(b),
    }
}

/// Filename stem, used when tags are empty.
fn stem(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string()
}

/// Flag wrong title, artist, album and swapped track numbers.
pub fn detect(track: &TrackRow, meta: &RecordingMeta, score: f64, threshold: f64) -> Vec<Mismatch> {
    let mut out = Vec::new();
    if score < threshold {
        return out;
    }
    if differs(track.title.as_deref(), meta.title.as_deref()) {
        out.push(Mismatch {
            field: "title".into(),
            current: track.title.clone(),
            proposed: meta.title.clone(),
            reason: "title does not match the AcoustID / MusicBrainz recording".into(),
        });
    } else if track.title.as_deref().unwrap_or("").is_empty()
        && differs(Some(&stem(&track.path)), meta.title.as_deref())
        && meta.title.is_some()
    {
        out.push(Mismatch {
            field: "title".into(),
            current: Some(stem(&track.path)),
            proposed: meta.title.clone(),
            reason: "filename does not match the identified title".into(),
        });
    }
    if differs(track.artist.as_deref(), meta.artist.as_deref()) {
        out.push(Mismatch {
            field: "artist".into(),
            current: track.artist.clone(),
            proposed: meta.artist.clone(),
            reason: "artist does not match the identified recording".into(),
        });
    }
    if differs(track.album.as_deref(), meta.album.as_deref()) {
        out.push(Mismatch {
            field: "album".into(),
            current: track.album.clone(),
            proposed: meta.album.clone(),
            reason: "album does not match the identified release".into(),
        });
    }
    if let (Some(have), Some(want)) = (track.track_no, meta.track_no)
        && have != want
    {
        out.push(Mismatch {
            field: "track_no".into(),
            current: Some(have.to_string()),
            proposed: Some(want.to_string()),
            reason: format!("track number {have} looks swapped or wrong; MusicBrainz has {want}"),
        });
    }
    out
}

/// True when two tracks on the same album appear to have swapped numbers.
pub fn swapped_pair(a: &TrackRow, a_want: Option<i64>, b: &TrackRow, b_want: Option<i64>) -> bool {
    match (a.track_no, b.track_no, a_want, b_want) {
        (Some(an), Some(bn), Some(aw), Some(bw)) => an == bw && bn == aw && an != aw,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(title: &str, artist: &str, album: &str, n: i64) -> TrackRow {
        TrackRow {
            id: 1,
            path: format!("/music/{n:02} - {title}.flac"),
            title: Some(title.into()),
            artist: Some(artist.into()),
            album_artist: Some(artist.into()),
            album: Some(album.into()),
            genre: None,
            composer: None,
            comment: None,
            grouping: None,
            year: Some(1973),
            track_no: Some(n),
            disc_no: Some(1),
            bpm: None,
            duration_ms: Some(180_000),
            bitrate: Some(900),
            sample_rate: Some(44100),
            bit_depth: Some(16),
            channels: Some(2),
            codec: Some("flac".into()),
            size: 1,
            mtime: 1,
            has_art: false,
            rating: None,
            favorite: false,
            play_count: 0,
            skip_count: 0,
            last_played: None,
            custom1: None,
            custom2: None,
            custom3: None,
            custom4: None,
            date_added: None,
            position: None,
            source: "local".into(),
            hidden: false,
            suno_id: None,
            downloaded: false,
        }
    }

    #[test]
    fn flags_wrong_title_artist_album_and_track_number() {
        let t = track("Time", "Pink Floyd", "Animals", 4);
        let meta = RecordingMeta {
            title: Some("Money".into()),
            artist: Some("Pink Floyd".into()),
            album: Some("The Dark Side of the Moon".into()),
            track_no: Some(6),
            ..RecordingMeta::default()
        };
        let flags = detect(&t, &meta, 0.95, 0.8);
        let fields: Vec<_> = flags.iter().map(|m| m.field.as_str()).collect();
        assert!(fields.contains(&"title"), "{flags:?}");
        assert!(fields.contains(&"album"), "{flags:?}");
        assert!(fields.contains(&"track_no"), "{flags:?}");
        assert!(!fields.contains(&"artist"));
    }

    #[test]
    fn ignores_matches_below_the_threshold() {
        let t = track("Time", "Pink Floyd", "Animals", 4);
        let meta = RecordingMeta {
            title: Some("Money".into()),
            ..RecordingMeta::default()
        };
        assert!(detect(&t, &meta, 0.2, 0.8).is_empty());
    }

    #[test]
    fn detects_swapped_track_numbers() {
        let a = track("Speak to Me", "Pink Floyd", "DSOTM", 6);
        let b = track("Money", "Pink Floyd", "DSOTM", 1);
        assert!(swapped_pair(&a, Some(1), &b, Some(6)));
        assert!(!swapped_pair(&a, Some(6), &b, Some(1)));
    }
}
