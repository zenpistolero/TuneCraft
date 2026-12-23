//! Read and write tags and cover art on one audio file.
//!
//! Writes never touch the original in place: the file is copied to a temp name in the same
//! folder, lofty writes the copy, and the copy replaces the original. On Windows a rename cannot
//! overwrite, so the original is moved aside first and restored if the replace fails.

use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};

use lofty::config::WriteOptions;
use lofty::file::TaggedFileExt;
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::prelude::*;
use lofty::probe::Probe;
use lofty::tag::items::Timestamp;
use lofty::tag::{ItemKey, Tag};
use sha2::{Digest, Sha256};

use super::{CoverInfo, FieldChange, TagChanges, TagSnapshot};

/// Cover files larger than this are refused.
pub const COVER_MAX_BYTES: u64 = 8 * 1024 * 1024;

const WRITE_EXTS: &[&str] = &[
    "mp3", "flac", "m4a", "aac", "alac", "ogg", "oga", "opus", "wav", "aif", "aiff", "aifc",
];

/// Why a file cannot be written. None means it can.
pub fn skip_reason(path: &Path) -> Option<String> {
    if !path.exists() {
        return Some("file is missing or offline".into());
    }
    let ext = ext_of(path);
    if matches!(ext.as_str(), "wma" | "asf") {
        return Some("WMA/ASF tags cannot be written".into());
    }
    if !WRITE_EXTS.contains(&ext.as_str()) {
        return Some(format!("unsupported format (.{ext})"));
    }
    if OpenOptions::new().write(true).open(path).is_err() {
        return Some("file is read-only".into());
    }
    if Probe::open(path).and_then(|p| p.read()).is_err() {
        return Some("file is corrupt or unreadable".into());
    }
    None
}

pub fn ext_of(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// Current tags and cover summary, read from the file.
pub fn read_snapshot(path: &Path) -> Result<(TagSnapshot, CoverInfo, Vec<StoredPicture>), String> {
    let tagged = lofty::read_from_path(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag());
    let snap = match tag {
        Some(tag) => snapshot_of(tag),
        None => TagSnapshot::default(),
    };
    let pictures = tag.map(pictures_of).unwrap_or_default();
    let cover = cover_info(&pictures);
    Ok((snap, cover, pictures))
}

fn snapshot_of(tag: &Tag) -> TagSnapshot {
    let text = |v: Option<std::borrow::Cow<'_, str>>| {
        v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    };
    TagSnapshot {
        title: text(tag.title()),
        artist: text(tag.artist()),
        album_artist: tag
            .get_string(ItemKey::AlbumArtist)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from),
        album: text(tag.album()),
        year: tag.date().map(|d| i64::from(d.year)),
        track_number: tag.track().map(i64::from),
        disc_number: tag.disk().map(i64::from),
        genre: text(tag.genre()),
        comment: text(tag.comment()),
    }
}

/// One embedded picture, kept for undo.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredPicture {
    pub pic_type: String,
    pub mime: String,
    pub data: Vec<u8>,
}

fn pictures_of(tag: &Tag) -> Vec<StoredPicture> {
    tag.pictures()
        .iter()
        .map(|p| StoredPicture {
            pic_type: format!("{:?}", p.pic_type()),
            mime: p
                .mime_type()
                .map(|m| m.as_str().to_string())
                .unwrap_or_default(),
            data: p.data().to_vec(),
        })
        .collect()
}

pub fn cover_info(pictures: &[StoredPicture]) -> CoverInfo {
    let pic = pictures
        .iter()
        .find(|p| p.pic_type == "CoverFront")
        .or_else(|| pictures.first());
    match pic {
        Some(p) => CoverInfo {
            present: true,
            mime: if p.mime.is_empty() {
                None
            } else {
                Some(p.mime.clone())
            },
            bytes: p.data.len() as u64,
            hash: Some(hex(&Sha256::digest(&p.data))),
        },
        None => CoverInfo::default(),
    }
}

pub fn pictures_hash(pictures: &[StoredPicture]) -> Option<String> {
    if pictures.is_empty() {
        return None;
    }
    let blob = pack_pictures(pictures);
    Some(hex(&Sha256::digest(&blob)))
}

pub fn pack_pictures(pictures: &[StoredPicture]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(pictures.len() as u32).to_le_bytes());
    for p in pictures {
        push_bytes(&mut out, p.pic_type.as_bytes());
        push_bytes(&mut out, p.mime.as_bytes());
        out.extend_from_slice(&(p.data.len() as u32).to_le_bytes());
        out.extend_from_slice(&p.data);
    }
    out
}

