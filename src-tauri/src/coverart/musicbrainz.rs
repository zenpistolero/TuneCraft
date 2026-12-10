//! MusicBrainz (release search) plus the Cover Art Archive (images): both free and keyless.
//!
//! MusicBrainz allows one request per second for the whole program and a descriptive User-Agent;
//! the Cover Art Archive has no hard limit and gets a gentler 4 per second. A 503 or 429 answer is
//! retried with a growing pause (the server's Retry-After wins). Images are always the 250, 500 or
//! 1200 pixel thumbnails, never the full-size originals.

use std::time::{Duration, Instant};

use serde_json::Value;
use ureq::tls::{TlsConfig, TlsProvider};

use super::limiter::RateLimiter;
use super::scoring::{core_title, is_various, normalize};
use super::{AlbumQuery, ArtProvider, Candidate, PROVIDER_MUSICBRAINZ, Prefer};

const MB_API: &str = "https://musicbrainz.org/ws/2/release/";
const CAA: &str = "https://coverartarchive.org";
/// MusicBrainz's id for the artist "Various Artists".
const VARIOUS_ARTISTS_ID: &str = "89ad4ac3-39f7-470e-963a-56509c546377";
const MAX_ATTEMPTS: u32 = 5;
const SEARCH_LIMIT: u32 = 10;

pub struct MusicBrainz {
    agent: ureq::Agent,
    api: RateLimiter,
    images: RateLimiter,
}

impl MusicBrainz {
    pub fn new(version: &str) -> Self {
        let config = ureq::Agent::config_builder()
            .user_agent(format!(
                "TuneCraft/{version} ( https://github.com/zenpistolero/TuneCraft )"
            ))
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .tls_config({
                #[allow(deprecated)]
                // rustls marks the ring provider as lacking post-quantum key exchange
                let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
                TlsConfig::builder()
                    .provider(TlsProvider::Rustls)
                    .unversioned_rustls_crypto_provider(provider)
                    .build()
            })
            .build();
        Self {
            agent: config.into(),
            // A little over one second: the limit is "no more than one per second".
            api: RateLimiter::new(Duration::from_millis(1100)),
            images: RateLimiter::new(Duration::from_millis(250)),
        }
    }

    /// GET with rate limiting and backoff. Ok(None) means "404 Not Found".
    fn get(
        &self,
        url: &str,
        limiter: &RateLimiter,
        accept: &str,
    ) -> Result<Option<Vec<u8>>, String> {
        let mut last = String::new();
        for attempt in 0..MAX_ATTEMPTS {
            limiter.wait();
            let response = match self.agent.get(url).header("Accept", accept).call() {
                Ok(r) => r,
                Err(e) => {
                    last = e.to_string();
                    limiter.hold_until(Instant::now() + backoff(attempt, None));
                    continue;
                }
            };
            let status = response.status().as_u16();
            match status {
                200 => {
                    return response
                        .into_body()
                        .with_config()
                        .limit(32 * 1024 * 1024)
                        .read_to_vec()
                        .map(Some)
                        .map_err(|e| e.to_string());
                }
                404 => return Ok(None),
                429 | 500 | 502 | 503 | 504 => {
                    let retry_after = response
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.trim().parse::<u64>().ok());
                    last = format!("HTTP {status}");
                    limiter.hold_until(Instant::now() + backoff(attempt, retry_after));
                }
                _ => return Err(format!("HTTP {status} from {url}")),
            }
        }
        Err(format!("{last} (gave up after {MAX_ATTEMPTS} tries)"))
    }

    fn search_url(query: &str) -> String {
        format!(
            "{MB_API}?query={}&fmt=json&limit={SEARCH_LIMIT}",
            url_encode(query)
        )
    }

    fn run_search(&self, query: &str) -> Result<Vec<Candidate>, String> {
        let body = self
            .get(&Self::search_url(query), &self.api, "application/json")?
            .unwrap_or_default();
        parse_search(&String::from_utf8_lossy(&body))
    }
}

/// Pause before try number "attempt + 1": the server's Retry-After (at most a minute) or
/// 2, 4, 8, 16 seconds.
pub fn backoff(attempt: u32, retry_after_secs: Option<u64>) -> Duration {
    match retry_after_secs {
        Some(s) => Duration::from_secs(s.clamp(1, 60)),
        None => Duration::from_secs(2u64 << attempt.min(4)),
    }
}

