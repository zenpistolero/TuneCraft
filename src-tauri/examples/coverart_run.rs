//! Runs the online cover job headlessly against a COPY of the library database and prints a summary.
//! It never touches music files (it only lists folders to look for images) and writes only to the
//! database copy and to the data folder you give it.
//!
//!   cargo run --release --example coverart_run -- <db copy> <data dir> [limit] [--retry]
//!
//! Needs a network connection. At the MusicBrainz limit of one request per second, plan on
//! roughly 2 to 3 seconds per album.

use std::io::Write;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use tunecraft_lib::coverart::job::{pending_albums, run_job};
use tunecraft_lib::coverart::musicbrainz::MusicBrainz;
use tunecraft_lib::db::Db;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let retry = args.iter().any(|a| a == "--retry");
    let args: Vec<&String> = args.iter().filter(|a| *a != "--retry").collect();
    if args.len() < 2 {
        eprintln!("usage: coverart_run <db copy> <data dir> [limit] [--retry]");
        std::process::exit(2);
    }
    let db_path = Path::new(args[0]);
    let data_dir = Path::new(args[1]);
    let limit: Option<usize> = args.get(2).and_then(|s| s.parse().ok());
    let db = Db::open(db_path).expect("open database copy");
    std::fs::create_dir_all(data_dir).expect("data dir");

    let total_albums = db.album_count("").expect("album count");
    let t = Instant::now();
    let all_artless = pending_albums(&db, false, None).expect("list").len();
    let todo = pending_albums(&db, retry, limit).expect("list");
    let (a0, r0, n0, x0) = db.online_art_counts().unwrap();
    println!(
        "albums: {total_albums}; without any local art and not yet looked up: {all_artless}; this run: {} (listing took {:.1} s)",
        todo.len(),
        t.elapsed().as_secs_f64()
    );
    let provider = MusicBrainz::new(env!("CARGO_PKG_VERSION"));
    let cancel = AtomicBool::new(false);
    let started = Instant::now();
    let done = run_job(&db, &provider, data_dir, &todo, &cancel, &mut |p| {
        if p.running && p.done > 0 && p.done % 25 == 0 {
            println!(
                "{}/{} applied {} review {} none {} errors {} ({:.0} s)",
                p.done,
                p.total,
                p.applied,
                p.review,
                p.none,
                p.errors,
                started.elapsed().as_secs_f64()
            );
            let _ = std::io::stdout().flush();
        }
    });
    let (a, r, n, x) = db.online_art_counts().unwrap();
    println!(
        "finished: {} after {:.0} s",
        done.phase,
        started.elapsed().as_secs_f64()
    );
    println!(
        "this run: applied {} review {} none {} errors {} of {}",
        done.applied, done.review, done.none, done.errors, done.total
    );
    println!(
        "database totals: applied {a} review {r} none {n} rejected {x} (before: {a0} {r0} {n0} {x0})"
    );
    // Albums with local art = all albums minus the art-less ones found before this run (the
    // ones looked up in earlier runs are in "applied", "review" or "none").
    let artless_before = all_artless as i64 + a0 + r0 + n0 + x0;
    let local = total_albums - artless_before;
    println!(
        "coverage: local {:.1}% -> with online covers {:.1}% ({} of {total_albums})",
        100.0 * local as f64 / total_albums as f64,
        100.0 * (local + a) as f64 / total_albums as f64,
        local + a
    );
    if let Some(m) = &done.message {
        println!("last error: {m}");
    }
}