pub fn unpack_pictures(blob: &[u8]) -> Result<Vec<StoredPicture>, String> {
    if blob.is_empty() {
        return Ok(Vec::new());
    }
    let mut i = 0;
    let n = read_u32(blob, &mut i)? as usize;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let pic_type = read_str(blob, &mut i)?;
        let mime = read_str(blob, &mut i)?;
        let len = read_u32(blob, &mut i)? as usize;
        let data = blob
            .get(i..i + len)
            .ok_or_else(|| "truncated picture journal".to_string())?
            .to_vec();
        i += len;
        out.push(StoredPicture {
            pic_type,
            mime,
            data,
        });
    }
    Ok(out)
}

fn push_bytes(out: &mut Vec<u8>, b: &[u8]) {
    out.push(b.len() as u8);
    out.extend_from_slice(b);
}

fn read_u32(blob: &[u8], i: &mut usize) -> Result<u32, String> {
    let slice = blob
        .get(*i..*i + 4)
        .ok_or_else(|| "truncated picture journal".to_string())?;
    *i += 4;
    Ok(u32::from_le_bytes(slice.try_into().unwrap()))
}

fn read_str(blob: &[u8], i: &mut usize) -> Result<String, String> {
    let len = *blob
        .get(*i)
        .ok_or_else(|| "truncated picture journal".to_string())? as usize;
    *i += 1;
    let slice = blob
        .get(*i..*i + len)
        .ok_or_else(|| "truncated picture journal".to_string())?;
    *i += len;
    String::from_utf8(slice.to_vec()).map_err(|e| e.to_string())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Loads a JPEG or PNG cover from disk, with a size cap.
pub fn load_cover_file(path: &Path) -> Result<(Vec<u8>, MimeType, CoverInfo), String> {
    let meta = fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.len() > COVER_MAX_BYTES {
        return Err(format!(
            "cover art is {} bytes; the limit is {} bytes (8 MB)",
            meta.len(),
            COVER_MAX_BYTES
        ));
    }
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mime = if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        MimeType::Jpeg
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        MimeType::Png
    } else {
        return Err("cover art must be a JPEG or PNG file".into());
    };
    image::load_from_memory(&bytes).map_err(|_| "cover art could not be decoded as an image")?;
    let info = CoverInfo {
        present: true,
        mime: Some(mime.as_str().to_string()),
        bytes: bytes.len() as u64,
        hash: Some(hex(&Sha256::digest(&bytes))),
    };
    Ok((bytes, mime, info))
}

/// Apply field and cover changes to a snapshot (preview only).
pub fn preview_after(
    before: &TagSnapshot,
    before_cover: &CoverInfo,
    changes: &TagChanges,
    new_cover: Option<&CoverInfo>,
    remove_cover: bool,
) -> (TagSnapshot, CoverInfo) {
    let mut after = before.clone();
    apply_text(&mut after.title, &changes.title);
    apply_text(&mut after.artist, &changes.artist);
    apply_text(&mut after.album_artist, &changes.album_artist);
    apply_text(&mut after.album, &changes.album);
    apply_text(&mut after.genre, &changes.genre);
    apply_text(&mut after.comment, &changes.comment);
    apply_num(&mut after.year, &changes.year);
    apply_num(&mut after.track_number, &changes.track_number);
    apply_num(&mut after.disc_number, &changes.disc_number);
    let cover = if remove_cover {
        CoverInfo::default()
    } else if let Some(c) = new_cover {
        c.clone()
    } else {
        before_cover.clone()
    };
    (after, cover)
}

fn apply_text(slot: &mut Option<String>, change: &FieldChange<String>) {
    match change {
        FieldChange::Unchanged => {}
        FieldChange::Clear => *slot = None,
        FieldChange::Set(v) => {
            let t = v.trim();
            *slot = if t.is_empty() {
                None
            } else {
                Some(t.to_string())
            };
        }
    }
}

fn apply_num(slot: &mut Option<i64>, change: &FieldChange<i64>) {
    match change {
        FieldChange::Unchanged => {}
        FieldChange::Clear => *slot = None,
        FieldChange::Set(v) => *slot = Some(*v),
    }
}