impl ArtProvider for MusicBrainz {
    fn id(&self) -> &'static str {
        PROVIDER_MUSICBRAINZ
    }

    fn search(&self, q: &AlbumQuery) -> Result<Vec<Candidate>, String> {
        let found = self.run_search(&build_query(q, true))?;
        if !found.is_empty() {
            return Ok(found);
        }
        // Nothing for the exact phrase: try again with just the words.
        self.run_search(&build_query(q, false))
    }

    fn image(&self, c: &Candidate, px: u32, prefer: Prefer) -> Result<Option<Vec<u8>>, String> {
        let px = match px {
            0..=250 => 250,
            251..=500 => 500,
            _ => 1200,
        };
        let release = format!("{CAA}/release/{}/front-{px}", c.id);
        let group = c
            .group_id
            .as_ref()
            .map(|g| format!("{CAA}/release-group/{g}/front-{px}"));
        let urls: Vec<String> = match (prefer, group) {
            (Prefer::Group, Some(g)) => vec![g],
            (Prefer::Release, Some(g)) => vec![release, g],
            (_, None) => vec![release],
        };
        for url in urls {
            if let Some(bytes) = self.get(&url, &self.images, "image/*")? {
                return Ok(Some(bytes));
            }
        }
        Ok(None)
    }
}

