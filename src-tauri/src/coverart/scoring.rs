//! Match scoring: how well a provider's release fits an album in the library.
//!
//! Title and artist similarity count most; year and track count only break ties between editions
//! (reissues and deluxe versions of the same album are common). A release whose title or artist
//! is clearly different can never score high, and an album with no artist is never auto-matched.

use super::{AlbumQuery, Candidate};

/// At or above this a match is applied without asking (and the title and artist must also fit).
pub const AUTO_CONFIDENCE: f64 = 0.88;
/// Below this a candidate is ignored; between this and AUTO_CONFIDENCE it goes to review.
pub const REVIEW_CONFIDENCE: f64 = 0.6;

const VARIOUS: [&str; 4] = ["various artists", "various", "va", "varios artistas"];

/// Lowercase letters and digits separated by single spaces; "&" reads as "and".
pub fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut gap = true;
    for c in s.replace('&', " and ").chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
            gap = false;
        } else if !gap {
            out.push(' ');
            gap = true;
        }
    }
    out.trim_end().to_string()
}

/// An album title without bracketed parts and "disc 1" or "cd 2" endings:
/// "Abbey Road (Remastered) [Disc 2]" becomes "abbey road".
pub fn core_title(s: &str) -> String {
    let mut plain = String::with_capacity(s.len());
    let mut depth = 0u32;
    for c in s.chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 => plain.push(c),
            _ => {}
        }
    }
    let mut words: Vec<String> = normalize(&plain).split(' ').map(str::to_string).collect();
    // Trailing "disc 2", "cd 1", "cd2".
    loop {
        let n = words.len();
        let tail_num = |w: &str| !w.is_empty() && w.chars().all(|c| c.is_ascii_digit());
        let is_marker = |w: &str| matches!(w, "disc" | "disk" | "cd");
        if n >= 3 && is_marker(&words[n - 2]) && tail_num(&words[n - 1]) {
            words.truncate(n - 2);
        } else if n >= 2
            && ["cd", "disc", "disk"]
                .iter()
                .any(|m| words[n - 1].strip_prefix(m).is_some_and(tail_num))
        {
            words.truncate(n - 1);
        } else {
            break;
        }
    }
    words.join(" ")
}

pub fn is_various(artist: &str) -> bool {
    let n = normalize(artist);
    VARIOUS.contains(&n.as_str())
}

/// Artist names compared without a leading "the" and without a "feat." part.
fn artist_forms(s: &str) -> Vec<String> {
    let n = normalize(s);
    let strip = |x: &str| x.strip_prefix("the ").unwrap_or(x).to_string();
    let mut forms = vec![strip(&n)];
    for sep in [" feat ", " featuring ", " ft ", " with ", " and ", " vs "] {
        if let Some((head, _)) = n.split_once(sep) {
            forms.push(strip(head));
        }
    }
    forms
}

/// 0 to 1: the better of whole-string similarity and word-set overlap (word order is ignored).
pub fn similarity(a: &str, b: &str) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    let whole = strsim::normalized_levenshtein(a, b);
    let mut wa: Vec<&str> = a.split(' ').collect();
    let mut wb: Vec<&str> = b.split(' ').collect();
    wa.sort_unstable();
    wb.sort_unstable();
    let sorted = strsim::normalized_levenshtein(&wa.join(" "), &wb.join(" "));
    // "Abbey Road" inside "Abbey Road Sessions": a likely match, worth a look, never confident.
    let (short, long) = if wa.len() <= wb.len() {
        (&wa, &wb)
    } else {
        (&wb, &wa)
    };
    let contained = short.len() >= 2 && short.iter().all(|w| long.contains(w));
    whole.max(sorted).max(if contained { 0.7 } else { 0.0 })
}

/// How well a release fits the album, with the parts that decide whether it may be auto-applied.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Score {
    pub confidence: f64,
    pub title: f64,
    /// None when the album has no artist to compare.
    pub artist: Option<f64>,
}

impl Score {
    /// Good enough to apply without asking.
    pub fn is_confident(&self) -> bool {
        self.confidence >= AUTO_CONFIDENCE
            && self.title >= 0.9
            && self.artist.is_none_or(|a| a >= 0.8)
    }
}

pub fn score(q: &AlbumQuery, c: &Candidate) -> Score {
    let title = similarity(&normalize(&q.album), &normalize(&c.title))
        .max(similarity(&core_title(&q.album), &core_title(&c.title)));

    let q_various = is_various(&q.album_artist);
    let artist = if q.album_artist.trim().is_empty() {
        None
    } else if q_various {
        Some(if is_various(&c.artist) { 1.0 } else { 0.3 })
    } else {
        let mine = artist_forms(&q.album_artist);
        let theirs = artist_forms(&c.artist);
        Some(
            mine.iter()
                .flat_map(|a| theirs.iter().map(move |b| similarity(a, b)))
                .fold(0.0, f64::max),
        )
    };

    let mut sum = 5.0 * title;
    let mut weight = 5.0;
    if let Some(a) = artist {
        sum += 4.0 * a;
        weight += 4.0;
    }
    if let (Some(y), Some(cy)) = (q.year, c.year) {
        sum += 0.5
            * match (y - cy).abs() {
                0 => 1.0,
                1 => 0.85,
                2 => 0.7,
                3..=5 => 0.6,
                _ => 0.5,
            };
        weight += 0.5;
    }
    if let (Some(n), Some(cn)) = (q.tracks, c.track_count) {
        sum += 0.5
            * match (n - cn).abs() {
                0 => 1.0,
                1 => 0.8,
                2..=3 => 0.65,
                _ => 0.5,
            };
        weight += 0.5;
    }
    let mut confidence = sum / weight;
    if title < 0.6 {
        confidence = confidence.min(0.4);
    }
    if artist.is_some_and(|a| a < 0.5) {
        confidence = confidence.min(0.5);
    }
    if artist.is_none() {
        // Generic titles ("Greatest Hits") match countless artists: always ask.
        confidence = confidence.min(0.8);
    }
    Score {
        confidence,
        title,
        artist,
    }
}

