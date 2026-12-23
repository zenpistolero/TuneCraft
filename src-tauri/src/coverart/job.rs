//! The matching and the background job. Everything here talks to a provider through the
//! [ArtProvider] trait, so tests run on a fake one and other providers can be added later.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;

use super::scoring::{AUTO_CONFIDENCE, REVIEW_CONFIDENCE, rank, score};
use super::{AlbumQuery, ArtProvider, Candidate, Prefer};
use crate::art;
use crate::db::{Db, JobAlbum, OnlineArt};

/// Image size the job downloads (pixels on the longest side).
pub const IMAGE_PX: u32 = 500;
/// Distinct releases (release groups) tried for an image per album.
const MAX_IMAGE_TRIES: usize = 3;
/// How many ranked candidates are kept with a review record.
const KEEP_CANDIDATES: usize = 5;
/// Consecutive failed albums (network down?) before the job stops.
const MAX_FAILURES_IN_A_ROW: usize = 5;

pub fn image_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("onlineart")
}

/// Saves downloaded image bytes in the cache folder and returns the file name. The image is
/// checked first: bytes that do not decode as a picture are refused.
pub fn store_image(
    data_dir: &Path,
    provider: &str,
    id: &str,
    bytes: &[u8],
) -> Result<String, String> {
    if art::make_thumb(bytes).is_none() {
        return Err("the downloaded file is not a usable image".into());
    }
    let dir = image_dir(data_dir);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let name = format!("{provider}-{id}.jpg");
    let tmp = dir.join(format!("{name}.tmp{}", std::process::id()));
    fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    fs::rename(&tmp, dir.join(&name)).map_err(|e| e.to_string())?;
    Ok(name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    /// A confident match with a cover: saved and shown.
    Applied,
    /// A likely match with a cover, kept for the user to confirm.
    Review,
    /// Nothing usable was found.
    NoMatch,
}

fn record(q: &AlbumQuery, provider: &str, status: &str, source: &str) -> OnlineArt {
    OnlineArt {
        album_artist: q.album_artist.clone(),
        album: q.album.clone(),
        provider: provider.into(),
        status: status.into(),
        release_id: None,
        group_id: None,
        confidence: None,
        image_file: None,
        candidates: None,
        source: source.into(),
        updated_at: 0,
    }
}

/// Searches, scores, downloads the best cover and records the result. An Err means the lookup
/// could not be completed (network trouble); nothing is recorded, so a later run tries again.
pub fn process_album(
    db: &Db,
    provider: &dyn ArtProvider,
    data_dir: &Path,
    q: &AlbumQuery,
) -> Result<Outcome, String> {
    let found = rank(q, provider.search(q)?);
    let likely: Vec<Candidate> = found
        .into_iter()
        .filter(|c| c.confidence >= REVIEW_CONFIDENCE)
        .collect();

    let mut tried = HashSet::new();
    let mut hit: Option<(&Candidate, Vec<u8>)> = None;
    for c in &likely {
        let key = c.group_id.clone().unwrap_or_else(|| c.id.clone());
        if !tried.insert(key) {
            continue;
        }
        if tried.len() > MAX_IMAGE_TRIES {
            break;
        }
        if let Some(bytes) = provider.image(c, IMAGE_PX, Prefer::Group)?
            && art::make_thumb(&bytes).is_some()
        {
            hit = Some((c, bytes));
            break;
        }
    }

    let Some((best, bytes)) = hit else {
        db.put_online_art(&record(q, provider.id(), "none", "auto"))?;
        return Ok(Outcome::NoMatch);
    };
    let confident = score(q, best).is_confident();
    let file = store_image(
        data_dir,
        provider.id(),
        best.group_id.as_deref().unwrap_or(&best.id),
        &bytes,
    )?;
    let kept: Vec<&Candidate> = std::iter::once(best)
        .chain(likely.iter().filter(|c| c.id != best.id))
        .take(KEEP_CANDIDATES)
        .collect();
    let mut rec = record(
        q,
        provider.id(),
        if confident { "applied" } else { "review" },
        "auto",
    );
    rec.release_id = Some(best.id.clone());
    rec.group_id = best.group_id.clone();
    rec.confidence = Some(best.confidence);
    rec.image_file = Some(file);
    rec.candidates = serde_json::to_string(&kept).ok();
    db.put_online_art(&rec)?;
    Ok(if confident {
        Outcome::Applied
    } else {
        Outcome::Review
    })
}

/// Progress of the background job; the UI polls it.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JobProgress {
    pub running: bool,
    /// "idle", "preparing", "fetching", "done", "cancelled" or "error".
    pub phase: String,
    pub done: usize,
    pub total: usize,
    pub applied: usize,
    pub review: usize,
    pub none: usize,
    /// Albums that could not be looked up (they are tried again next time).
    pub errors: usize,
    pub current: Option<String>,
    pub message: Option<String>,
}

