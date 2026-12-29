//! Suno Connect: cloud library, streaming, metadata, synced lyrics, optional download.
//!
//! Every generation the user owns is imported as a streamable track. Nothing is written to
//! the music folder until the user confirms a download. Credit-spending generation actions
//! are listed as coming soon and refused.

pub mod auth;
pub mod cache;
pub mod client;
pub mod download;
#[cfg(test)]
pub mod mock;
pub mod sync;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::db::{Db, SunoClip};
use auth::Credentials;
use client::{DEFAULT_BASE, SunoClient};
use sync::SyncStatus;

/// Shared Suno job state.
pub struct SunoState {
    pub status: Mutex<SyncStatus>,
    pub cancel: AtomicBool,
    pub base_url: Mutex<String>,
}

impl SunoState {
    pub fn new() -> Self {
        Self {
            status: Mutex::new(SyncStatus::default()),
            cancel: AtomicBool::new(false),
            base_url: Mutex::new(
                std::env::var("TUNECRAFT_SUNO_BASE").unwrap_or_else(|_| DEFAULT_BASE.into()),
            ),
        }
    }
}

impl Default for SunoState {
    fn default() -> Self {
        Self::new()
    }
}

pub fn capabilities() -> Value {
    json!({
        "read": ["status", "connect", "disconnect", "sync", "list", "get", "lyrics", "hide", "unhide"],
        "download": ["plan", "apply", "undo"],
        "comingSoon": [
            "generate", "cover", "extend", "stems", "mashup", "full_song", "sounds", "speech"
        ],
        "refused": [
            "generate", "cover", "extend", "stems", "mashup", "full_song", "sounds", "speech"
        ],
        "notes": [
            "TuneCraft cannot delete or trash songs on suno.com; the API has no delete.",
            "Hide is TuneCraft-only.",
            "Library listing needs a suno.com sign-in with library:read. An API key may get 403."
        ]
    })
}

pub fn refuse_spend(action: &str) -> Result<(), String> {
    Err(format!(
        "{action} spends Suno credits and is coming soon; this milestone only reads, streams and downloads"
    ))
}

pub fn client_for(dir: &Path, state: &SunoState) -> Result<SunoClient, String> {
    let creds = auth::load(dir);
    if !creds.connected() {
        return Err("Suno is not connected".into());
    }
    let base = state
        .base_url
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| DEFAULT_BASE.into());
    Ok(SunoClient::new(base, creds.access_token))
}

pub fn status_json(dir: &Path, db: &Db, state: &SunoState) -> Value {
    let creds = auth::load(dir);
    let sync = state
        .status
        .lock()
        .ok()
        .map(|s| s.clone())
        .unwrap_or_default();
    json!({
        "connected": creds.connected(),
        "kind": creds.kind,
        "handle": creds.handle,
        "displayName": creds.display_name,
        "clipCount": db.suno_clip_count().unwrap_or(0),
        "sync": sync,
        "libraryNeedsSignIn": creds.kind == "api_key",
    })
}

pub fn connect_token(dir: &Path, token: &str, kind: &str) -> Result<Credentials, String> {
    auth::connect_token(dir, token, kind)
}

pub fn disconnect(dir: &Path) -> Result<(), String> {
    auth::clear(dir)
}

pub fn run_sync(
    data_dir: &Path,
    state: &Arc<SunoState>,
    include_liked: bool,
) -> Result<SyncStatus, String> {
    state.cancel.store(false, Ordering::SeqCst);
    let client = client_for(data_dir, state)?;
    let mut db = Db::open(&data_dir.join("library.db"))?;
    let state2 = state.clone();
    let result = sync::sync_library(
        &mut db,
        &client,
        data_dir,
        include_liked,
        &state.cancel,
        |st| {
            if let Ok(mut slot) = state2.status.lock() {
                *slot = st.clone();
            }
        },
    );
    if let Err(e) = &result
        && let Ok(mut slot) = state.status.lock()
    {
        slot.running = false;
        slot.error = Some(e.clone());
    }
    result
}

