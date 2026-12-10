//! Album and cover art check on a scanned database (read-only for music files).
//!
//! cargo run --release --example albums -- <database file> <thumbnail cache folder>
//!
//! Counts albums, finds a cover for each (embedded picture first, then cover/folder/front image),
//! writes thumbnails to the cache folder (keep it outside the music folder), and then repeats the
//! pass to show the warm-cache time.

use std::path::Path;
use std::time::Instant;

use rayon::prelude::*;
use tunecraft_lib::art;
use tunecraft_lib::db::Db;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(db_path), Some(cache)) = (args.first(), args.get(1)) else {
        eprintln!("usage: albums <database file> <thumbnail cache folder>");
        std::process::exit(2);
    };
    let db = Db::open(Path::new(db_path)).expect("open database");
    let cache = Path::new(cache);

    let mut albums = Vec::new();
    while let page = db
        .albums("", "artist", albums.len() as i64, 500)
        .expect("albums")
        && !page.is_empty()
    {
        albums.extend(page);
    }
    assert_eq!(albums.len() as i64, db.album_count("").expect("count"));
    let sources: Vec<_> = albums
        .iter()
        .map(|a| {
            db.album_art_sources(&a.album_artist, &a.album)
                .expect("sources")
        })
        .collect();

    let pass = |label: &str| {
        let t = Instant::now();
        let found: Vec<bool> = sources
            .par_iter()
            .map(|s| art::album_thumb(cache, s, None).is_some())
            .collect();
        println!("{label}: {:.1} s", t.elapsed().as_secs_f64());
        found
    };
    let found = pass("thumbnails, first pass");
    pass("thumbnails, second pass (cache warm)");

    let n = albums.len();
    let with_art = found.iter().filter(|f| **f).count();
    let flagged = albums.iter().filter(|a| a.has_art).count();
    let folder_only = albums
        .iter()
        .zip(&found)
        .filter(|(a, f)| **f && !a.has_art)
        .count();
    let (files, bytes) = art::cache_info(cache);
    println!("albums: {n}");
    println!(
        "with art found: {with_art} ({:.1}%)",
        100.0 * with_art as f64 / n.max(1) as f64
    );
    println!(
        "  some track has an embedded picture: {flagged}; cover came from a folder image only: {folder_only}"
    );
    println!(
        "thumbnail cache: {files} files, {:.1} MB",
        bytes as f64 / 1_048_576.0
    );
}
