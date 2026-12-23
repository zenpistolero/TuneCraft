//! Album cover art: finds a cover for an album and keeps small JPEG thumbnails in a cache folder
//! inside the app data directory (never in the music folder).
//!
//! Order: a picture embedded in one of the album's files first, then a folder image named cover,
//! folder or front (jpg, jpeg or png) next to the tracks, then the Windows Media Player files
//! (AlbumArt_{GUID}_Large.jpg, then AlbumArtSmall.jpg). When an album is split across folders
//! (Disc 1, Disc 2, or scattered folders that share the same album), every track folder is tried,
//! then the parent of a disc subfolder, then any sibling track's folder. Music files are only
//! read, never written. Thumbnails are made lazily, the first time an album is shown. A cached
//! thumbnail is named after a hash of its source file (path, modified time, size), so changed art
//! is picked up and nothing stale is ever served.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use lofty::config::ParseOptions;
use lofty::picture::PictureType;
use lofty::prelude::*;
use lofty::probe::Probe;

use crate::db::ArtSource;

/// Longest side of a cached thumbnail, in pixels.
pub const THUMB_PX: u32 = 256;
const JPEG_QUALITY: u8 = 82;
const FOLDER_NAMES: [&str; 3] = ["cover", "folder", "front"];
const FOLDER_EXTS: [&str; 3] = ["jpg", "jpeg", "png"];
/// Windows Media Player leaves "AlbumArt_{GUID}_Large.jpg" (best) and "AlbumArtSmall.jpg" (last resort).
const WMP_SMALL: &str = "albumartsmall.jpg";
/// How many embedded pictures of one album are tried before falling back to folder images.
const EMBEDDED_TRIES: usize = 8;
/// How many distinct folders of one album are tried (split-disc albums can have several).
const FOLDER_TRIES: usize = 32;

/// A thumbnail (JPEG bytes) for an album, given its tracks in play order. Reads the cache first.
///
/// "online" is the file name of an applied online cover (see [crate::coverart]); it is used only
/// when the album has no local art, so local art always wins.
pub fn album_thumb(
    data_dir: &Path,
    sources: &[ArtSource],
    online: Option<&str>,
) -> Option<Vec<u8>> {
    let cache = data_dir.join("thumbs");
    let px = THUMB_PX.to_string();

    for s in sources.iter().filter(|s| s.has_art).take(EMBEDDED_TRIES) {
        let key = cache_key(&[
            "embedded",
            &s.path,
            &s.mtime.to_string(),
            &s.size.to_string(),
            &px,
        ]);
        if let Some(hit) = read_cached(&cache, &key) {
            return Some(hit);
        }
        if let Some(jpg) = embedded_picture(Path::new(&s.path)).and_then(|b| make_thumb(&b)) {
            write_cached(&cache, &key, &jpg);
            return Some(jpg);
        }
    }

    for dir in album_art_folders(sources.iter().map(|s| s.path.as_str())) {
        let Some(img) = find_folder_image(&dir) else {
            continue;
        };
        let Ok(meta) = fs::metadata(&img) else {
            continue;
        };
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis());
        let key = cache_key(&[
            "folder",
            &img.to_string_lossy(),
            &mtime.to_string(),
            &meta.len().to_string(),
            &px,
        ]);
        if let Some(hit) = read_cached(&cache, &key) {
            return Some(hit);
        }
        if let Some(jpg) = fs::read(&img).ok().and_then(|b| make_thumb(&b)) {
            write_cached(&cache, &key, &jpg);
            return Some(jpg);
        }
    }
    online.and_then(|file| online_thumb(data_dir, file))
}

/// A thumbnail of a downloaded online cover ("onlineart/<file>" in the app data directory).
pub fn online_thumb(data_dir: &Path, file: &str) -> Option<Vec<u8>> {
    if file.contains(['/', '\\']) || file.contains("..") {
        return None;
    }
    let img = crate::coverart::job::image_dir(data_dir).join(file);
    let meta = fs::metadata(&img).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis());
    let cache = data_dir.join("thumbs");
    let key = cache_key(&[
        "online",
        file,
        &mtime.to_string(),
        &meta.len().to_string(),
        &THUMB_PX.to_string(),
    ]);
    if let Some(hit) = read_cached(&cache, &key) {
        return Some(hit);
    }
    let jpg = make_thumb(&fs::read(&img).ok()?)?;
    write_cached(&cache, &key, &jpg);
    Some(jpg)
}

