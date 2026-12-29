//! Low-resolution art upgrade offers from the Cover Art Archive.
//!
//! Detects embedded or folder art below a size threshold and offers a higher-resolution
//! front cover. Applying goes through the existing tag/art plan, confirm and undo journal.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::musicbrainz::MbClient;
use crate::db::{ArtOfferRow, Db};
use crate::tags::{self, CoverChange, PlanRequest};

/// Art whose longest side is below this is treated as low resolution.
pub const LOW_RES_PX: u32 = 500;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtPreview {
    pub path: String,
    pub current_width: Option<u32>,
    pub current_height: Option<u32>,
    pub release_mbid: Option<String>,
    pub available: bool,
    pub preview_path: Option<String>,
}

fn image_dims(bytes: &[u8]) -> Option<(u32, u32)> {
    image::load_from_memory(bytes)
        .ok()
        .map(|img| (img.width(), img.height()))
}

fn folder_cover(path: &Path) -> Option<PathBuf> {
    let dir = path.parent()?;
    for name in ["cover", "folder", "front"] {
        for ext in ["jpg", "jpeg", "png"] {
            let p = dir.join(format!("{name}.{ext}"));
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// Current art bytes and dimensions for a track.
pub fn current_art(path: &Path) -> Option<(Vec<u8>, u32, u32)> {
    if let Ok((_, _, pictures)) = crate::tags::io::read_snapshot(path)
        && let Some(pic) = pictures.first()
        && let Some((w, h)) = image_dims(&pic.data)
    {
        return Some((pic.data.clone(), w, h));
    }
    if let Some(cover) = folder_cover(path)
        && let Ok(bytes) = std::fs::read(&cover)
        && let Some((w, h)) = image_dims(&bytes)
    {
        return Some((bytes, w, h));
    }
    None
}

/// Scan matched tracks and record offers where local art is missing or below `threshold`.
pub fn scan_offers(
    db: &Db,
    client: &MbClient,
    data_dir: &Path,
    threshold: u32,
) -> Result<Vec<ArtOfferRow>, String> {
    let matches = db.list_fp_matches()?;
    let preview_dir = data_dir.join("fp-art");
    std::fs::create_dir_all(&preview_dir).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for m in matches {
        let Some(release) = m.release_mbid.clone() else {
            continue;
        };
        let path = Path::new(&m.path);
        let dims = current_art(path).map(|(_, w, h)| (w, h));
        let low = match dims {
            None => true,
            Some((w, h)) => w.max(h) < threshold,
        };
        if !low {
            continue;
        }
        let available = client.cover_available(db, &release).unwrap_or(false);
        let mut preview_path = None;
        if available && let Ok(Some(bytes)) = client.front_image(&release, 500) {
            let dest = preview_dir.join(format!("{}.jpg", sanitize(&m.path)));
            if std::fs::write(&dest, &bytes).is_ok() {
                preview_path = Some(dest.to_string_lossy().into_owned());
            }
        }
        let row = ArtOfferRow {
            path: m.path.clone(),
            width: dims.map(|(w, _)| w as i64),
            height: dims.map(|(_, h)| h as i64),
            release_mbid: Some(release),
            available,
            preview_path,
            status: "pending".into(),
        };
        db.store_art_offer(&row)?;
        out.push(row);
    }
    Ok(out)
}

fn sanitize(path: &str) -> String {
    path.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

/// Download the full front cover into the app data folder and build a tag/art plan.
pub fn plan_upgrade(
    db: &Db,
    client: &MbClient,
    data_dir: &Path,
    path: &str,
) -> Result<tags::TagEditPlan, String> {
    let offer = db
        .list_art_offers()?
        .into_iter()
        .find(|o| o.path == path)
        .ok_or_else(|| format!("no art offer for {path}"))?;
    let release = offer
        .release_mbid
        .ok_or("offer has no MusicBrainz release id")?;
    let bytes = client
        .front_image(&release, 1200)?
        .ok_or("Cover Art Archive has no front image")?;
    let dir = data_dir.join("fp-art");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dest = dir.join(format!("{}-full.jpg", sanitize(path)));
    std::fs::write(&dest, bytes).map_err(|e| e.to_string())?;
    tags::plan(
        db,
        &PlanRequest {
            paths: vec![path.to_string()],
            cover: Some(CoverChange {
                path: Some(dest.to_string_lossy().into_owned()),
                remove: false,
            }),
            ..PlanRequest::default()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_res_threshold_is_500() {
        assert_eq!(LOW_RES_PX, 500);
        let img = image::RgbImage::from_pixel(200, 200, image::Rgb([1, 2, 3]));
        let mut buf = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
            .unwrap();
        let (w, h) = image_dims(&buf).unwrap();
        assert!(w.max(h) < LOW_RES_PX);
    }
}