/// Writes tags (and optional cover) to `path` via a temp file in the same folder.
pub fn write_file(
    path: &Path,
    changes: &TagChanges,
    cover: Option<(&[u8], MimeType)>,
    remove_cover: bool,
    restore_pictures: Option<&[StoredPicture]>,
    restore_tags: Option<&TagSnapshot>,
) -> Result<(), String> {
    recover_bak(path);
    let tmp = tmp_path(path);
    let _ = fs::remove_file(&tmp);
    fs::copy(path, &tmp).map_err(|e| format!("{}: {e}", path.display()))?;
    if let Ok(meta) = fs::metadata(path) {
        let _ = fs::set_permissions(&tmp, meta.permissions());
        // The copy must be writable even if the original was copied with a read-only bit.
        let mut perms = fs::metadata(&tmp).map_err(|e| e.to_string())?.permissions();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            perms.set_mode(perms.mode() | 0o200);
        }
        #[cfg(not(unix))]
        {
            // On Windows this is the way to clear the read-only attribute.
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
        }
        let _ = fs::set_permissions(&tmp, perms);
    }
    let result = write_into(
        &tmp,
        path,
        changes,
        cover,
        remove_cover,
        restore_pictures,
        restore_tags,
    );
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    replace_with(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

fn read_tagged(path: &Path, hint: &Path) -> Result<lofty::file::TaggedFile, String> {
    let probe = Probe::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let probe = if let Some(ft) =
        crate::magic::from_extension(&ext_of(hint)).and_then(|c| c.lofty_type())
    {
        probe.set_file_type(ft)
    } else {
        probe
            .guess_file_type()
            .map_err(|e| format!("{}: {e}", path.display()))?
    };
    probe.read().map_err(|e| format!("{}: {e}", path.display()))
}

fn write_into(
    path: &Path,
    hint: &Path,
    changes: &TagChanges,
    cover: Option<(&[u8], MimeType)>,
    remove_cover: bool,
    restore_pictures: Option<&[StoredPicture]>,
    restore_tags: Option<&TagSnapshot>,
) -> Result<(), String> {
    let mut tagged = read_tagged(path, hint)?;
    if tagged.primary_tag().is_none() && tagged.first_tag().is_none() {
        let tag_type = tagged.primary_tag_type();
        tagged.insert_tag(Tag::new(tag_type));
    }
    let tag = if tagged.primary_tag_mut().is_some() {
        tagged.primary_tag_mut()
    } else {
        tagged.first_tag_mut()
    }
    .ok_or_else(|| format!("{}: no tag to write", path.display()))?;

    if let Some(snap) = restore_tags {
        write_snapshot(tag, snap);
    } else {
        apply_changes(tag, changes)?;
    }

    if let Some(pics) = restore_pictures {
        while !tag.pictures().is_empty() {
            tag.remove_picture(0);
        }
        for p in pics {
            tag.push_picture(picture_from_stored(p));
        }
    } else if remove_cover {
        while !tag.pictures().is_empty() {
            tag.remove_picture(0);
        }
    } else if let Some((bytes, mime)) = cover {
        while !tag.pictures().is_empty() {
            tag.remove_picture(0);
        }
        let picture = Picture::unchecked(bytes.to_vec())
            .pic_type(PictureType::CoverFront)
            .mime_type(mime)
            .build();
        tag.push_picture(picture);
    }

    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    tagged
        .save_to(&mut file, WriteOptions::default())
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn apply_changes(tag: &mut Tag, changes: &TagChanges) -> Result<(), String> {
    apply_title(tag, &changes.title);
    apply_artist(tag, &changes.artist);
    match &changes.album_artist {
        FieldChange::Unchanged => {}
        FieldChange::Clear => tag.remove_key(ItemKey::AlbumArtist),
        FieldChange::Set(v) if v.trim().is_empty() => tag.remove_key(ItemKey::AlbumArtist),
        FieldChange::Set(v) => {
            tag.insert_text(ItemKey::AlbumArtist, v.trim().to_string());
        }
    }
    apply_album(tag, &changes.album);
    apply_genre(tag, &changes.genre);
    apply_comment(tag, &changes.comment);
    match changes.year {
        FieldChange::Unchanged => {}
        FieldChange::Clear => tag.remove_date(),
        FieldChange::Set(y) => {
            let year = u16::try_from(y).map_err(|_| format!("year {y} is out of range"))?;
            tag.set_date(Timestamp {
                year,
                month: None,
                day: None,
                hour: None,
                minute: None,
                second: None,
            });
        }
    }
    match changes.track_number {
        FieldChange::Unchanged => {}
        FieldChange::Clear => tag.remove_track(),
        FieldChange::Set(n) => {
            let n = u32::try_from(n).map_err(|_| format!("track number {n} is out of range"))?;
            tag.set_track(n);
        }
    }
    match changes.disc_number {
        FieldChange::Unchanged => {}
        FieldChange::Clear => tag.remove_disk(),
        FieldChange::Set(n) => {
            let n = u32::try_from(n).map_err(|_| format!("disc number {n} is out of range"))?;
            tag.set_disk(n);
        }
    }
    Ok(())
}

fn text_value(change: &FieldChange<String>) -> Option<Option<String>> {
    match change {
        FieldChange::Unchanged => None,
        FieldChange::Clear => Some(None),
        FieldChange::Set(v) if v.trim().is_empty() => Some(None),
        FieldChange::Set(v) => Some(Some(v.trim().to_string())),
    }
}

fn apply_title(tag: &mut Tag, change: &FieldChange<String>) {
    match text_value(change) {
        None => {}
        Some(None) => tag.remove_title(),
        Some(Some(v)) => tag.set_title(v),
    }
}

fn apply_artist(tag: &mut Tag, change: &FieldChange<String>) {
    match text_value(change) {
        None => {}
        Some(None) => tag.remove_artist(),
        Some(Some(v)) => tag.set_artist(v),
    }
}

fn apply_album(tag: &mut Tag, change: &FieldChange<String>) {
    match text_value(change) {
        None => {}
        Some(None) => tag.remove_album(),
        Some(Some(v)) => tag.set_album(v),
    }
}

fn apply_genre(tag: &mut Tag, change: &FieldChange<String>) {
    match text_value(change) {
        None => {}
        Some(None) => tag.remove_genre(),
        Some(Some(v)) => tag.set_genre(v),
    }
}

fn apply_comment(tag: &mut Tag, change: &FieldChange<String>) {
    match text_value(change) {
        None => {}
        Some(None) => tag.remove_comment(),
        Some(Some(v)) => tag.set_comment(v),
    }
}

fn write_snapshot(tag: &mut Tag, snap: &TagSnapshot) {
    match snap
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(v) => tag.set_title(v.to_string()),
        None => tag.remove_title(),
    }
    match snap
        .artist
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(v) => tag.set_artist(v.to_string()),
        None => tag.remove_artist(),
    }
    match snap.album_artist.as_deref() {
        Some(v) => {
            tag.insert_text(ItemKey::AlbumArtist, v.to_string());
        }
        None => tag.remove_key(ItemKey::AlbumArtist),
    }
    match snap
        .album
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(v) => tag.set_album(v.to_string()),
        None => tag.remove_album(),
    }
    match snap
        .genre
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(v) => tag.set_genre(v.to_string()),
        None => tag.remove_genre(),
    }
    match snap
        .comment
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(v) => tag.set_comment(v.to_string()),
        None => tag.remove_comment(),
    }
    match snap.year.and_then(|y| u16::try_from(y).ok()) {
        Some(year) => tag.set_date(Timestamp {
            year,
            month: None,
            day: None,
            hour: None,
            minute: None,
            second: None,
        }),
        None => tag.remove_date(),
    }
    match snap.track_number.and_then(|n| u32::try_from(n).ok()) {
        Some(n) => tag.set_track(n),
        None => tag.remove_track(),
    }
    match snap.disc_number.and_then(|n| u32::try_from(n).ok()) {
        Some(n) => tag.set_disk(n),
        None => tag.remove_disk(),
    }
}

