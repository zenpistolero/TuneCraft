//! Filename-derived titles: when tags leave the title empty, the file stem is used. A leading
//! track number (and optional disc number) is stripped so "16 My Toy Soldier" becomes
//! "My Toy Soldier" with track 16. Four-digit years and names that are only a number are kept.

/// What a file stem contributed after the track-number prefix was considered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilenameTitle {
    pub title: String,
    pub track_no: Option<i64>,
    pub disc_no: Option<i64>,
}

/// Parses a file stem. `title` is always non-empty when `stem` is.
pub fn parse_filename_title(stem: &str) -> FilenameTitle {
    let stem = stem.trim();
    if stem.is_empty() {
        return FilenameTitle {
            title: String::new(),
            track_no: None,
            disc_no: None,
        };
    }
    if let Some(parsed) = disc_and_track(stem) {
        return parsed;
    }
    if let Some(parsed) = track_only(stem) {
        return parsed;
    }
    FilenameTitle {
        title: stem.to_string(),
        track_no: None,
        disc_no: None,
    }
}

/// True when `title` is missing or is exactly the file stem (the fallback the scanner uses).
pub fn title_is_filename(title: Option<&str>, stem: &str) -> bool {
    match title.map(str::trim).filter(|s| !s.is_empty()) {
        None => true,
        Some(t) => t == stem,
    }
}

fn disc_and_track(stem: &str) -> Option<FilenameTitle> {
    let (disc, rest) = take_digits(stem, 1, 2)?;
    let rest = rest.strip_prefix('-').or_else(|| rest.strip_prefix('.'))?;
    let (track, rest) = take_digits(rest, 1, 3)?;
    let title = strip_separator(rest)?;
    if title.is_empty() || title.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(FilenameTitle {
        title: title.to_string(),
        track_no: Some(track),
        disc_no: Some(disc),
    })
}

fn track_only(stem: &str) -> Option<FilenameTitle> {
    let (track, rest) = take_digits(stem, 1, 3)?;
    // Four or more leading digits are treated as a year or as part of the title.
    if rest.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        return None;
    }
    let title = strip_separator(rest)?;
    if title.is_empty() {
        return None;
    }
    Some(FilenameTitle {
        title: title.to_string(),
        track_no: Some(track),
        disc_no: None,
    })
}

fn take_digits(s: &str, min: usize, max: usize) -> Option<(i64, &str)> {
    let n = s.chars().take_while(|c| c.is_ascii_digit()).count();
    if n < min || n > max {
        return None;
    }
    let (digits, rest) = s.split_at(n);
    Some((digits.parse().ok()?, rest))
}

/// A separator is required: spaces, or one of `-`, `.`, `_` with optional spaces around it.
fn strip_separator(rest: &str) -> Option<&str> {
    let had_space = rest.starts_with(|c: char| c.is_whitespace());
    let mut s = rest.trim_start();
    if let Some(first) = s.chars().next()
        && matches!(first, '-' | '.' | '_')
    {
        s = s[first.len_utf8()..].trim_start();
    } else if !had_space {
        return None;
    }
    let title = s.trim();
    (!title.is_empty()).then_some(title)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(stem: &str) -> FilenameTitle {
        parse_filename_title(stem)
    }

    #[test]
    fn strips_common_track_prefixes() {
        assert_eq!(
            p("16 My Toy Soldier"),
            FilenameTitle {
                title: "My Toy Soldier".into(),
                track_no: Some(16),
                disc_no: None
            }
        );
        assert_eq!(
            p("01 - Opening Track"),
            FilenameTitle {
                title: "Opening Track".into(),
                track_no: Some(1),
                disc_no: None
            }
        );
        assert_eq!(
            p("02. Song Name"),
            FilenameTitle {
                title: "Song Name".into(),
                track_no: Some(2),
                disc_no: None
            }
        );
        assert_eq!(
            p("1-03 Song"),
            FilenameTitle {
                title: "Song".into(),
                track_no: Some(3),
                disc_no: Some(1)
            }
        );
        assert_eq!(p("03_Hidden").title, "Hidden");
        assert_eq!(p("7.Title").track_no, Some(7));
    }

    #[test]
    fn keeps_years_and_bare_numbers() {
        assert_eq!(p("1999").title, "1999");
        assert_eq!(p("1999").track_no, None);
        assert_eq!(p("2001 Space Odyssey").title, "2001 Space Odyssey");
        assert_eq!(p("2001 Space Odyssey").track_no, None);
        assert_eq!(p("21 Guns").title, "Guns");
        assert_eq!(p("21 Guns").track_no, Some(21));
        assert_eq!(p("Song Name").title, "Song Name");
        assert_eq!(p("Song Name").track_no, None);
        assert_eq!(p("100").title, "100");
        assert_eq!(p("Track 01").title, "Track 01");
    }

    #[test]
    fn title_is_filename_only_when_it_matches_the_stem() {
        assert!(title_is_filename(None, "a"));
        assert!(title_is_filename(Some("a"), "a"));
        assert!(!title_is_filename(Some("Real Title"), "01 Real Title"));
    }
}