/// Albums the job would look up: no embedded picture, no folder image, no online record yet
/// (or, with "retry_none", whose earlier search found nothing). "limit" caps the list.
pub fn pending_albums(
    db: &Db,
    retry_none: bool,
    limit: Option<usize>,
) -> Result<Vec<(JobAlbum, AlbumQuery)>, String> {
    let mut out = Vec::new();
    for a in db.albums_for_art_job(retry_none)? {
        let sources = db.album_art_sources(&a.album_artist, &a.album)?;
        let paths: Vec<&str> = sources.iter().map(|s| s.path.as_str()).collect();
        if art::has_folder_art(&paths) {
            continue;
        }
        let q = AlbumQuery {
            album_artist: a.album_artist.clone(),
            album: a.album.clone(),
            year: a.year,
            tracks: Some(a.tracks),
        };
        out.push((a, q));
        if limit.is_some_and(|l| out.len() >= l) {
            break;
        }
    }
    Ok(out)
}

/// Looks up each album in turn, calling "on_progress" after every one. Stops when "cancel" is
/// set, or after several failures in a row (no network). Everything done so far is saved, so
/// running it again resumes where it stopped.
pub fn run_job(
    db: &Db,
    provider: &dyn ArtProvider,
    data_dir: &Path,
    albums: &[(JobAlbum, AlbumQuery)],
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(&JobProgress),
) -> JobProgress {
    let mut p = JobProgress {
        running: true,
        phase: "fetching".into(),
        total: albums.len(),
        ..JobProgress::default()
    };
    on_progress(&p);
    let mut failures = 0;
    for (_, q) in albums {
        if cancel.load(Ordering::SeqCst) {
            p.phase = "cancelled".into();
            break;
        }
        p.current = Some(format!("{} — {}", q.album_artist, q.album));
        match process_album(db, provider, data_dir, q) {
            Ok(outcome) => {
                failures = 0;
                match outcome {
                    Outcome::Applied => p.applied += 1,
                    Outcome::Review => p.review += 1,
                    Outcome::NoMatch => p.none += 1,
                }
            }
            Err(e) => {
                failures += 1;
                p.errors += 1;
                p.message = Some(e);
                if failures >= MAX_FAILURES_IN_A_ROW {
                    p.phase = "error".into();
                    p.done += 1;
                    break;
                }
            }
        }
        p.done += 1;
        on_progress(&p);
    }
    if p.phase == "fetching" {
        p.phase = "done".into();
    }
    p.running = false;
    p.current = None;
    on_progress(&p);
    p
}