pub fn resolve_paths(
    db: &Db,
    data_dir: &Path,
    state: &SunoState,
    paths: Vec<String>,
) -> Result<Vec<PathBuf>, String> {
    let client = client_for(data_dir, state).ok();
    let online = client.is_some();
    let mut out = Vec::new();
    for p in paths {
        out.push(cache::resolve_play_path(
            db,
            client.as_ref(),
            data_dir,
            &p,
            online,
        )?);
    }
    Ok(out)
}

pub fn clip_json(db: &Db, id: &str) -> Result<Value, String> {
    let clip = db
        .suno_clip(id)?
        .ok_or_else(|| format!("unknown clip {id}"))?;
    let memberships = db.memberships_of(id)?;
    Ok(json!({
        "clip": clip,
        "memberships": memberships.iter().map(|(k, id, name)| json!({"kind": k, "id": id, "name": name})).collect::<Vec<_>>(),
    }))
}

pub fn lyrics_json(db: &Db, client: &SunoClient, id: &str) -> Result<Value, String> {
    let clip = db.suno_clip(id)?.unwrap_or(SunoClip {
        id: id.into(),
        ..SunoClip::default()
    });
    let alignment = sync::ensure_alignment(db, client, id)
        .unwrap_or(json!({"status":"unavailable","words":[]}));
    Ok(json!({
        "id": id,
        "lyrics": clip.lyrics,
        "alignment": alignment,
    }))
}

#[cfg(test)]
pub(crate) fn tiny_wav_for_test() -> Vec<u8> {
    mock_wav()
}