/// True when any of these files has a folder cover, including the parent of a disc subfolder.
pub fn has_folder_art(paths: &[&str]) -> bool {
    album_art_folders(paths.iter().copied()).any(|d| find_folder_image(&d).is_some())
}

/// Folders to search for an album cover: each track's folder, then the parent of a disc
/// subfolder (`Disc 1`, `CD 2`, …), then remaining unique folders. Indexed album lookups
/// already supply every path that shares the album key, so sibling folders are included.
fn album_art_folders<'a>(
    paths: impl IntoIterator<Item = &'a str>,
) -> impl Iterator<Item = PathBuf> {
    let mut ordered = Vec::new();
    let mut seen = HashSet::new();
    let mut parents = Vec::new();
    for path in paths {
        let Some(dir) = Path::new(path).parent() else {
            continue;
        };
        if seen.insert(dir.to_path_buf()) {
            ordered.push(dir.to_path_buf());
        }
        if is_disc_folder(dir)
            && let Some(parent) = dir.parent()
            && seen.insert(parent.to_path_buf())
        {
            parents.push(parent.to_path_buf());
        }
        if ordered.len() + parents.len() >= FOLDER_TRIES {
            break;
        }
    }
    ordered.into_iter().chain(parents)
}

/// True for names like "Disc 1", "CD2", "Disk 01".
pub fn is_disc_folder(dir: &Path) -> bool {
    let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let n = name.trim().to_ascii_lowercase();
    let Some(rest) = ["disc", "disk", "cd", "dvd"]
        .iter()
        .find_map(|p| n.strip_prefix(p))
    else {
        return false;
    };
    let rest = rest.trim_start_matches([' ', '_', '-', '.']);
    !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())
}

/// The best cover image file in a folder: cover, folder, then front; jpg, jpeg, then png; then
/// the Windows Media Player large and small album art.
pub fn find_folder_image(dir: &Path) -> Option<PathBuf> {
    let mut files: HashMap<String, PathBuf> = HashMap::new();
    for entry in fs::read_dir(dir).ok()?.flatten() {
        if entry.file_type().is_ok_and(|t| t.is_file()) {
            files.insert(
                entry.file_name().to_string_lossy().to_lowercase(),
                entry.path(),
            );
        }
    }
    let named = FOLDER_NAMES
        .iter()
        .flat_map(|n| FOLDER_EXTS.iter().map(move |e| format!("{n}.{e}")))
        .find_map(|name| files.remove(&name));
    if named.is_some() {
        return named;
    }
    // Several large images can exist (one per album GUID); the name order keeps it stable.
    let mut large: Vec<&String> = files
        .keys()
        .filter(|n| n.starts_with("albumart_") && n.ends_with("_large.jpg"))
        .collect();
    large.sort();
    if let Some(name) = large.first().copied().cloned() {
        return files.remove(&name);
    }
    files.remove(WMP_SMALL)
}

/// The front cover (or else the first picture) embedded in a music file's tags.
fn embedded_picture(path: &Path) -> Option<Vec<u8>> {
    let kind = crate::magic::sniff(path);
    if kind == Some(crate::magic::Container::Asf) {
        // WMA/ASF: lofty cannot read them; the project's ASF reader finds WM/Picture.
        return crate::asf::picture(path);
    }
    // Tags and pictures only. Scanning audio properties reads the whole file and dominated the
    // album-art pass; the picture itself does not depend on duration or bitrate.
    let opts = ParseOptions::new().read_properties(false);
    let mut probe = Probe::open(path).ok()?.options(opts);
    if let Some(ft) = kind.and_then(|k| k.lofty_type()) {
        probe = probe.set_file_type(ft);
    }
    let tagged = probe.read().ok()?;
    let pictures: Vec<_> = tagged.tags().iter().flat_map(|t| t.pictures()).collect();
    let pic = pictures
        .iter()
        .find(|p| p.pic_type() == PictureType::CoverFront)
        .or(pictures.first())?;
    Some(pic.data().to_vec())
}

