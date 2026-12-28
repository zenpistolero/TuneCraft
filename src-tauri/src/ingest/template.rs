//! Path and filename templates for the organizer.
//!
//! Tokens: `{album_artist}`, `{artist}`, `{album}`, `{year}`, `{disc}`, `{disc2}`, `{track}`,
//! `{track2}`, `{title}`, `{ext}`, `{genre}`. Missing tags use documented fallbacks. Every
//! rendered path segment is sanitized so the result is safe on Windows, macOS and Linux.

use std::path::{Path, PathBuf};

/// Tag values used to fill a template.
#[derive(Debug, Clone, Default)]
pub struct TemplateTags {
    pub album_artist: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub year: Option<i64>,
    pub disc: Option<i64>,
    pub track: Option<i64>,
    pub title: Option<String>,
    pub ext: String,
    pub genre: Option<String>,
    pub multi_disc: bool,
}

/// Default folder layout: `Album Artist/Year - Album`.
pub const DEFAULT_FOLDER: &str = "{album_artist}/{year} - {album}";
/// Default file name: `06 - Title.flac`.
pub const DEFAULT_FILENAME: &str = "{track2} - {title}.{ext}";

const SEGMENT_MAX: usize = 200;

/// Renders a folder template into sanitized path segments.
pub fn render_folder(template: &str, tags: &TemplateTags) -> Vec<String> {
    let rendered = render_tokens(template, tags, false);
    rendered
        .split(['/', '\\'])
        .map(sanitize_segment)
        .filter(|s| !s.is_empty())
        .collect()
}

/// Renders a filename template (one path segment, including extension).
pub fn render_filename(template: &str, tags: &TemplateTags, disc_prefix: bool) -> String {
    let mut body = render_tokens(template, tags, true);
    if disc_prefix && tags.multi_disc {
        let disc = tags.disc.unwrap_or(1);
        if !body.starts_with(&format!("{disc}-")) && !body.starts_with(&format!("{disc:02}-")) {
            body = format!("{disc}-{body}");
        }
    }
    let mut name = sanitize_segment(&body);
    if name.is_empty() {
        name = "untitled".into();
    }
    let ext = sanitize_segment(&tags.ext);
    if !ext.is_empty() && !name.to_ascii_lowercase().ends_with(&format!(".{ext}")) {
        name = format!("{name}.{ext}");
    }
    name
}

/// Destination path under `root` from folder + filename templates.
pub fn destination_path(
    root: &Path,
    folder_template: &str,
    filename_template: &str,
    tags: &TemplateTags,
    disc_prefix: bool,
) -> PathBuf {
    let mut path = root.to_path_buf();
    for seg in render_folder(folder_template, tags) {
        path.push(seg);
    }
    path.push(render_filename(filename_template, tags, disc_prefix));
    path
}

fn render_tokens(template: &str, tags: &TemplateTags, filename: bool) -> String {
    let album_artist = fallback(
        tags.album_artist.as_deref(),
        tags.artist.as_deref(),
        "Unknown Artist",
    );
    let artist = fallback(
        tags.artist.as_deref(),
        tags.album_artist.as_deref(),
        "Unknown Artist",
    );
    let album = fallback(tags.album.as_deref(), None, "Unknown Album");
    let title = fallback(tags.title.as_deref(), None, "Unknown Title");
    let genre = fallback(tags.genre.as_deref(), None, "Unknown Genre");
    let year = tags
        .year
        .filter(|y| *y > 0)
        .map(|y| y.to_string())
        .unwrap_or_default();
    let disc = tags.disc.filter(|d| *d > 0).unwrap_or(1);
    let track = tags.track.filter(|t| *t > 0).unwrap_or(0);
    let ext = tags.ext.trim_start_matches('.').to_ascii_lowercase();

    let mut out = template.to_string();
    let pairs = [
        ("{album_artist}", album_artist),
        ("{albumartist}", album_artist),
        ("{artist}", artist),
        ("{album}", album),
        ("{year}", year.as_str()),
        ("{disc2}", &format!("{disc:02}")),
        ("{disc}", &disc.to_string()),
        ("{track2}", &format!("{track:02}")),
        ("{track}", &track.to_string()),
        ("{title}", title),
        ("{ext}", ext.as_str()),
        ("{genre}", genre),
    ];
    for (token, value) in pairs {
        out = replace_ci(&out, token, value);
    }
    if !filename {
        out = tidy_folder_text(&out);
    }
    out
}