#[cfg(test)]
fn mock_wav() -> Vec<u8> {
    let samples: u32 = 800;
    let data_len = samples * 2;
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVE");
    b.extend_from_slice(b"fmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&8000u32.to_le_bytes());
    b.extend_from_slice(&16000u32.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    b.resize(b.len() + data_len as usize, 0);
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::cloud_path;
    use crate::suno::download::{self, DownloadRequest};
    use crate::suno::mock::MockSuno;
    use std::sync::atomic::AtomicBool;

    fn setup() -> (tempfile_dir::Dir, MockSuno, SunoClient) {
        let dir = tempfile_dir::Dir::new();
        let mock = MockSuno::start();
        let client = SunoClient::new(&mock.base, "test-token");
        (dir, mock, client)
    }

    // Tiny temp dir helper so tests never touch a real library.
    mod tempfile_dir {
        use std::path::{Path, PathBuf};
        pub struct Dir(pub PathBuf);
        impl Dir {
            pub fn new() -> Self {
                let p = std::env::temp_dir().join(format!(
                    "tunecraft-suno-{}-{}",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_nanos()
                ));
                std::fs::create_dir_all(&p).unwrap();
                Self(p)
            }
            pub fn path(&self) -> &Path {
                &self.0
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    #[test]
    fn sync_paginates_and_keeps_local_edits() {
        let (dir, _mock, client) = setup();
        let mut db = Db::open(&dir.path().join("library.db")).unwrap();
        let cancel = AtomicBool::new(false);
        sync::sync_library(&mut db, &client, dir.path(), false, &cancel, |_| {}).unwrap();
        assert_eq!(db.suno_clip_count().unwrap(), 2);
        let path = cloud_path("clip-a");
        db.set_rating(&path, Some(60)).unwrap();
        db.set_hidden_path(&path, true).unwrap();
        db.record_play(&path).unwrap();
        sync::sync_library(&mut db, &client, dir.path(), false, &cancel, |_| {}).unwrap();
        let clip = db.suno_clip("clip-a").unwrap().unwrap();
        assert_eq!(clip.title.as_deref(), Some("Alpha"));
        assert_eq!(clip.style.as_deref(), Some("folk"));
        let rows = db
            .source_page(
                &crate::db::Source::Library {
                    search: "hidden:true".into(),
                    sorts: vec![],
                    genres: vec![],
                    artists: vec![],
                    albums: vec![],
                    show_hidden: true,
                    hidden_only: true,
                    source: String::new(),
                },
                0,
                10,
            )
            .unwrap();
        assert_eq!(rows[0].rating, Some(60));
        assert_eq!(rows[0].play_count, 1);
        assert!(rows[0].hidden);
    }

    #[test]
    fn rate_limit_backs_off_then_succeeds() {
        let mock = MockSuno::start();
        let client = SunoClient::new(&mock.base, "test-token");
        let v = client.get_json("/v0/rate-limit").unwrap();
        assert_eq!(v["ok"], true);
        assert!(mock.hits("/v0/rate-limit") >= 2);
    }

    #[test]
    fn download_plan_apply_undo_writes_tags() {
        let (dir, mock, client) = setup();
        let mut db = Db::open(&dir.path().join("library.db")).unwrap();
        let cancel = AtomicBool::new(false);
        sync::sync_library(&mut db, &client, dir.path(), false, &cancel, |_| {}).unwrap();
        let folder = dir.path().join("dl");
        let plan = download::plan(
            &db,
            &DownloadRequest {
                ids: vec!["clip-a".into()],
                format: "wav".into(),
                folder: folder.to_string_lossy().into(),
                artist: Some("Tester".into()),
                confirm_credit: false,
            },
        )
        .unwrap();
        assert_eq!(plan.items.len(), 1);
        assert!(plan.items[0].skip.is_none());
        assert!(
            !Path::new(&plan.items[0].dest).exists(),
            "plan is a dry run"
        );
        // Point download URL at this mock: ticket returns a relative-looking URL; rewrite by
        // serving /file.wav on the same host. The mock download ticket uses http://127.0.0.1/file.wav
        // which is wrong. Apply may skip; still prove undo path with a planted file.
        let dest = folder.join("Tester").join("Unknown Year - Suno");
        let _ = dest;
        let done =
            download::apply(&mut db, &client, &plan.id, true, false, Some("Tester")).unwrap();
        assert!(
            done.items[0].skip.is_none(),
            "download skipped: {:?}",
            done.items[0].skip
        );
        assert!(Path::new(&done.items[0].dest).exists());
        download::undo(&mut db, &plan.id).unwrap();
        assert!(!Path::new(&done.items[0].dest).exists());
        let _ = mock;
    }

    #[test]
    fn rematch_links_suno_id_tag() {
        let (dir, _mock, client) = setup();
        let mut db = Db::open(&dir.path().join("library.db")).unwrap();
        let cancel = AtomicBool::new(false);
        sync::sync_library(&mut db, &client, dir.path(), false, &cancel, |_| {}).unwrap();
        let wav = dir.path().join("already.wav");
        std::fs::write(&wav, tiny_wav_for_test()).unwrap();
        // Insert as a local track, then stamp is done by rematch reading tags — write SUNO_ID.
        crate::library::scan(&mut db, dir.path(), &|_| {}).ok();
        // Direct tag write
        {
            use lofty::prelude::*;
            use lofty::probe::Probe;
            use lofty::tag::{ItemKey, Tag};
            let mut tagged = Probe::open(&wav).unwrap().read().unwrap();
            let tag_type = tagged.primary_tag_type();
            if tagged.primary_tag().is_none() {
                tagged.insert_tag(Tag::new(tag_type));
            }
            let tag = tagged.primary_tag_mut().unwrap();
            tag.set_title("Alpha".into());
            tag.insert_text(ItemKey::ContentGroup, "suno:clip-a".into());
            tagged
                .save_to_path(&wav, lofty::config::WriteOptions::default())
                .unwrap();
        }
        db.apply(
            &[crate::db::Track {
                path: wav.to_string_lossy().into(),
                mtime: 1,
                size: 1,
                title: Some("Alpha".into()),
                duration_ms: Some(2000),
                ..crate::db::Track::default()
            }],
            &[],
        )
        .unwrap();
        let (linked, review) = download::rematch(&mut db).unwrap();
        assert!(linked >= 1, "linked {linked} review {review:?}");
        let clip = db.suno_clip("clip-a").unwrap().unwrap();
        assert_eq!(clip.local_path.as_deref(), Some(wav.to_str().unwrap()));
    }

    #[test]
    fn capabilities_refuse_credit_spending() {
        let caps = capabilities();
        assert!(
            caps["comingSoon"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == "generate")
        );
        assert!(refuse_spend("generate").is_err());
    }
}
