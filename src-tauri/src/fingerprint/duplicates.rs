//! Acoustic duplicate groups: same recording across encodes or bitrates.
//!
//! Distinct from bit-exact SHA-256 groups. Best copy: lossless, then higher bitrate, then
//! longer / more complete.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::chromaprint::similarity;
use crate::db::{Db, FingerprintRow, TrackRow};

/// Default fingerprint similarity for grouping without a shared AcoustID.
pub const SIMILARITY_THRESHOLD: f64 = 0.85;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AcousticFile {
    pub path: String,
    pub codec: Option<String>,
    pub bitrate: Option<i64>,
    pub duration_ms: Option<i64>,
    pub size: i64,
    pub acoustid: Option<String>,
    pub best: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AcousticGroup {
    pub key: String,
    pub files: Vec<AcousticFile>,
    pub keep: String,
    pub extras: Vec<String>,
}

fn lossless(codec: Option<&str>) -> bool {
    matches!(
        codec.map(|c| c.to_ascii_lowercase()).as_deref(),
        Some("flac" | "alac" | "wav" | "aiff" | "aif" | "pcm")
    )
}

fn quality_key(t: &TrackRow) -> (u8, i64, i64, i64) {
    (
        if lossless(t.codec.as_deref()) { 1 } else { 0 },
        t.bitrate.unwrap_or(0),
        t.duration_ms.unwrap_or(0),
        t.size,
    )
}

fn pick_best(tracks: &[TrackRow]) -> &TrackRow {
    tracks
        .iter()
        .max_by_key(|t| quality_key(t))
        .unwrap_or(&tracks[0])
}

/// Group tracks that share an AcoustID, or whose fingerprints are similar enough.
pub fn group(db: &Db, threshold: f64) -> Result<Vec<AcousticGroup>, String> {
    let prints = db.list_fingerprints()?;
    let matches = db.list_fp_matches()?;
    let mut by_acoustid: HashMap<String, Vec<String>> = HashMap::new();
    for m in &matches {
        if let Some(id) = m.acoustid.as_ref().filter(|s| !s.is_empty())
            && m.score.unwrap_or(0.0) >= 0.5
        {
            by_acoustid
                .entry(id.clone())
                .or_default()
                .push(m.path.clone());
        }
    }

    let mut used = std::collections::HashSet::new();
    let mut groups = Vec::new();

    for (id, paths) in by_acoustid {
        if paths.len() < 2 {
            continue;
        }
        if let Some(g) = build_group(db, &format!("acoustid:{id}"), &paths)? {
            for p in &paths {
                used.insert(p.clone());
            }
            groups.push(g);
        }
    }

    // Remaining files: cluster by fingerprint similarity.
    let leftover: Vec<&FingerprintRow> = prints
        .iter()
        .filter(|f| f.error.is_none() && !used.contains(&f.path))
        .collect();
    let mut clustered = vec![false; leftover.len()];
    for i in 0..leftover.len() {
        if clustered[i] {
            continue;
        }
        let mut paths = vec![leftover[i].path.clone()];
        clustered[i] = true;
        for j in (i + 1)..leftover.len() {
            if clustered[j] {
                continue;
            }
            if similarity(&leftover[i].raw, &leftover[j].raw) >= threshold {
                clustered[j] = true;
                paths.push(leftover[j].path.clone());
            }
        }
        if paths.len() >= 2
            && let Some(g) = build_group(db, &format!("similar:{}", leftover[i].path), &paths)?
        {
            groups.push(g);
        }
    }
    groups.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(groups)
}

fn build_group(db: &Db, key: &str, paths: &[String]) -> Result<Option<AcousticGroup>, String> {
    let mut tracks = Vec::new();
    for p in paths {
        if let Some(t) = db.track_by_path(p)? {
            tracks.push(t);
        }
    }
    if tracks.len() < 2 {
        return Ok(None);
    }
    let best = pick_best(&tracks);
    let keep = best.path.clone();
    let files = tracks
        .iter()
        .map(|t| AcousticFile {
            path: t.path.clone(),
            codec: t.codec.clone(),
            bitrate: t.bitrate,
            duration_ms: t.duration_ms,
            size: t.size,
            acoustid: db
                .fp_match_of(&t.path)
                .ok()
                .flatten()
                .and_then(|m| m.acoustid),
            best: t.path == keep,
        })
        .collect();
    let extras = tracks
        .iter()
        .filter(|t| t.path != keep)
        .map(|t| t.path.clone())
        .collect();
    Ok(Some(AcousticGroup {
        key: key.into(),
        files,
        keep,
        extras,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{FingerprintRow, FpMatchRow, Track};

    fn insert_track(db: &mut Db, path: &str, codec: &str, bitrate: i64, duration: i64) {
        db.apply(
            &[Track {
                path: path.into(),
                mtime: 1,
                size: 1000,
                title: Some("Song".into()),
                codec: Some(codec.into()),
                bitrate: Some(bitrate),
                duration_ms: Some(duration),
                ..Track::default()
            }],
            &[],
        )
        .unwrap();
    }

    #[test]
    fn groups_same_acoustid_and_prefers_lossless() {
        let mut db = Db::open_memory().unwrap();
        insert_track(&mut db, "/m/a.mp3", "mp3", 320, 180_000);
        insert_track(&mut db, "/m/a.flac", "flac", 900, 180_000);
        for path in ["/m/a.mp3", "/m/a.flac"] {
            db.store_fingerprint(&FingerprintRow {
                path: path.into(),
                mtime: 1,
                size: 1000,
                hash: None,
                duration_ms: 180_000,
                duration_sec: 180,
                fingerprint: "abc".into(),
                raw: vec![1, 0, 0, 0],
                computed_at: 1,
                error: None,
            })
            .unwrap();
            db.store_fp_match(&FpMatchRow {
                path: path.into(),
                acoustid: Some("aid-1".into()),
                score: Some(0.99),
                recording_mbid: None,
                release_mbid: None,
                candidates_json: "[]".into(),
                metadata_json: None,
                mismatch_json: None,
                looked_up_at: Some(1),
            })
            .unwrap();
        }
        let groups = group(&db, 0.85).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].keep, "/m/a.flac");
        assert_eq!(groups[0].extras, vec!["/m/a.mp3".to_string()]);
    }
}