fn fallback<'a>(primary: Option<&'a str>, secondary: Option<&'a str>, default: &'a str) -> &'a str {
    primary
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| secondary.map(str::trim).filter(|s| !s.is_empty()))
        .unwrap_or(default)
}

fn replace_ci(hay: &str, token: &str, value: &str) -> String {
    let lower = hay.to_ascii_lowercase();
    let needle = token.to_ascii_lowercase();
    let mut out = String::new();
    let mut rest = hay;
    let mut rest_lower = lower.as_str();
    while let Some(i) = rest_lower.find(&needle) {
        out.push_str(&rest[..i]);
        out.push_str(value);
        rest = &rest[i + token.len()..];
        rest_lower = &rest_lower[i + needle.len()..];
    }
    out.push_str(rest);
    out
}

fn tidy_folder_text(s: &str) -> String {
    let mut t = s.replace("  ", " ");
    t = t.replace(" -  - ", " - ");
    t = t.replace("/ - ", "/");
    t = t.replace("/- ", "/");
    let trimmed = t.trim();
    let trimmed = trimmed.strip_prefix("- ").unwrap_or(trimmed);
    let trimmed = trimmed.strip_prefix('-').unwrap_or(trimmed);
    trimmed.trim().to_string()
}

/// Makes one path segment safe on Windows, macOS and Linux.
pub fn sanitize_segment(raw: &str) -> String {
    let mut s: String = raw
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    s = collapse_ws(&s);
    s = s.trim().trim_end_matches(['.', ' ']).to_string();
    if s.is_empty() {
        return String::new();
    }
    if is_reserved_windows_name(&s) {
        s = format!("_{s}");
    }
    if s.chars().count() > SEGMENT_MAX {
        s = truncate_segment(&s, SEGMENT_MAX);
        s = s.trim_end_matches(['.', ' ']).to_string();
    }
    s
}

fn collapse_ws(s: &str) -> String {
    let mut out = String::new();
    let mut prev_space = false;
    for c in s.chars() {
        if c.is_whitespace() {
            if !prev_space {
                out.push(' ');
            }
            prev_space = true;
        } else {
            out.push(c);
            prev_space = false;
        }
    }
    out
}

fn truncate_segment(s: &str, max: usize) -> String {
    if let Some((stem, ext)) = s.rsplit_once('.')
        && !stem.is_empty()
        && ext.len() <= 8
        && ext.chars().all(|c| c.is_ascii_alphanumeric())
    {
        let keep = max.saturating_sub(ext.len() + 1);
        let stem: String = stem.chars().take(keep).collect();
        return format!("{stem}.{ext}");
    }
    s.chars().take(max).collect()
}

/// True for Windows device names, with or without an extension (`CON`, `con.txt`).
pub fn is_reserved_windows_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    let upper = stem.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL") || is_com_or_lpt(&upper)
}

fn is_com_or_lpt(upper: &str) -> bool {
    let rest = if let Some(r) = upper.strip_prefix("COM") {
        r
    } else if let Some(r) = upper.strip_prefix("LPT") {
        r
    } else {
        return false;
    };
    matches!(rest, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
}

/// Picks a free destination. `taken` holds paths already claimed in this plan.
pub fn resolve_collision(
    desired: &Path,
    policy: &str,
    taken: &std::collections::HashSet<String>,
) -> Collision {
    let desired_s = desired.to_string_lossy().into_owned();
    if !path_taken(desired, &desired_s, taken) {
        return Collision::Use(desired.to_path_buf());
    }
    match policy {
        "append_number" => {
            for n in 2..10_000 {
                let candidate = numbered_path(desired, n);
                let key = candidate.to_string_lossy().into_owned();
                if !path_taken(&candidate, &key, taken) {
                    return Collision::Use(candidate);
                }
            }
            Collision::Skip("could not find a free numbered name".into())
        }
        "quarantine_duplicate" => Collision::Quarantine,
        _ => Collision::Skip(format!("destination exists: {desired_s}")),
    }
}

/// Outcome of collision handling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Collision {
    Use(PathBuf),
    Skip(String),
    Quarantine,
}

fn path_taken(path: &Path, key: &str, taken: &std::collections::HashSet<String>) -> bool {
    taken.contains(key) || path.exists()
}