/// Decodes a JPEG, PNG, BMP, GIF or WebP and returns it as a JPEG no larger than THUMB_PX on its longest side.
pub fn make_thumb(bytes: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory(bytes).ok().or_else(|| {
        // Some taggers leave a few junk bytes in front of the image: retry from a JPEG or PNG start.
        let head = &bytes[..bytes.len().min(64)];
        let at = head
            .windows(3)
            .position(|w| w == [0xff, 0xd8, 0xff])
            .or_else(|| head.windows(4).position(|w| w == [0x89, b'P', b'N', b'G']))?;
        image::load_from_memory(&bytes[at..]).ok()
    })?;
    let img = if img.width() <= THUMB_PX && img.height() <= THUMB_PX {
        img
    } else {
        img.thumbnail(THUMB_PX, THUMB_PX)
    };
    let rgb = img.to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)
        .encode(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            image::ExtendedColorType::Rgb8,
        )
        .ok()?;
    Some(out)
}

/// Number of cached thumbnails and their total size in bytes.
pub fn cache_info(data_dir: &Path) -> (u64, u64) {
    let Ok(entries) = fs::read_dir(data_dir.join("thumbs")) else {
        return (0, 0);
    };
    entries
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .fold((0, 0), |(n, bytes), m| (n + 1, bytes + m.len()))
}

/// FNV-1a over the parts, as 16 hex digits.
fn cache_key(parts: &[&str]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for b in part.bytes().chain(std::iter::once(0x1f)) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{h:016x}")
}

fn read_cached(cache: &Path, key: &str) -> Option<Vec<u8>> {
    fs::read(cache.join(format!("{key}.jpg"))).ok()
}

