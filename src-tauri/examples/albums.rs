//! Album and cover art check on a scanned database (read-only for music files).
//!
//! cargo run --release --example albums -- <database file> <thumbnail cache folder>
//!
//! Counts albums, finds a cover for each (embedded picture first, then cover/folder/front image),
//! writes thumbnails to the cache folder (keep it outside the music folder), and then repeats the
//! pass to show the warm-cache time.

use std::collections::HashMap;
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

    let listed = Instant::now();
    let mut albums = Vec::new();
    while let page = db
        .albums("", "artist", albums.len() as i64, 500)
        .expect("albums")
        && !page.is_empty()
    {
        albums.extend(page);
    }
    assert_eq!(albums.len() as i64, db.album_count("").expect("count"));
    println!(
        "album list: {:.1} s ({} albums)",
        listed.elapsed().as_secs_f64(),
        albums.len()
    );

    // One query for every album's tracks. Per-album lookups used to scan the whole library
    // each time (no index on the album key); that was the slow part of this pass.
    let looked = Instant::now();
    let grouped = db.all_album_art_sources().expect("sources");
    let mut by_key: HashMap<(String, String), Vec<_>> = HashMap::with_capacity(grouped.len());
    for (artist, album, sources) in grouped {
        by_key.insert((artist.to_lowercase(), album.to_lowercase()), sources);
    }
    let sources: Vec<_> = albums
        .iter()
        .map(|a| {
            by_key
                .remove(&(a.album_artist.to_lowercase(), a.album.to_lowercase()))
                .unwrap_or_default()
        })
        .collect();
    println!("album lookups: {:.1} s", looked.elapsed().as_secs_f64());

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