const _: () = assert!(AUTO_CONFIDENCE > REVIEW_CONFIDENCE);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Track;
    use std::sync::Mutex;

    /// A provider with canned answers; counts how often it is asked.
    struct Fake {
        results: Vec<Candidate>,
        /// Candidate ids that have a cover.
        covered: Vec<&'static str>,
        fail: bool,
        searches: Mutex<usize>,
        images: Mutex<Vec<String>>,
        image_bytes: Vec<u8>,
    }

    fn jpeg() -> Vec<u8> {
        let img = image::RgbImage::from_pixel(8, 8, image::Rgb([200, 30, 30]));
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut out)
            .encode(img.as_raw(), 8, 8, image::ExtendedColorType::Rgb8)
            .unwrap();
        out
    }

    fn cand(id: &str, group: &str, title: &str, artist: &str) -> Candidate {
        Candidate {
            provider: "fake".into(),
            id: id.into(),
            group_id: Some(group.into()),
            title: title.into(),
            artist: artist.into(),
            year: Some(1999),
            track_count: Some(2),
            country: None,
            provider_score: Some(100.0),
            confidence: 0.0,
            title_score: 0.0,
            artist_score: None,
        }
    }

    impl Fake {
        fn new(results: Vec<Candidate>, covered: Vec<&'static str>) -> Self {
            Fake {
                results,
                covered,
                fail: false,
                searches: Mutex::new(0),
                images: Mutex::new(Vec::new()),
                image_bytes: jpeg(),
            }
        }
    }

    impl ArtProvider for Fake {
        fn id(&self) -> &'static str {
            "fake"
        }
        fn search(&self, _: &AlbumQuery) -> Result<Vec<Candidate>, String> {
            *self.searches.lock().unwrap() += 1;
            if self.fail {
                return Err("offline".into());
            }
            Ok(self.results.clone())
        }
        fn image(&self, c: &Candidate, _: u32, _: Prefer) -> Result<Option<Vec<u8>>, String> {
            self.images.lock().unwrap().push(c.id.clone());
            Ok(self
                .covered
                .contains(&c.id.as_str())
                .then(|| self.image_bytes.clone()))
        }
    }

    fn q(artist: &str, album: &str) -> AlbumQuery {
        AlbumQuery {
            album_artist: artist.into(),
            album: album.into(),
            year: Some(1999),
            tracks: Some(2),
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tunecraft-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn confident_match_is_applied_and_saved() {
        let dir = temp_dir("job-applied");
        let db = Db::open_memory().unwrap();
        let p = Fake::new(vec![cand("r1", "g1", "Blue", "Joni")], vec!["r1"]);
        let out = process_album(&db, &p, &dir, &q("Joni", "Blue")).unwrap();
        assert_eq!(out, Outcome::Applied);
        let rec = db.online_art("joni", "BLUE").unwrap().unwrap();
        assert_eq!(rec.status, "applied");
        assert_eq!(rec.release_id.as_deref(), Some("r1"));
        assert!(rec.confidence.unwrap() >= AUTO_CONFIDENCE);
        let file = rec.image_file.unwrap();
        assert!(image_dir(&dir).join(&file).is_file());
        assert_eq!(
            db.applied_online_art_file("Joni", "Blue").unwrap(),
            Some(file)
        );
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn likely_but_unsure_match_goes_to_review_and_is_not_shown() {
        let dir = temp_dir("job-review");
        let db = Db::open_memory().unwrap();
        // Right title, an artist that only partly fits.
        let p = Fake::new(
            vec![cand("r1", "g1", "Blue", "Joni Mitchell Band")],
            vec!["r1"],
        );
        let out = process_album(&db, &p, &dir, &q("Joni Mitchell", "Blue")).unwrap();
        assert_eq!(out, Outcome::Review);
        let rec = db.online_art("Joni Mitchell", "Blue").unwrap().unwrap();
        assert_eq!(rec.status, "review");
        assert!(rec.candidates.unwrap().contains("Joni Mitchell Band"));
        assert_eq!(
            db.applied_online_art_file("Joni Mitchell", "Blue").unwrap(),
            None
        );
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn falls_through_to_a_lower_candidate_that_has_a_cover() {
        let dir = temp_dir("job-fall");
        let db = Db::open_memory().unwrap();
        let mut a = cand("r1", "g1", "Blue", "Joni");
        a.year = Some(1999);
        let mut b = cand("r2", "g2", "Blue", "Joni");
        b.year = Some(2005); // slightly lower score
        let p = Fake::new(vec![a, b], vec!["r2"]);
        assert_eq!(
            process_album(&db, &p, &dir, &q("Joni", "Blue")).unwrap(),
            Outcome::Applied
        );
        assert_eq!(*p.images.lock().unwrap(), ["r1", "r2"]);
        assert_eq!(
            db.online_art("Joni", "Blue")
                .unwrap()
                .unwrap()
                .release_id
                .as_deref(),
            Some("r2")
        );
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn same_release_group_is_asked_once_and_tries_are_capped() {
        let dir = temp_dir("job-cap");
        let db = Db::open_memory().unwrap();
        let many: Vec<Candidate> = (0..8)
            .map(|i| cand(&format!("r{i}"), &format!("g{}", i / 2), "Blue", "Joni"))
            .collect();
        let p = Fake::new(many, vec![]);
        assert_eq!(
            process_album(&db, &p, &dir, &q("Joni", "Blue")).unwrap(),
            Outcome::NoMatch
        );
        assert_eq!(p.images.lock().unwrap().len(), MAX_IMAGE_TRIES);
        assert_eq!(
            db.online_art("Joni", "Blue").unwrap().unwrap().status,
            "none"
        );
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn unrelated_results_are_not_even_downloaded() {
        let dir = temp_dir("job-unrelated");
        let db = Db::open_memory().unwrap();
        let p = Fake::new(
            vec![cand("r1", "g1", "Something Else", "Nobody")],
            vec!["r1"],
        );
        assert_eq!(
            process_album(&db, &p, &dir, &q("Joni", "Blue")).unwrap(),
            Outcome::NoMatch
        );
        assert!(p.images.lock().unwrap().is_empty());
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn garbage_image_bytes_are_refused() {
        let dir = temp_dir("job-garbage");
        assert!(store_image(&dir, "fake", "x", b"not an image").is_err());
        assert!(!image_dir(&dir).exists() || fs::read_dir(image_dir(&dir)).unwrap().count() == 0);
        fs::remove_dir_all(dir).ok();
    }

    fn library(db: &mut Db) {
        let t = |path: &str, artist: &str, album: &str| Track {
            path: path.into(),
            mtime: 1,
            size: 1,
            artist: Some(artist.into()),
            album: Some(album.into()),
            year: Some(1999),
            ..Track::default()
        };
        db.apply(
            &[
                t("/nonexistent/a1.mp3", "A", "One"),
                t("/nonexistent/b1.mp3", "B", "Two"),
                t("/nonexistent/c1.mp3", "C", "Three"),
            ],
            &[],
        )
        .unwrap();
    }

    #[test]
    fn job_counts_cancels_and_resumes() {
        let dir = temp_dir("job-run");
        let mut db = Db::open_memory().unwrap();
        library(&mut db);
        let p = Fake::new(
            vec![cand("r1", "g1", "One", "A"), cand("r2", "g2", "Two", "B")],
            vec!["r1", "r2"],
        );
        let todo = pending_albums(&db, false, None).unwrap();
        assert_eq!(todo.len(), 3);

        // Cancel after the first album.
        let cancel = AtomicBool::new(false);
        let mut seen = 0;
        let done = run_job(&db, &p, &dir, &todo, &cancel, &mut |pr| {
            seen += 1;
            if pr.done == 1 {
                cancel.store(true, Ordering::SeqCst);
            }
        });
        assert!(seen >= 3);
        assert_eq!(
            (done.phase.as_str(), done.done, done.applied),
            ("cancelled", 1, 1)
        );

        // Resume: the finished album is not looked at again.
        let todo = pending_albums(&db, false, None).unwrap();
        assert_eq!(todo.len(), 2);
        let cancel = AtomicBool::new(false);
        let done = run_job(&db, &p, &dir, &todo, &cancel, &mut |_| {});
        assert_eq!(done.phase, "done");
        assert_eq!((done.applied, done.none, done.errors), (1, 1, 0));
        assert!(pending_albums(&db, false, None).unwrap().is_empty());
        assert_eq!(
            pending_albums(&db, true, None).unwrap().len(),
            1,
            "retry brings back the unmatched one"
        );
        assert_eq!(pending_albums(&db, true, Some(1)).unwrap().len(), 1);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn job_stops_after_repeated_failures_and_records_nothing() {
        let dir = temp_dir("job-offline");
        let mut db = Db::open_memory().unwrap();
        library(&mut db);
        let mut p = Fake::new(vec![], vec![]);
        p.fail = true;
        let todo = pending_albums(&db, false, None).unwrap();
        let cancel = AtomicBool::new(false);
        let done = run_job(&db, &p, &dir, &todo, &cancel, &mut |_| {});
        assert_eq!(done.errors, 3);
        assert_eq!(done.message.as_deref(), Some("offline"));
        assert_eq!(db.online_art_counts().unwrap(), (0, 0, 0, 0));
        assert_eq!(pending_albums(&db, false, None).unwrap().len(), 3);
        fs::remove_dir_all(dir).ok();
    }
}
