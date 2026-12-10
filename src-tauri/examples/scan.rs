//! Scans a music folder into a database and prints the summary (read-only for music files).
//!
//! cargo run --release --example scan -- <music folder> <database file>
//!
//! Keep the database outside the music folder. Run it twice to see the incremental rescan.

use std::path::Path;

use tunecraft_lib::db::Db;
use tunecraft_lib::library;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, db_path] = args.as_slice() else {
        eprintln!("usage: scan <music folder> <database file>");
        std::process::exit(2);
    };
    let mut db = Db::open(Path::new(db_path)).expect("open database");
    let summary = library::scan(&mut db, Path::new(folder), &|p| {
        if p.phase == "reading" && p.done > 0 && p.done.is_multiple_of(5000) {
            println!("  read {} / {}", p.done, p.total);
        }
    })
    .expect("scan");
    println!("{summary:#?}");
    println!("tracks in database: {}", db.count("").expect("count"));
}