fn numbered_path(path: &Path, n: u32) -> PathBuf {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = path.extension().and_then(|s| s.to_str());
    let name = match ext {
        Some(ext) if !ext.is_empty() => format!("{stem} ({n}).{ext}"),
        _ => format!("{stem} ({n})"),
    };
    path.with_file_name(sanitize_segment(&name))
}

/// Live example used by the UI help text.
pub fn example_preview(folder: &str, filename: &str, disc_prefix: bool) -> String {
    let tags = TemplateTags {
        album_artist: Some("Pink Floyd".into()),
        artist: Some("Pink Floyd".into()),
        album: Some("The Dark Side of the Moon".into()),
        year: Some(1973),
        disc: Some(1),
        track: Some(6),
        title: Some("Money".into()),
        ext: "flac".into(),
        genre: Some("Rock".into()),
        multi_disc: false,
    };
    let folder_t = if folder.trim().is_empty() {
        DEFAULT_FOLDER
    } else {
        folder
    };
    let file_t = if filename.trim().is_empty() {
        DEFAULT_FILENAME
    } else {
        filename
    };
    destination_path(Path::new(""), folder_t, file_t, &tags, disc_prefix)
        .to_string_lossy()
        .trim_start_matches(['/', '\\'])
        .replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn tags() -> TemplateTags {
        TemplateTags {
            album_artist: Some("Pink Floyd".into()),
            artist: Some("Pink Floyd".into()),
            album: Some("The Dark Side of the Moon".into()),
            year: Some(1973),
            disc: Some(1),
            track: Some(6),
            title: Some("Money".into()),
            ext: "flac".into(),
            genre: Some("Rock".into()),
            multi_disc: false,
        }
    }

    #[test]
    fn default_template_matches_the_documented_example() {
        assert_eq!(
            example_preview(DEFAULT_FOLDER, DEFAULT_FILENAME, false),
            "Pink Floyd/1973 - The Dark Side of the Moon/06 - Money.flac"
        );
    }

    #[test]
    fn missing_tags_use_fallbacks() {
        let t = TemplateTags {
            ext: "mp3".into(),
            ..TemplateTags::default()
        };
        let folder = render_folder(DEFAULT_FOLDER, &t);
        assert_eq!(folder, vec!["Unknown Artist", "Unknown Album"]);
        let name = render_filename(DEFAULT_FILENAME, &t, false);
        assert_eq!(name, "00 - Unknown Title.mp3");
    }

    #[test]
    fn windows_reserved_and_illegal_chars_are_sanitized() {
        assert_eq!(sanitize_segment("CON"), "_CON");
        assert_eq!(sanitize_segment("prn.txt"), "_prn.txt");
        assert_eq!(sanitize_segment("COM1"), "_COM1");
        assert_eq!(sanitize_segment("LPT9.log"), "_LPT9.log");
        assert_eq!(sanitize_segment("a<b>:c?.mp3"), "a_b__c_.mp3");
        assert_eq!(sanitize_segment("trailing. "), "trailing");
        assert_eq!(sanitize_segment("  lots   of   space  "), "lots of space");
        assert!(is_reserved_windows_name("nul"));
        assert!(!is_reserved_windows_name("console"));
    }

    #[test]
    fn disc_prefix_is_added_for_multi_disc_albums() {
        let mut t = tags();
        t.multi_disc = true;
        t.disc = Some(2);
        t.track = Some(3);
        t.title = Some("Time".into());
        assert_eq!(
            render_filename(DEFAULT_FILENAME, &t, true),
            "2-03 - Time.flac"
        );
        assert_eq!(
            render_filename(DEFAULT_FILENAME, &t, false),
            "03 - Time.flac"
        );
    }

    #[test]
    fn collision_append_number_and_skip() {
        let dir = std::env::temp_dir().join(format!("tunecraft-collide-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("song.flac");
        std::fs::write(&dest, b"x").unwrap();
        let taken = HashSet::new();
        match resolve_collision(&dest, "append_number", &taken) {
            Collision::Use(p) => assert!(p.ends_with("song (2).flac"), "{}", p.display()),
            other => panic!("{other:?}"),
        }
        match resolve_collision(&dest, "skip", &taken) {
            Collision::Skip(_) => {}
            other => panic!("{other:?}"),
        }
        match resolve_collision(&dest, "quarantine_duplicate", &taken) {
            Collision::Quarantine => {}
            other => panic!("{other:?}"),
        }
        std::fs::remove_dir_all(dir).ok();
    }
}