/// Best effort: a failure to cache only means the thumbnail is made again next time.
fn write_cached(cache: &Path, key: &str, jpg: &[u8]) {
    if fs::create_dir_all(cache).is_err() {
        return;
    }
    let tmp = cache.join(format!("{key}.tmp{}", std::process::id()));
    if fs::write(&tmp, jpg).is_ok() && fs::rename(&tmp, cache.join(format!("{key}.jpg"))).is_err() {
        let _ = fs::remove_file(&tmp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lofty::config::WriteOptions;
    use lofty::picture::Picture;
    use lofty::tag::{Tag, TagType};
    use std::io::Cursor;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(w, h, image::Rgb([200, 30, 30]));
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tunecraft-art-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn dims(jpg: &[u8]) -> (u32, u32) {
        let img = image::load_from_memory(jpg).unwrap();
        (img.width(), img.height())
    }

    /// A short silent mono WAV with an ID3 tag holding a PNG cover (in the temp folder only).
    fn wav_with_cover(path: &Path, cover: &[u8]) {
        let data_len = 8820u32;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data_len).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&44100u32.to_le_bytes());
        b.extend_from_slice(&88200u32.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data_len.to_le_bytes());
        b.resize(b.len() + data_len as usize, 0);
        fs::write(path, b).unwrap();
        let mut tag = Tag::new(TagType::Id3v2);
        tag.set_title("T".into());
        let mut pic = Picture::from_reader(&mut Cursor::new(cover)).unwrap();
        pic.set_pic_type(PictureType::CoverFront);
        tag.push_picture(pic);
        tag.save_to_path(path, WriteOptions::default()).unwrap();
    }

    fn source(path: &Path, has_art: bool) -> ArtSource {
        let meta = fs::metadata(path).ok();
        ArtSource {
            path: path.to_string_lossy().into_owned(),
            mtime: 1,
            size: meta.map_or(0, |m| m.len() as i64),
            has_art,
        }
    }

    #[test]
    fn thumbnails_are_scaled_down_but_never_up() {
        let big = make_thumb(&png(600, 400)).unwrap();
        assert_eq!(dims(&big), (256, 171));
        let small = make_thumb(&png(100, 80)).unwrap();
        assert_eq!(dims(&small), (100, 80));
        assert!(make_thumb(b"not an image").is_none());
    }

    #[test]
    fn folder_image_preference_order() {
        let d = temp("order");
        assert_eq!(find_folder_image(&d), None);
        fs::write(d.join("back.jpg"), b"x").unwrap();
        assert_eq!(
            find_folder_image(&d),
            None,
            "only cover, folder and front count"
        );
        fs::write(d.join("Front.PNG"), b"x").unwrap();
        fs::write(d.join("Folder.jpg"), b"x").unwrap();
        let found = find_folder_image(&d).unwrap();
        assert_eq!(
            found.file_name().unwrap().to_string_lossy().to_lowercase(),
            "folder.jpg"
        );
        fs::write(d.join("cover.png"), b"x").unwrap();
        let found = find_folder_image(&d).unwrap();
        assert_eq!(found.file_name().unwrap().to_string_lossy(), "cover.png");
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn embedded_art_wins_then_folder_image_and_the_cache_is_reused() {
        let music = temp("music");
        let data = temp("data");

        // Folder image only: found, cached, and served from the cache the second time.
        let track = music.join("a.mp3");
        fs::write(&track, b"not audio").unwrap();
        fs::write(music.join("cover.png"), png(500, 500)).unwrap();
        let sources = [source(&track, false)];
        let first = album_thumb(&data, &sources, None).expect("folder image is used");
        assert_eq!(dims(&first), (256, 256));
        assert_eq!(cache_info(&data).0, 1);
        fs::remove_file(music.join("cover.png")).unwrap();
        assert!(
            album_thumb(&data, &sources, None).is_none(),
            "no source file, no art"
        );

        // Embedded picture beats a folder image.
        fs::write(music.join("cover.png"), png(500, 500)).unwrap();
        let wav = music.join("b.wav");
        wav_with_cover(&wav, &png(300, 200));
        let sources = [source(&wav, true)];
        let thumb = album_thumb(&data, &sources, None).expect("embedded art is used");
        assert_eq!(
            dims(&thumb),
            (256, 171),
            "the 300x200 embedded picture, not the square folder image"
        );
        let files_after_first = cache_info(&data).0;
        assert_eq!(album_thumb(&data, &sources, None).unwrap(), thumb);
        assert_eq!(
            cache_info(&data).0,
            files_after_first,
            "second call hit the cache"
        );

        // A file that claims art but has none falls back to the folder image.
        let sources = [source(&track, true)];
        assert!(album_thumb(&data, &sources, None).is_some());
        fs::remove_dir_all(music).ok();
        fs::remove_dir_all(data).ok();
    }

    #[test]
    fn windows_media_player_art_is_the_fallback() {
        let dir = std::env::temp_dir().join(format!("tunecraft-wmp-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let touch = |n: &str| fs::write(dir.join(n), b"x").unwrap();
        assert_eq!(find_folder_image(&dir), None);
        touch("AlbumArtSmall.jpg");
        assert_eq!(
            find_folder_image(&dir).unwrap().file_name().unwrap(),
            "AlbumArtSmall.jpg"
        );
        touch("AlbumArt_{ABC}_Small.jpg");
        assert_eq!(
            find_folder_image(&dir).unwrap().file_name().unwrap(),
            "AlbumArtSmall.jpg"
        );
        touch("AlbumArt_{ABC}_Large.jpg");
        assert_eq!(
            find_folder_image(&dir).unwrap().file_name().unwrap(),
            "AlbumArt_{ABC}_Large.jpg"
        );
        touch("Folder.jpg");
        assert_eq!(
            find_folder_image(&dir).unwrap().file_name().unwrap(),
            "Folder.jpg"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn junk_bytes_before_the_image_are_skipped() {
        let img = image::RgbImage::from_pixel(40, 30, image::Rgb([10, 200, 10]));
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let mut bytes = vec![0u8, 0, 3, 0, 0];
        bytes.extend_from_slice(png.get_ref());
        assert!(make_thumb(&bytes).is_some());
        assert!(make_thumb(&[]).is_none());
        assert!(make_thumb(b"not an image at all").is_none());
    }

    #[test]
    fn thumbnails_from_every_decodable_format() {
        let img = image::RgbImage::from_pixel(600, 400, image::Rgb([200, 30, 30]));
        for fmt in [
            image::ImageFormat::Png,
            image::ImageFormat::Jpeg,
            image::ImageFormat::Bmp,
            image::ImageFormat::Gif,
            image::ImageFormat::WebP,
        ] {
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgb8(img.clone())
                .write_to(&mut bytes, fmt)
                .unwrap();
            let thumb =
                make_thumb(bytes.get_ref()).unwrap_or_else(|| panic!("{fmt:?} not decoded"));
            let back = image::load_from_memory(&thumb).unwrap();
            assert_eq!(back.width(), THUMB_PX, "{fmt:?}");
        }
    }

    #[test]
    fn online_cover_is_used_only_when_there_is_no_local_art() {
        let data =
            std::env::temp_dir().join(format!("tunecraft-art-online-{}", std::process::id()));
        let _ = fs::remove_dir_all(&data);
        fs::create_dir_all(data.join("onlineart")).unwrap();
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            600,
            600,
            image::Rgb([10, 200, 10]),
        ))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
        fs::write(data.join("onlineart").join("mb-x.jpg"), &png).unwrap();

        // No local sources at all: the online cover is shown, as a 256 px thumbnail.
        let thumb = album_thumb(&data, &[], Some("mb-x.jpg")).expect("online cover");
        assert_eq!(image::load_from_memory(&thumb).unwrap().width(), THUMB_PX);
        assert!(album_thumb(&data, &[], None).is_none());
        assert!(album_thumb(&data, &[], Some("missing.jpg")).is_none());
        // File names cannot point outside the cache folder.
        assert!(online_thumb(&data, "../settings.json").is_none());

        // A folder image beats the online cover.
        let music = data.join("music");
        fs::create_dir_all(&music).unwrap();
        image::RgbImage::from_pixel(300, 300, image::Rgb([200, 10, 10]))
            .save(music.join("cover.png"))
            .unwrap();
        let sources = [ArtSource {
            path: music.join("a.mp3").to_string_lossy().into_owned(),
            mtime: 1,
            size: 1,
            has_art: false,
        }];
        assert!(has_folder_art(&[&sources[0].path]));
        let local = album_thumb(&data, &sources, Some("mb-x.jpg")).unwrap();
        let px = image::load_from_memory(&local).unwrap().to_rgb8();
        assert!(
            px.get_pixel(5, 5)[0] > 150,
            "red local cover, not the green online one"
        );
        fs::remove_dir_all(data).ok();
    }

    #[test]
    fn disc_folder_names_are_recognised() {
        assert!(is_disc_folder(Path::new("/m/Album/Disc 1")));
        assert!(is_disc_folder(Path::new("/m/Album/CD2")));
        assert!(is_disc_folder(Path::new("/m/Album/disk_03")));
        assert!(!is_disc_folder(Path::new("/m/Album")));
        assert!(!is_disc_folder(Path::new("/m/Album/Disco")));
    }

    #[test]
    fn split_folder_album_finds_parent_sibling_and_embedded_art() {
        let music = temp("split");
        let data = temp("split-data");
        let disc1 = music.join("Disc 1");
        let disc2 = music.join("Disc 2");
        fs::create_dir_all(&disc1).unwrap();
        fs::create_dir_all(&disc2).unwrap();

        // Cover only in the parent album folder: disc subfolders should still find it.
        image::RgbImage::from_pixel(300, 300, image::Rgb([200, 10, 10]))
            .save(music.join("cover.png"))
            .unwrap();
        let t1 = disc1.join("01.mp3");
        let t2 = disc2.join("01.mp3");
        fs::write(&t1, b"not audio").unwrap();
        fs::write(&t2, b"not audio").unwrap();
        let sources = [source(&t1, false), source(&t2, false)];
        assert!(has_folder_art(&[
            sources[0].path.as_str(),
            sources[1].path.as_str()
        ]));
        let thumb = album_thumb(&data, &sources, None).expect("parent folder cover");
        let px = image::load_from_memory(&thumb).unwrap().to_rgb8();
        assert!(px.get_pixel(5, 5)[0] > 150, "red parent cover");

        // Sibling folder art: Disc 2 has the cover, Disc 1 does not, no parent cover.
        fs::remove_file(music.join("cover.png")).unwrap();
        image::RgbImage::from_pixel(280, 280, image::Rgb([10, 200, 10]))
            .save(disc2.join("folder.jpg"))
            .unwrap();
        let data2 = temp("split-data-2");
        let thumb = album_thumb(&data2, &sources, None).expect("sibling disc folder cover");
        let px = image::load_from_memory(&thumb).unwrap().to_rgb8();
        assert!(px.get_pixel(5, 5)[1] > 150, "green sibling cover");

        // Embedded art on a later track still wins over folder images.
        let wav = disc1.join("embedded.wav");
        wav_with_cover(&wav, &png(120, 80));
        let sources = [source(&t1, false), source(&wav, true)];
        let data3 = temp("split-data-3");
        let thumb = album_thumb(&data3, &sources, None).expect("embedded");
        assert_eq!(dims(&thumb), (120, 80));

        fs::remove_dir_all(music).ok();
        fs::remove_dir_all(data).ok();
        fs::remove_dir_all(data2).ok();
        fs::remove_dir_all(data3).ok();
    }
}