/// Scores the candidates (filling in their score fields) and sorts them best first. Ties go to
/// the provider's own ranking, then to the earlier result.
pub fn rank(q: &AlbumQuery, mut cands: Vec<Candidate>) -> Vec<Candidate> {
    for c in &mut cands {
        let s = score(q, c);
        c.confidence = s.confidence;
        c.title_score = s.title;
        c.artist_score = s.artist;
    }
    cands.sort_by(|a, b| {
        b.confidence.total_cmp(&a.confidence).then(
            b.provider_score
                .unwrap_or(0.0)
                .total_cmp(&a.provider_score.unwrap_or(0.0)),
        )
    });
    cands
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(artist: &str, album: &str, year: Option<i64>, tracks: Option<i64>) -> AlbumQuery {
        AlbumQuery {
            album_artist: artist.into(),
            album: album.into(),
            year,
            tracks,
        }
    }

    fn c(title: &str, artist: &str, year: Option<i64>, tracks: Option<i64>) -> Candidate {
        Candidate {
            provider: "test".into(),
            id: format!("{title}-{artist}"),
            group_id: None,
            title: title.into(),
            artist: artist.into(),
            year,
            track_count: tracks,
            country: None,
            provider_score: Some(100.0),
            confidence: 0.0,
            title_score: 0.0,
            artist_score: None,
        }
    }

    #[test]
    fn normalizing_and_core_titles() {
        assert_eq!(normalize("  Rock & Roll!! "), "rock and roll");
        assert_eq!(normalize("Mötley Crüe"), "mötley crüe");
        assert_eq!(core_title("Abbey Road (Remastered) [Disc 2]"), "abbey road");
        assert_eq!(core_title("The Wall CD2"), "the wall");
        assert_eq!(core_title("Live: Disc 1"), "live");
        assert_eq!(
            core_title("Disc 1"),
            "disc 1",
            "a bare marker is the whole title"
        );
        assert!(is_various("Various Artists") && is_various("VA") && !is_various("Vance"));
    }

    #[test]
    fn exact_match_with_other_edition_is_confident() {
        let query = q("The Beatles", "Abbey Road", Some(1969), Some(17));
        let s = score(
            &query,
            &c("Abbey Road", "The Beatles", Some(2019), Some(40)),
        );
        assert!(s.is_confident(), "{s:?}");
        // The same match with a bracketed edition note and no "The".
        let s = score(&query, &c("Abbey Road (Remastered)", "Beatles", None, None));
        assert!(s.is_confident(), "{s:?}");
        // Word order and case do not matter.
        assert!(
            score(
                &q("beatles", "road abbey", None, None),
                &c("Abbey Road", "The Beatles", None, None)
            )
            .title
                > 0.9
        );
    }

    #[test]
    fn wrong_artist_or_title_is_never_confident() {
        let query = q("The Beatles", "Abbey Road", Some(1969), Some(17));
        let other_artist = score(
            &query,
            &c("Abbey Road", "Booker T. & the M.G.'s", Some(1970), Some(12)),
        );
        assert!(other_artist.confidence <= 0.5 && !other_artist.is_confident());
        let other_title = score(&query, &c("Let It Be", "The Beatles", Some(1970), Some(12)));
        assert!(other_title.confidence <= 0.4);
        // A close but different title is for the user to decide.
        let near = score(
            &query,
            &c("Abbey Road Sessions", "The Beatles", Some(1969), Some(17)),
        );
        assert!(
            !near.is_confident() && near.confidence >= REVIEW_CONFIDENCE,
            "{near:?}"
        );
    }

    #[test]
    fn featuring_credits_and_compilations() {
        let s = score(
            &q("Daft Punk", "Discovery", None, None),
            &c("Discovery", "Daft Punk feat. Someone", None, None),
        );
        assert!(s.is_confident());
        let various = q("Various Artists", "Pure Moods", Some(1997), Some(17));
        assert!(
            score(
                &various,
                &c("Pure Moods", "Various Artists", Some(1997), Some(17))
            )
            .is_confident()
        );
        assert!(!score(&various, &c("Pure Moods", "Enigma", Some(1997), Some(17))).is_confident());
    }

    #[test]
    fn albums_without_an_artist_always_go_to_review() {
        let s = score(
            &q("", "Greatest Hits", None, None),
            &c("Greatest Hits", "Queen", None, None),
        );
        assert!(!s.is_confident() && s.confidence >= REVIEW_CONFIDENCE);
    }

    #[test]
    fn edition_details_break_ties_and_provider_rank_breaks_the_rest() {
        let query = q("The Beatles", "Abbey Road", Some(1969), Some(17));
        let mut late = c("Abbey Road", "The Beatles", Some(2019), Some(40));
        late.id = "late".into();
        let mut orig = c("Abbey Road", "The Beatles", Some(1969), Some(17));
        orig.id = "orig".into();
        let ranked = rank(&query, vec![late, orig]);
        assert_eq!(ranked[0].id, "orig");
        assert!(ranked[0].confidence > ranked[1].confidence);
        assert!(ranked[0].title_score > 0.99 && ranked[0].artist_score.unwrap() > 0.99);
    }
}