fn picture_from_stored(p: &StoredPicture) -> Picture {
    let mime = MimeType::from_str(&p.mime);
    let pic_type = match p.pic_type.as_str() {
        "CoverFront" => PictureType::CoverFront,
        "CoverBack" => PictureType::CoverBack,
        "Icon" => PictureType::Icon,
        "Leaflet" => PictureType::Leaflet,
        "Media" => PictureType::Media,
        "Artist" => PictureType::Artist,
        _ => PictureType::Other,
    };
    Picture::unchecked(p.data.clone())
        .pic_type(pic_type)
        .mime_type(mime)
        .build()
}

fn tmp_path(path: &Path) -> PathBuf {
    sibling_with_ext(path, "tunecraft-tmp")
}

fn bak_path(path: &Path) -> PathBuf {
    sibling_with_ext(path, "tunecraft-bak")
}

/// Hidden sibling without a music extension, so a leftover temp is not scanned as a track.
fn sibling_with_ext(path: &Path, tag: &str) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "track".into());
    path.with_file_name(format!(".{tag}-{name}"))
}

fn recover_bak(path: &Path) {
    let bak = bak_path(path);
    if !path.exists() && bak.exists() {
        let _ = fs::rename(&bak, path);
    }
}

fn replace_with(tmp: &Path, dest: &Path) -> std::io::Result<()> {
    #[cfg(not(windows))]
    {
        fs::rename(tmp, dest)
    }
    #[cfg(windows)]
    {
        let bak = bak_path(dest);
        if dest.exists() {
            let _ = fs::remove_file(&bak);
            fs::rename(dest, &bak)?;
            match fs::rename(tmp, dest) {
                Ok(()) => {
                    let _ = fs::remove_file(&bak);
                    Ok(())
                }
                Err(e) => {
                    let _ = fs::rename(&bak, dest);
                    Err(e)
                }
            }
        } else {
            fs::rename(tmp, dest)
        }
    }
}

/// Tiny helper so tests can build a cover without extra fixtures on disk besides a temp file.
#[cfg(test)]
pub fn write_temp_png(path: &Path) {
    let img = image::RgbImage::from_pixel(2, 2, image::Rgb([20, 40, 60]));
    img.save(path).unwrap();
}