/// Percent-encodes everything but unreserved characters.
fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Escapes a phrase for a Lucene query (the part inside double quotes).
fn lucene_phrase(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// The MusicBrainz search query for an album. "strict" asks for the exact title phrase and
/// artist; otherwise every word of the title (and artist) must appear, in any order.
pub fn build_query(q: &AlbumQuery, strict: bool) -> String {
    let mut title = core_title(&q.album);
    if title.is_empty() {
        title = normalize(&q.album);
    }
    let mut parts = Vec::new();
    if strict {
        parts.push(format!("release:\"{}\"", lucene_phrase(&title)));
    } else {
        let words: Vec<&str> = title.split(' ').filter(|w| !w.is_empty()).collect();
        parts.push(format!("release:({})", words.join(" AND ")));
    }
    let artist = q.album_artist.trim();
    if is_various(artist) {
        parts.push(format!("arid:{VARIOUS_ARTISTS_ID}"));
    } else if !artist.is_empty() {
        if strict {
            parts.push(format!("artist:\"{}\"", lucene_phrase(artist)));
        } else {
            let words: Vec<String> = normalize(artist).split(' ').map(str::to_string).collect();
            parts.push(format!("artist:({})", words.join(" AND ")));
        }
    }
    parts.join(" AND ")
}

/// Reads a MusicBrainz release search answer (JSON) into candidates, in the server's order.
pub fn parse_search(json: &str) -> Result<Vec<Candidate>, String> {
    if json.trim().is_empty() {
        return Ok(Vec::new());
    }
    let v: Value =
        serde_json::from_str(json).map_err(|e| format!("bad MusicBrainz answer: {e}"))?;
    let releases = v
        .get("releases")
        .and_then(Value::as_array)
        .ok_or("bad MusicBrainz answer: no release list")?;
    let mut out = Vec::new();
    for r in releases {
        let Some(id) = r.get("id").and_then(Value::as_str) else {
            continue;
        };
        let artist: String = r
            .get("artist-credit")
            .and_then(Value::as_array)
            .map(|credits| {
                credits
                    .iter()
                    .map(|c| {
                        let name = c
                            .get("name")
                            .or_else(|| c.pointer("/artist/name"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let join = c.get("joinphrase").and_then(Value::as_str).unwrap_or("");
                        format!("{name}{join}")
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.push(Candidate {
            provider: PROVIDER_MUSICBRAINZ.into(),
            id: id.into(),
            group_id: r
                .pointer("/release-group/id")
                .and_then(Value::as_str)
                .map(Into::into),
            title: r.get("title").and_then(Value::as_str).unwrap_or("").into(),
            artist,
            year: r
                .get("date")
                .and_then(Value::as_str)
                .and_then(|d| d.get(..4))
                .and_then(|y| y.parse().ok()),
            track_count: r.get("track-count").and_then(Value::as_i64),
            country: r.get("country").and_then(Value::as_str).map(Into::into),
            provider_score: r.get("score").and_then(Value::as_f64),
            confidence: 0.0,
            title_score: 0.0,
            artist_score: None,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coverart::scoring::rank;

    // Recorded from the real service (trimmed by limit=): tests never use the network.
    const ABBEY: &str = include_str!("../../tests/fixtures/coverart/mb_search_abbey_road.json");
    const VARIOUS: &str = include_str!("../../tests/fixtures/coverart/mb_search_various.json");
    const EMPTY: &str = include_str!("../../tests/fixtures/coverart/mb_search_empty.json");

    fn query(artist: &str, album: &str, year: Option<i64>, tracks: Option<i64>) -> AlbumQuery {
        AlbumQuery {
            album_artist: artist.into(),
            album: album.into(),
            year,
            tracks,
        }
    }

    #[test]
    fn parses_a_recorded_search_answer() {
        let c = parse_search(ABBEY).unwrap();
        assert_eq!(c.len(), 5);
        assert_eq!(c[0].id, "5cad988d-c2c1-4caf-985b-e13c703b8ab1");
        assert_eq!(
            c[0].group_id.as_deref(),
            Some("9162580e-5df4-32de-80cc-f45a8d8a9b1d")
        );
        assert_eq!(
            (c[0].title.as_str(), c[0].artist.as_str()),
            ("Abbey Road", "The Beatles")
        );
        assert_eq!((c[0].year, c[0].track_count), (Some(1969), Some(40)));
        assert_eq!(c[0].provider_score, Some(100.0));
        assert_eq!(c[0].country.as_deref(), Some("XW"));
        assert!(parse_search(EMPTY).unwrap().is_empty());
        assert!(parse_search("").unwrap().is_empty());
        assert!(parse_search("<html>nope</html>").is_err());
        assert!(parse_search("{\"error\":\"x\"}").is_err());
    }

    #[test]
    fn recorded_answers_rank_the_right_release_first() {
        let q = query("The Beatles", "Abbey Road", Some(1969), Some(17));
        let ranked = rank(&q, parse_search(ABBEY).unwrap());
        assert!(ranked[0].confidence >= 0.88, "{}", ranked[0].confidence);
        assert!(
            ranked
                .iter()
                .all(|c| c.title == "Abbey Road" || c.confidence < ranked[0].confidence)
        );
        // The same answer for a different album by another artist scores low.
        let wrong = rank(
            &query("Pink Floyd", "The Wall", None, None),
            parse_search(ABBEY).unwrap(),
        );
        assert!(
            wrong.iter().all(|c| c.confidence <= 0.4),
            "{:?}",
            wrong[0].confidence
        );

        let q = query("Various Artists", "Pure Moods", Some(1997), Some(17));
        let ranked = rank(&q, parse_search(VARIOUS).unwrap());
        assert!(ranked[0].confidence >= 0.88);
        assert_eq!(
            ranked[0].track_count,
            Some(17),
            "the 17-track edition fits best"
        );
    }

    #[test]
    fn queries_are_escaped_and_cleaned() {
        let q = query(
            "AC/DC",
            "Let There Be Rock (Remastered) [Disc 1]",
            None,
            None,
        );
        assert_eq!(
            build_query(&q, true),
            "release:\"let there be rock\" AND artist:\"AC/DC\""
        );
        assert_eq!(
            build_query(&q, false),
            "release:(let AND there AND be AND rock) AND artist:(ac AND dc)"
        );
        let q = query("Say \"Hi\" \\ Co", "Odd", None, None);
        assert_eq!(
            build_query(&q, true),
            "release:\"odd\" AND artist:\"Say \\\"Hi\\\" \\\\ Co\""
        );
        let va = query("Various Artists", "Pure Moods", None, None);
        assert_eq!(
            build_query(&va, true),
            "release:\"pure moods\" AND arid:89ad4ac3-39f7-470e-963a-56509c546377"
        );
        assert_eq!(
            build_query(&query("", "Solo", None, None), true),
            "release:\"solo\""
        );
        assert_eq!(url_encode("a b&c\"é"), "a%20b%26c%22%C3%A9");
    }

    #[test]
    fn backoff_grows_and_respects_retry_after() {
        let secs: Vec<u64> = (0..6).map(|a| backoff(a, None).as_secs()).collect();
        assert_eq!(secs, [2, 4, 8, 16, 32, 32]);
        assert_eq!(backoff(0, Some(7)).as_secs(), 7);
        assert_eq!(backoff(0, Some(9999)).as_secs(), 60);
        assert_eq!(backoff(3, Some(0)).as_secs(), 1);
    }
}
