//! Full and incremental import of the user's Suno library.
//!
//! Connecting changes nothing on disk except the SQLite index and cover-art cache. Streaming
//! clips stay pending and are retried. Local ratings, hidden flags, play counts and custom
//! fields are never overwritten.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;
use serde_json::Value;

use super::client::{SunoClient, clip_from_json};
use crate::db::{Db, SunoClip, cloud_path};

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub running: bool,
    pub phase: String,
    pub done: usize,
    pub total: usize,
    pub error: Option<String>,
    pub imported: usize,
}

pub fn sync_library(
    db: &mut Db,
    client: &SunoClient,
    cache_dir: &Path,
    include_liked: bool,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(&SyncStatus),
) -> Result<SyncStatus, String> {
    let mut status = SyncStatus {
        running: true,
        phase: "library".into(),
        ..SyncStatus::default()
    };
    on_progress(&status);

    let mut cursor: Option<String> = None;
    let mut seen = 0usize;
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err("sync cancelled".into());
        }
        let page = client.library_page(cursor.as_deref(), 50, None)?;
        for item in &page.items {
            if let Some(mut clip) = clip_from_json(item, true) {
                enrich(client, &mut clip);
                cache_art(client, cache_dir, &mut clip);
                db.upsert_suno_clip(&clip)?;
                seen += 1;
                status.done = seen;
                status.imported = seen;
                on_progress(&status);
            }
        }
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }

    if include_liked {
        status.phase = "liked".into();
        on_progress(&status);
        let mut cursor: Option<String> = None;
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err("sync cancelled".into());
            }
            let page = client.liked_page(cursor.as_deref(), 50)?;
            for item in &page.items {
                if let Some(mut clip) = clip_from_json(item, false) {
                    if db.suno_clip(&clip.id)?.is_some() {
                        continue;
                    }
                    enrich(client, &mut clip);
                    cache_art(client, cache_dir, &mut clip);
                    db.upsert_suno_clip(&clip)?;
                    seen += 1;
                    status.done = seen;
                    status.imported = seen;
                    on_progress(&status);
                }
            }
            cursor = page.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
    }

    status.phase = "collections".into();
    on_progress(&status);
    mirror_collections(db, client)?;

    // Retry clips that were still streaming or missing lyrics.
    for id in db.pending_suno_ids()? {
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        if let Ok(v) = client.retrieve(&id)
            && let Some(mut clip) = clip_from_json(&v, true)
        {
            if clip.lyrics.is_none()
                && let Ok(full) = client.retrieve(&id)
            {
                clip = clip_from_json(&full, clip.owned).unwrap_or(clip);
            }
            db.upsert_suno_clip(&clip)?;
        }
    }

    db.suno_state_set("last_sync", &crate::db::SunoClip::default().id)?;
    let _ = db.suno_state_set(
        "last_sync_ms",
        &std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis().to_string())
            .unwrap_or_default(),
    );
    let _ = db.ensure_hidden_playlist();

    status.running = false;
    status.phase = "done".into();
    on_progress(&status);
    Ok(status)
}

fn enrich(client: &SunoClient, clip: &mut SunoClip) {
    if clip.lyrics.is_some() && clip.model.is_some() {
        return;
    }
    if let Ok(v) = client.retrieve(&clip.id)
        && let Some(full) = clip_from_json(&v, clip.owned)
    {
        if clip.lyrics.is_none() {
            clip.lyrics = full.lyrics;
        }
        if clip.model.is_none() {
            clip.model = full.model;
        }
        if clip.style.is_none() {
            clip.style = full.style;
        }
        if clip.negative_style.is_none() {
            clip.negative_style = full.negative_style;
        }
        if clip.controls_json.is_none() {
            clip.controls_json = full.controls_json;
        }
        if clip.vocal_gender.is_none() {
            clip.vocal_gender = full.vocal_gender;
        }
        if clip.duration.is_none() {
            clip.duration = full.duration;
        }
        if clip.cover_audio_id.is_none() {
            clip.cover_audio_id = full.cover_audio_id;
        }
        if clip.extend_audio_id.is_none() {
            clip.extend_audio_id = full.extend_audio_id;
        }
    }
}

