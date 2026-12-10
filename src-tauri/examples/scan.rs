//! Scans a music folder into a database and prints the summary (read-only for music files).
//!
//! cargo run --release --example scan -- <music folder> <database file> [--probe]
//!
//! Keep the database outside the music folder. Run it twice to see the incremental rescan.
//! --probe sets a test rating, favorite and custom field on the first track, empties the file
//! index, rescans everything, and checks that the user data survived (then clears it again).

use std::path::Path;
use std::time::Instant;

use tunecraft_lib::db::{Db, SortKey};
use tunecraft_lib::library;

fn scan(db: &mut Db, folder: &str) {
    let t = Instant::now();
    let summary = library::scan(db, Path::new(folder), &|p| {
        if p.phase == "reading" && p.done > 0 && p.done.is_multiple_of(10000) {
            println!("  read {} / {}", p.done, p.total);
        }
    })
    .expect("scan");
    println!(
        "{summary:#?}\nwall time: {:.1} s",
        t.elapsed().as_secs_f64()
    );
}

fn stats(db_path: &str) {
    let c = rusqlite::Connection::open(db_path).expect("open for stats");
    let n = |sql: &str| {
        c.query_row(sql, [], |r| r.get::<_, i64>(0))
            .expect("stats query")
    };
    println!(
        "tracks: {} | with rating: {} | with composer: {} | with bpm: {} | with grouping: {} | with comment: {} | with channels: {} | with bit depth: {} | user_data rows: {}",
        n("SELECT COUNT(*) FROM tracks"),
        n(
            "SELECT COUNT(*) FROM tracks t JOIN user_data u ON u.path = t.path WHERE u.rating IS NOT NULL"
        ),
        n("SELECT COUNT(*) FROM tracks WHERE composer IS NOT NULL"),
        n("SELECT COUNT(*) FROM tracks WHERE bpm IS NOT NULL"),
        n("SELECT COUNT(*) FROM tracks WHERE grouping IS NOT NULL"),
        n("SELECT COUNT(*) FROM tracks WHERE comment IS NOT NULL"),
        n("SELECT COUNT(*) FROM tracks WHERE channels IS NOT NULL"),
        n("SELECT COUNT(*) FROM tracks WHERE bit_depth IS NOT NULL"),
        n("SELECT COUNT(*) FROM user_data"),
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(folder), Some(db_path)) = (args.first(), args.get(1)) else {
        eprintln!("usage: scan <music folder> <database file> [--probe]");
        std::process::exit(2);
    };
    let mut db = Db::open(Path::new(db_path)).expect("open database");
    scan(&mut db, folder);
    stats(db_path);

    if args.iter().any(|a| a == "--probe") {
        let by_path = [SortKey {
            key: "path".into(),
            desc: false,
        }];
        let probe = db.page("", &by_path, 0, 1).expect("page").remove(0);
        println!("probe track: {}", probe.path);
        db.set_rating(&probe.path, Some(70)).expect("rating");
        db.set_favorite(&probe.path, true).expect("favorite");
        db.set_custom(&probe.path, 1, Some("probe value"))
            .expect("custom");
        db.rebuild_index().expect("rebuild");
        println!("index emptied; rescanning everything");
        scan(&mut db, folder);
        let after = db
            .page("probe", &by_path, 0, 5)
            .expect("search")
            .into_iter()
            .find(|t| t.path == probe.path)
            .expect("probe track found by its custom field after rebuild");
        println!(
            "after rebuild: rating {:?}, favorite {}, custom1 {:?}, date_added kept: {}",
            after.rating,
            after.favorite,
            after.custom1,
            after.date_added == probe.date_added
        );
        assert_eq!(after.rating, Some(70));
        assert!(after.favorite);
        assert_eq!(after.custom1.as_deref(), Some("probe value"));
        db.set_rating(&probe.path, probe.rating).expect("reset");
        db.set_favorite(&probe.path, false).expect("reset");
        db.set_custom(&probe.path, 1, None).expect("reset");
        println!("probe values cleared");
    }
}
