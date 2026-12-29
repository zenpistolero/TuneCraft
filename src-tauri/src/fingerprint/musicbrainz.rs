//! MusicBrainz recording / release lookups and Cover Art Archive availability.
//!
//! One request per second, same User-Agent as the existing cover-art client. Answers are cached.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::http::{agent, get_bytes, get_json};
use crate::coverart::limiter::RateLimiter;
use crate::db::Db;

pub const MB_BASE: &str = "https://musicbrainz.org/ws/2";
pub const CAA_BASE: &str = "https://coverartarchive.org";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RecordingMeta {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub year: Option<i64>,
    pub date: Option<String>,
    pub track_no: Option<i64>,
    pub disc_no: Option<i64>,
    pub recording_mbid: Option<String>,
    pub release_mbid: Option<String>,
    pub artist_mbid: Option<String>,
    pub release_group_mbid: Option<String>,
    pub cover_available: bool,
}

pub struct MbClient {
    agent: ureq::Agent,
    api: RateLimiter,
    images: RateLimiter,
    mb_base: String,
    caa_base: String,
}

impl MbClient {
    pub fn new(mb_base: impl Into<String>, caa_base: impl Into<String>) -> Self {
        Self {
            agent: agent(),
            api: RateLimiter::new(Duration::from_millis(1100)),
            images: RateLimiter::new(Duration::from_millis(250)),
            mb_base: mb_base.into().trim_end_matches('/').to_string(),
            caa_base: caa_base.into().trim_end_matches('/').to_string(),
        }
    }

    pub fn recording(&self, db: &Db, mbid: &str) -> Result<Value, String> {
        if let Some(cached) = db.mb_cache_get("recording", mbid)? {
            return serde_json::from_str(&cached).map_err(|e| e.to_string());
        }
        let url = format!(
            "{}/recording/{mbid}?inc=artists+releases+media&fmt=json",
            self.mb_base
        );
        let value = get_json(&self.agent, &self.api, &url, &[])?;
        if !value.is_null() {
            db.mb_cache_put("recording", mbid, &value.to_string())?;
        }
        Ok(value)
    }

    pub fn release(&self, db: &Db, mbid: &str) -> Result<Value, String> {
        if let Some(cached) = db.mb_cache_get("release", mbid)? {
            return serde_json::from_str(&cached).map_err(|e| e.to_string());
        }
        let url = format!(
            "{}/release/{mbid}?inc=artists+recordings+media&fmt=json",
            self.mb_base
        );
        let value = get_json(&self.agent, &self.api, &url, &[])?;
        if !value.is_null() {
            db.mb_cache_put("release", mbid, &value.to_string())?;
        }
        Ok(value)
    }

    pub fn cover_available(&self, db: &Db, release_mbid: &str) -> Result<bool, String> {
        if let Some(cached) = db.mb_cache_get("caa", release_mbid)? {
            return Ok(cached == "1");
        }
        let url = format!("{}/release/{release_mbid}", self.caa_base);
        let value = get_json(&self.agent, &self.images, &url, &[])?;
        let available = value
            .get("images")
            .and_then(|i| i.as_array())
            .is_some_and(|imgs| {
                imgs.iter()
                    .any(|img| img.get("front").and_then(|f| f.as_bool()).unwrap_or(false))
            });
        db.mb_cache_put("caa", release_mbid, if available { "1" } else { "0" })?;
        Ok(available)
    }

    pub fn front_image(&self, release_mbid: &str, px: u32) -> Result<Option<Vec<u8>>, String> {
        let url = format!("{}/release/{release_mbid}/front-{px}", self.caa_base);
        get_bytes(&self.agent, &self.images, &url)
    }
}

/// Pull title, artist, album, date and track numbers from a MusicBrainz recording answer.
pub fn meta_from_recording(recording: &Value, prefer_release: Option<&str>) -> RecordingMeta {
    let mut meta = RecordingMeta {
        title: recording
            .get("title")
            .and_then(|s| s.as_str())
            .map(str::to_string),
        recording_mbid: recording
            .get("id")
            .and_then(|s| s.as_str())
            .map(str::to_string),
        ..RecordingMeta::default()
    };
    if let Some(credits) = recording.get("artist-credit").and_then(|c| c.as_array()) {
        let names: Vec<&str> = credits
            .iter()
            .filter_map(|c| {
                c.get("name").and_then(|n| n.as_str()).or_else(|| {
                    c.get("artist")
                        .and_then(|a| a.get("name"))
                        .and_then(|n| n.as_str())
                })
            })
            .collect();
        if !names.is_empty() {
            meta.artist = Some(names.join(""));
        }
        meta.artist_mbid = credits
            .first()
            .and_then(|c| c.get("artist"))
            .and_then(|a| a.get("id"))
            .and_then(|s| s.as_str())
            .map(str::to_string);
    }
    let releases = recording.get("releases").and_then(|r| r.as_array());
    let release = releases.and_then(|list| {
        prefer_release
            .and_then(|id| {
                list.iter()
                    .find(|r| r.get("id").and_then(|s| s.as_str()) == Some(id))
            })
            .or_else(|| list.first())
    });
    if let Some(rel) = release {
        meta.release_mbid = rel.get("id").and_then(|s| s.as_str()).map(str::to_string);
        meta.album = rel
            .get("title")
            .and_then(|s| s.as_str())
            .map(str::to_string);
        meta.date = rel.get("date").and_then(|s| s.as_str()).map(str::to_string);
        meta.year = meta
            .date
            .as_deref()
            .and_then(|d| d.get(..4))
            .and_then(|y| y.parse().ok());
        meta.release_group_mbid = rel
            .get("release-group")
            .and_then(|g| g.get("id"))
            .and_then(|s| s.as_str())
            .map(str::to_string);
        if let Some(credits) = rel.get("artist-credit").and_then(|c| c.as_array()) {
            let names: Vec<&str> = credits
                .iter()
                .filter_map(|c| {
                    c.get("name").and_then(|n| n.as_str()).or_else(|| {
                        c.get("artist")
                            .and_then(|a| a.get("name"))
                            .and_then(|n| n.as_str())
                    })
                })
                .collect();
            if !names.is_empty() {
                meta.album_artist = Some(names.join(""));
            }
        }
        if let Some(media) = rel.get("media").and_then(|m| m.as_array()) {
            'outer: for (di, medium) in media.iter().enumerate() {
                let disc = medium
                    .get("position")
                    .and_then(|p| p.as_i64())
                    .unwrap_or((di as i64) + 1);
                if let Some(tracks) = medium.get("tracks").and_then(|t| t.as_array()) {
                    for tr in tracks {
                        let rec_id = tr
                            .get("recording")
                            .and_then(|r| r.get("id"))
                            .and_then(|s| s.as_str());
                        if rec_id == meta.recording_mbid.as_deref()
                            || tr.get("title").and_then(|s| s.as_str()) == meta.title.as_deref()
                        {
                            meta.disc_no = Some(disc);
                            meta.track_no =
                                tr.get("position").and_then(|p| p.as_i64()).or_else(|| {
                                    tr.get("number")
                                        .and_then(|n| n.as_str())
                                        .and_then(|n| n.parse().ok())
                                });
                            break 'outer;
                        }
                    }
                } else if let Some(pos) = medium.get("track-offset").and_then(|p| p.as_i64()) {
                    meta.disc_no = Some(disc);
                    meta.track_no = Some(pos + 1);
                }
            }
        }
    }
    meta
}