fn cache_art(client: &SunoClient, cache_dir: &Path, clip: &mut SunoClip) {
    let Some(url) = clip
        .cover_image_url
        .clone()
        .or_else(|| clip.cover_image_large_url.clone())
    else {
        return;
    };
    let dir = cache_dir.join("suno-art");
    let _ = std::fs::create_dir_all(&dir);
    let dest = dir.join(format!("{}.jpg", clip.id));
    if dest.exists() {
        clip.art_file = Some(dest.to_string_lossy().into());
        return;
    }
    if let Ok(bytes) = client.get_bytes(&url, false)
        && !bytes.is_empty()
        && std::fs::write(&dest, bytes).is_ok()
    {
        clip.art_file = Some(dest.to_string_lossy().into());
    }
}

fn mirror_collections(db: &mut Db, client: &SunoClient) -> Result<(), String> {
    let folder = db.ensure_suno_folder()?;
    if let Ok(spaces) = client.list_named("/v0/workspaces", "workspaces") {
        for ws in spaces {
            let mut all = Vec::new();
            let mut page_cursor: Option<String> = None;
            while let Ok(page) = client.library_page(page_cursor.as_deref(), 50, Some(&ws.id)) {
                all.extend(page.items);
                page_cursor = page.next_cursor;
                if page_cursor.is_none() {
                    break;
                }
            }
            let mut paths = Vec::new();
            for (i, item) in all.iter().enumerate() {
                if let Some(id) = item.get("id").and_then(Value::as_str) {
                    let _ = db.set_membership(id, "workspace", &ws.id, &ws.name, i as i64);
                    if let Some(mut clip) = db.suno_clip(id)? {
                        clip.workspace_id = Some(ws.id.clone());
                        clip.workspace_name = Some(ws.name.clone());
                        db.upsert_suno_clip(&clip)?;
                    }
                    paths.push(cloud_path(id));
                }
            }
            db.upsert_suno_playlist(
                "workspace",
                &ws.id,
                &format!("Workspace: {}", ws.name),
                Some(folder),
                &paths,
            )?;
        }
    }
    mirror_kind(db, client, folder, "playlists", "playlist", "Playlist")?;
    mirror_kind(db, client, folder, "albums", "album", "Album")?;
    Ok(())
}

fn mirror_kind(
    db: &mut Db,
    client: &SunoClient,
    folder: i64,
    list_path_key: &str,
    kind: &str,
    label: &str,
) -> Result<(), String> {
    let path = format!("/v0/{list_path_key}");
    let key = list_path_key;
    let Ok(items) = client.list_named(&path, key) else {
        return Ok(());
    };
    let clip_kind = if kind == "playlist" {
        "playlists"
    } else {
        "albums"
    };
    for item in items {
        let clips = client
            .container_clips(clip_kind, &item.id)
            .unwrap_or_default();
        let mut paths = Vec::new();
        for (i, clip) in clips.iter().enumerate() {
            if let Some(id) = clip.get("id").and_then(Value::as_str) {
                let _ = db.set_membership(id, kind, &item.id, &item.name, i as i64);
                paths.push(cloud_path(id));
            }
        }
        db.upsert_suno_playlist(
            kind,
            &item.id,
            &format!("{label}: {}", item.name),
            Some(folder),
            &paths,
        )?;
    }
    Ok(())
}

/// Fetches alignment when missing and caches it. Never charges credits.
pub fn ensure_alignment(db: &Db, client: &SunoClient, id: &str) -> Result<Value, String> {
    if let Some(clip) = db.suno_clip(id)?
        && let Some(json) = clip.aligned_lyrics_json
        && let Ok(v) = serde_json::from_str::<Value>(&json)
    {
        return Ok(v);
    }
    let mut last = serde_json::json!({"status": "processing", "words": []});
    for _ in 0..8 {
        last = client.lyrics_alignment(id)?;
        let status = last.get("status").and_then(Value::as_str).unwrap_or("");
        if status != "processing" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
    db.set_suno_alignment(id, &last.to_string())?;
    Ok(last)
}
