//! Hashes the audio of every track in a database and reports speed. Read-only on the music.
//! Usage: cargo run --release --example hash -- <library.db> [--limit N]
use std::sync::atomic::AtomicBool;
use std::time::Instant;
use tunecraft_lib::db::Db;
use tunecraft_lib::hash;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let db_path = args.first().expect("usage: hash <library.db> [--limit N]");
    let limit = args
        .iter()
        .position(|a| a == "--limit")
        .and_then(|i| args.get(i + 1))
        .and_then(|n| n.parse::<i64>().ok());
    if let Some(i) = args.iter().position(|a| a == "--file") {
        for f in &args[i + 1..] {
            println!("{f}: {:?}", hash::audio_hash(std::path::Path::new(f)));
        }
        return;
    }
    let db = Db::open(std::path::Path::new(db_path)).expect("open db");
    let pending = db.pending_hash_count().unwrap();
    println!("{pending} files to hash");
    let bytes_before = db.hashed_bytes().unwrap();
    let started = Instant::now();
    let stop = AtomicBool::new(false);
    let last = std::sync::Mutex::new(Instant::now());
    let summary = hash::run_pass(&db, 2, &stop, &|| false, &|p| {
        if let Some(l) = limit
            && p.done as i64 >= l
        {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        let mut t = last.lock().unwrap();
        if t.elapsed().as_secs() >= 10 {
            *t = Instant::now();
            println!(
                "  {} / {}  ({:.0} s)",
                p.done,
                p.total,
                started.elapsed().as_secs_f64()
            );
        }
    })
    .unwrap();
    let secs = started.elapsed().as_secs_f64();
    let (bytes, files): (i64, i64) = (
        db.hashed_bytes().unwrap() - bytes_before,
        i64::try_from(summary.hashed + summary.unreadable).unwrap_or(0),
    );
    println!("{summary:?}");
    println!(
        "{files} files in {secs:.1} s = {:.1} files/s, {:.1} MB/s (hashed files total {:.1} GB)",
        files as f64 / secs,
        bytes as f64 / 1e6 / secs,
        bytes as f64 / 1e9
    );
    println!("still pending: {}", db.pending_hash_count().unwrap());
}
