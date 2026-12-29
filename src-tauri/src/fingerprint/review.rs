//! Review queue: proposed metadata changes with per-field accept / reject and conflict rules.

use serde::{Deserialize, Serialize};

use super::detect::Mismatch;
use super::musicbrainz::RecordingMeta;
use crate::db::{Db, ReviewRow, TrackRow};
use crate::tags::{FieldChange, TagChanges};

/// Conflict rules applied when building proposals.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReviewRules {
    /// Leave a field alone when the file already has a non-empty value.
    pub never_overwrite_nonempty: bool,
    /// Only artist and album may change; title, track and disc stay as they are.
    pub prefer_mb_artist_album_only: bool,
    /// If titles match ignoring case, keep the user's capitalization.
    pub keep_title_capitalization: bool,
}

impl Default for ReviewRules {
    fn default() -> Self {
        Self {
            never_overwrite_nonempty: false,
            prefer_mb_artist_album_only: false,
            keep_title_capitalization: true,
        }
    }
}

fn nonempty(v: Option<&str>) -> bool {
    v.map(str::trim).is_some_and(|s| !s.is_empty())
}

fn same_ignore_case(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Build proposed field changes for one track.
pub fn propose(
    track: &TrackRow,
    meta: &RecordingMeta,
    score: f64,
    mismatches: &[Mismatch],
    rules: &ReviewRules,
) -> Vec<ReviewRow> {
    let mut out = Vec::new();
    let mut push =
        |field: &str, current: Option<String>, proposed: Option<String>, reason: &str| {
            let Some(proposed) = proposed.filter(|s| !s.trim().is_empty()) else {
                return;
            };
            if current.as_deref() == Some(proposed.as_str()) {
                return;
            }
            if rules.never_overwrite_nonempty && nonempty(current.as_deref()) {
                return;
            }
            if rules.prefer_mb_artist_album_only
                && !matches!(field, "artist" | "album" | "album_artist")
            {
                return;
            }
            if field == "title"
                && rules.keep_title_capitalization
                && current
                    .as_deref()
                    .is_some_and(|c| same_ignore_case(c, &proposed))
            {
                return;
            }
            out.push(ReviewRow {
                id: 0,
                path: track.path.clone(),
                field: field.into(),
                current_value: current,
                proposed_value: Some(proposed),
                source: Some("musicbrainz".into()),
                confidence: Some(score),
                reason: Some(reason.into()),
                status: "pending".into(),
            });
        };

    let reason_for = |field: &str| {
        mismatches
            .iter()
            .find(|m| m.field == field)
            .map(|m| m.reason.clone())
            .unwrap_or_else(|| "MusicBrainz metadata for the AcoustID match".into())
    };

    push(
        "title",
        track.title.clone(),
        meta.title.clone(),
        &reason_for("title"),
    );
    push(
        "artist",
        track.artist.clone(),
        meta.artist.clone(),
        &reason_for("artist"),
    );
    push(
        "album",
        track.album.clone(),
        meta.album.clone(),
        &reason_for("album"),
    );
    push(
        "album_artist",
        track.album_artist.clone(),
        meta.album_artist.clone().or_else(|| meta.artist.clone()),
        "album artist from MusicBrainz",
    );
    if let Some(year) = meta.year
        && track.year != Some(year)
    {
        push(
            "year",
            track.year.map(|y| y.to_string()),
            Some(year.to_string()),
            "release year from MusicBrainz",
        );
    }
    if let Some(n) = meta.track_no
        && track.track_no != Some(n)
    {
        push(
            "track_no",
            track.track_no.map(|y| y.to_string()),
            Some(n.to_string()),
            &reason_for("track_no"),
        );
    }
    if let Some(n) = meta.disc_no
        && track.disc_no != Some(n)
    {
        push(
            "disc_no",
            track.disc_no.map(|y| y.to_string()),
            Some(n.to_string()),
            "disc number from MusicBrainz",
        );
    }
    out
}

/// Turn accepted review rows for one path into tag changes.
pub fn changes_for(rows: &[ReviewRow]) -> TagChanges {
    let mut c = TagChanges::default();
    for row in rows.iter().filter(|r| r.status == "accepted") {
        let Some(v) = row.proposed_value.clone() else {
            continue;
        };
        match row.field.as_str() {
            "title" => c.title = FieldChange::Set(v),
            "artist" => c.artist = FieldChange::Set(v),
            "album" => c.album = FieldChange::Set(v),
            "album_artist" => c.album_artist = FieldChange::Set(v),
            "year" => {
                if let Ok(n) = v.parse() {
                    c.year = FieldChange::Set(n);
                }
            }
            "track_no" => {
                if let Ok(n) = v.parse() {
                    c.track_number = FieldChange::Set(n);
                }
            }
            "disc_no" => {
                if let Ok(n) = v.parse() {
                    c.disc_number = FieldChange::Set(n);
                }
            }
            _ => {}
        }
    }
    c
}

pub fn fill_queue(
    db: &Db,
    track: &TrackRow,
    meta: &RecordingMeta,
    score: f64,
    mismatches: &[Mismatch],
    rules: &ReviewRules,
) -> Result<usize, String> {
    let rows = propose(track, meta, score, mismatches, rules);
    let n = rows.len();
    for row in rows {
        db.upsert_review(&row)?;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fingerprint::detect::detect;

    fn track() -> TrackRow {
        TrackRow {
            id: 1,
            path: "/m/a.flac".into(),
            title: Some("money".into()),
            artist: Some("pink floyd".into()),
            album_artist: Some("pink floyd".into()),
            album: Some("".into()),
            genre: None,
            composer: None,
            comment: None,
            grouping: None,
            year: None,
            track_no: Some(6),
            disc_no: Some(1),
            bpm: None,
            duration_ms: Some(1),
            bitrate: None,
            sample_rate: None,
            bit_depth: None,
            channels: None,
            codec: None,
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

    fn meta() -> RecordingMeta {
        RecordingMeta {
            title: Some("Money".into()),
            artist: Some("Pink Floyd".into()),
            album: Some("The Dark Side of the Moon".into()),
            album_artist: Some("Pink Floyd".into()),
            year: Some(1973),
            track_no: Some(6),
            disc_no: Some(1),
            ..RecordingMeta::default()
        }
    }

    #[test]
    fn keep_title_capitalization_skips_case_only_title_change() {
        let t = track();
        let m = meta();
        let flags = detect(&t, &m, 0.99, 0.8);
        let rules = ReviewRules {
            keep_title_capitalization: true,
            ..ReviewRules::default()
        };
        let rows = propose(&t, &m, 0.99, &flags, &rules);
        assert!(rows.iter().all(|r| r.field != "title"), "{rows:?}");
        assert!(rows.iter().any(|r| r.field == "album"));
    }

    #[test]
    fn never_overwrite_nonempty_keeps_existing_artist() {
        let mut t = track();
        t.artist = Some("My Artist".into());
        let m = meta();
        let rules = ReviewRules {
            never_overwrite_nonempty: true,
            keep_title_capitalization: false,
            ..ReviewRules::default()
        };
        let rows = propose(&t, &m, 0.99, &[], &rules);
        assert!(rows.iter().all(|r| r.field != "artist"), "{rows:?}");
        assert!(rows.iter().any(|r| r.field == "album"));
    }

    #[test]
    fn prefer_mb_artist_album_only() {
        let t = track();
        let m = meta();
        let rules = ReviewRules {
            prefer_mb_artist_album_only: true,
            keep_title_capitalization: false,
            ..ReviewRules::default()
        };
        let rows = propose(&t, &m, 0.99, &[], &rules);
        assert!(
            rows.iter()
                .all(|r| matches!(r.field.as_str(), "artist" | "album" | "album_artist"))
        );
    }
}
