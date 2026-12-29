//! Optional Suno download: plan → preview → confirm → undo.
//!
//! Files land in a user-chosen folder using the organizer filename template. Tags are written
//! after the bytes arrive. Undo deletes the files this plan created.

use std::fs;
use std::path::{Path, PathBuf};

use lofty::picture::{MimeType, Picture, PictureType};
use lofty::prelude::*;
use lofty::probe::Probe;
use lofty::tag::{ItemKey, Tag};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::client::SunoClient;
use crate::db::{Db, SunoClip, SunoMatchReview};
use crate::ingest::template::{self, TemplateTags};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadRequest {
    pub ids: Vec<String>,
    pub format: String,
    pub folder: String,
    pub artist: Option<String>,
    pub confirm_credit: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadItem {
    pub clip_id: String,
    pub title: Option<String>,
    pub dest: String,
    pub sidecar: Option<String>,
    pub skip: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadPlan {
    pub id: String,
    pub format: String,
    pub folder: String,
    pub items: Vec<DownloadItem>,
    pub needs_credit: bool,
}

pub fn plan(db: &Db, req: &DownloadRequest) -> Result<DownloadPlan, String> {
    if req.folder.trim().is_empty() {
        return Err("choose a download folder first".into());
    }
    let format = match req.format.as_str() {
        "wav" => "wav",
        _ => "mp3",
    };
    let mut items = Vec::new();
    for id in &req.ids {
        let clip = db
            .suno_clip(id)?
            .ok_or_else(|| format!("unknown Suno clip {id}"))?;
        if clip
            .local_path
            .as_deref()
            .is_some_and(|p| Path::new(p).exists())
        {
            items.push(DownloadItem {
                clip_id: id.clone(),
                title: clip.title.clone(),
                dest: clip.local_path.clone().unwrap_or_default(),
                sidecar: None,
                skip: Some("already downloaded".into()),
            });
            continue;
        }
        let dest = destination(&clip, Path::new(&req.folder), format, req.artist.as_deref());
        if dest.exists() {
            items.push(DownloadItem {
                clip_id: id.clone(),
                title: clip.title.clone(),
                dest: dest.to_string_lossy().into(),
                sidecar: None,
                skip: Some("destination already exists".into()),
            });
            continue;
        }
        let sidecar = clip
            .aligned_lyrics_json
            .as_ref()
            .map(|_| dest.with_extension("lrc").to_string_lossy().into());
        items.push(DownloadItem {
            clip_id: id.clone(),
            title: clip.title.clone(),
            dest: dest.to_string_lossy().into(),
            sidecar,
            skip: None,
        });
    }
    let id = format!(
        "suno-dl-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    );
    let plan = DownloadPlan {
        id: id.clone(),
        format: format.into(),
        folder: req.folder.clone(),
        items,
        needs_credit: false,
    };
    db.save_download_plan(
        &id,
        &serde_json::to_string(&plan).map_err(|e| e.to_string())?,
    )?;
    Ok(plan)
}

fn destination(clip: &SunoClip, root: &Path, format: &str, artist: Option<&str>) -> PathBuf {
    let year = clip
        .created_at
        .as_deref()
        .and_then(|s| s.get(..4))
        .and_then(|y| y.parse().ok());
    let tags = TemplateTags {
        album_artist: artist.map(str::to_string).or_else(|| clip.handle.clone()),
        artist: artist.map(str::to_string).or_else(|| clip.handle.clone()),
        album: clip.workspace_name.clone().or_else(|| Some("Suno".into())),
        year,
        disc: None,
        track: None,
        title: clip.title.clone(),
        ext: format.into(),
        genre: None,
        multi_disc: false,
    };
    template::destination_path(
        root,
        template::DEFAULT_FOLDER,
        "{title}.{ext}",
        &tags,
        false,
    )
}

pub fn apply(
    db: &mut Db,
    client: &SunoClient,
    plan_id: &str,
    confirm: bool,
    confirm_credit: bool,
    artist: Option<&str>,
) -> Result<DownloadPlan, String> {
    if !confirm {
        return Err("apply needs confirm: true after the preview".into());
    }
    let (json, status) = db
        .load_download_plan(plan_id)?
        .ok_or_else(|| "unknown download plan".to_string())?;
    if status != "planned" {
        return Err(format!("plan is {status}, not planned"));
    }
    let mut plan: DownloadPlan = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    fs::create_dir_all(&plan.folder).map_err(|e| e.to_string())?;
    for item in &mut plan.items {
        if item.skip.is_some() {
            continue;
        }
        match fetch_one(client, &item.clip_id, &plan.format, confirm_credit) {
            Ok(bytes) => {
                if let Some(parent) = Path::new(&item.dest).parent() {
                    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                fs::write(&item.dest, &bytes).map_err(|e| e.to_string())?;
                if let Some(clip) = db.suno_clip(&item.clip_id)? {
                    write_tags(Path::new(&item.dest), &clip, artist)?;
                    if let Some(side) = &item.sidecar {
                        write_lrc(Path::new(side), &clip)?;
                    }
                    db.set_suno_local_path(&item.clip_id, Some(&item.dest))?;
                }
            }
            Err(e) => {
                item.skip = Some(e);
            }
        }
    }
    db.set_download_plan_status(plan_id, "applied")?;
    Ok(plan)
}

fn fetch_one(
    client: &SunoClient,
    id: &str,
    format: &str,
    confirm_credit: bool,
) -> Result<Vec<u8>, String> {
    for _ in 0..20 {
        let ticket = client.download_ticket(id, format, false)?;
        if ticket.requires_credit {
            if !confirm_credit {
                return Err(
                    "this download would spend a Suno download credit; confirm the credit first"
                        .into(),
                );
            }
            let paid = client.download_ticket(id, format, true)?;
            if paid.status == "processing" {
                std::thread::sleep(std::time::Duration::from_secs(1));
                continue;
            }
            if let Some(url) = paid.url {
                return client.get_bytes(&absolutize(client, &url), false);
            }
        }
        if ticket.status == "processing" {
            std::thread::sleep(std::time::Duration::from_secs(1));
            continue;
        }
        if let Some(url) = ticket.url {
            return client.get_bytes(&absolutize(client, &url), false);
        }
        return Err(ticket
            .reason
            .unwrap_or_else(|| format!("download status {}", ticket.status)));
    }
    Err("download stayed in processing".into())
}

pub fn undo(db: &mut Db, plan_id: &str) -> Result<(), String> {
    let (json, status) = db
        .load_download_plan(plan_id)?
        .ok_or_else(|| "unknown download plan".to_string())?;
    if status != "applied" && status != "partial" {
        return Err(format!("plan is {status}, cannot undo"));
    }
    let plan: DownloadPlan = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    for item in &plan.items {
        if item.skip.is_some() {
            continue;
        }
        let _ = fs::remove_file(&item.dest);
        if let Some(side) = &item.sidecar {
            let _ = fs::remove_file(side);
        }
        db.set_suno_local_path(&item.clip_id, None)?;
    }
    db.set_download_plan_status(plan_id, "undone")?;
    Ok(())
}

fn absolutize(client: &SunoClient, url: &str) -> String {
    if url.starts_with("http://") || url.starts_with("https://") {
        url.to_string()
    } else {
        format!("{}{url}", client.base())
    }
}

fn write_tags(path: &Path, clip: &SunoClip, artist: Option<&str>) -> Result<(), String> {
    let mut tagged = Probe::open(path)
        .map_err(|e| e.to_string())?
        .read()
        .map_err(|e| e.to_string())?;
    let tag_type = tagged.primary_tag_type();
    if tagged.primary_tag().is_none() {
        tagged.insert_tag(Tag::new(tag_type));
    }
    let tag = tagged.primary_tag_mut().ok_or("no tag")?;
    if let Some(title) = &clip.title {
        tag.set_title(title.clone());
    }
    let artist = artist
        .map(str::to_string)
        .or_else(|| clip.handle.clone())
        .unwrap_or_else(|| "Suno".into());
    tag.set_artist(artist);
    tag.set_album(clip.workspace_name.clone().unwrap_or_else(|| "Suno".into()));
    if let Some(year) = clip
        .created_at
        .as_deref()
        .and_then(|s| s.get(..4))
        .and_then(|y| y.parse::<u16>().ok())
    {
        tag.set_date(lofty::tag::items::Timestamp {
            year,
            ..Default::default()
        });
    }
    if let Some(style) = &clip.style {
        tag.set_comment(style.clone());
    }
    if let Some(lyrics) = &clip.lyrics {
        tag.insert_text(ItemKey::UnsyncLyrics, lyrics.clone());
        tag.insert_text(ItemKey::Lyrics, lyrics.clone());
    }
    tag.insert_text(ItemKey::ContentGroup, format!("suno:{}", clip.id));
    if let Some(key) = ItemKey::from_key(tag_type, "SUNO_ID") {
        tag.insert_text(key, clip.id.clone());
    }
    if let Some(url) = &clip.song_url {
        tag.insert_text(ItemKey::AudioSourceUrl, url.clone());
    }
    if let Some(art) = clip.art_file.as_deref()
        && let Ok(bytes) = fs::read(art)
    {
        let mime = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
            MimeType::Png
        } else {
            MimeType::Jpeg
        };
        let picture = Picture::unchecked(bytes)
            .pic_type(PictureType::CoverFront)
            .mime_type(mime)
            .build();
        tag.push_picture(picture);
    }
    tagged
        .save_to_path(path, lofty::config::WriteOptions::default())
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn write_lrc(path: &Path, clip: &SunoClip) -> Result<(), String> {
    let Some(json) = &clip.aligned_lyrics_json else {
        return Ok(());
    };
    let v: serde_json::Value = serde_json::from_str(json).unwrap_or(serde_json::Value::Null);
    let words = v
        .get("words")
        .and_then(|w| w.as_array())
        .cloned()
        .unwrap_or_default();
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut start = 0.0;
    for w in words {
        let word = w.get("word").and_then(|x| x.as_str()).unwrap_or("");
        let t = w.get("start_s").and_then(|x| x.as_f64()).unwrap_or(0.0);
        if current.is_empty() {
            start = t;
        }
        current.push_str(word);
        if word.contains('\n') {
            lines.push(format!("{}{}", lrc_stamp(start), current.replace('\n', "")));
            current.clear();
        }
    }
    if !current.is_empty() {
        lines.push(format!("{}{}", lrc_stamp(start), current));
    }
    fs::write(path, lines.join("\n")).map_err(|e| e.to_string())
}

fn lrc_stamp(secs: f64) -> String {
    let m = (secs / 60.0).floor() as u32;
    let s = secs - (m as f64) * 60.0;
    format!("[{m:02}:{s:05.2}]")
}

/// Match already-downloaded files back to cloud rows.
pub fn rematch(db: &mut Db) -> Result<(usize, Vec<SunoMatchReview>), String> {
    let locals = db.local_files_for_match()?;
    let clips = db.suno_clips_for_match()?;
    let mut linked = 0usize;
    let mut review = Vec::new();
    for (path, title, duration_ms) in locals {
        if let Some(id) = read_suno_id(Path::new(&path))
            && db.suno_clip(&id)?.is_some()
        {
            db.set_suno_local_path(&id, Some(&path))?;
            db.drop_local_duplicate(&path)?;
            linked += 1;
            continue;
        }
        if let Some(id) = id_in_filename(&path)
            && db.suno_clip(&id)?.is_some()
        {
            db.set_suno_local_path(&id, Some(&path))?;
            db.drop_local_duplicate(&path)?;
            linked += 1;
            continue;
        }
        let mut hits = Vec::new();
        for (id, ctitle, dur) in &clips {
            let same_title = match (title.as_deref(), ctitle.as_deref()) {
                (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                _ => false,
            };
            let close = match (duration_ms, dur) {
                (Some(ms), Some(d)) => ((ms as f64 / 1000.0) - d).abs() <= 2.0,
                _ => false,
            };
            if same_title && close {
                hits.push(id.clone());
            }
        }
        if hits.len() == 1 {
            db.set_suno_local_path(&hits[0], Some(&path))?;
            db.drop_local_duplicate(&path)?;
            linked += 1;
        } else if hits.len() > 1 {
            review.push(SunoMatchReview {
                path,
                title,
                duration_ms,
                candidates: hits,
            });
        }
    }
    Ok((linked, review))
}

fn read_suno_id(path: &Path) -> Option<String> {
    let tagged = lofty::read_from_path(path).ok()?;
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag())?;
    tag.get_string(ItemKey::ContentGroup)
        .and_then(|s| s.strip_prefix("suno:").map(str::to_string))
        .or_else(|| {
            tag.items().find_map(|item| {
                item.value().text().and_then(|t| {
                    t.strip_prefix("suno:").map(str::to_string).or_else(|| {
                        if t.len() == 36 && t.chars().filter(|c| *c == '-').count() == 4 {
                            Some(t.to_string())
                        } else {
                            None
                        }
                    })
                })
            })
        })
}

fn id_in_filename(path: &str) -> Option<String> {
    let name = Path::new(path).file_stem()?.to_str()?;
    // UUID-shaped ids.
    if name.len() >= 36 {
        let tail = &name[name.len() - 36..];
        if tail.chars().filter(|c| *c == '-').count() == 4 {
            return Some(tail.to_string());
        }
    }
    None
}

#[allow(dead_code)]
fn file_hash(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    Some(hex(&Sha256::digest(&bytes)))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
