//! Folder watcher check, entirely in a temporary folder (never the real library).
//!
//! cargo run --release --example watch
//!
//! Adds, changes, removes and re-adds a file while the watcher runs, and checks that the database
//! follows and that a rating survives the remove and re-add.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tunecraft_lib::db::{Db, SortKey};
use tunecraft_lib::library;
use tunecraft_lib::watch::LibraryWatcher;

fn write_wav(path: &Path, samples: u32) {
    let data_len = samples * 2;
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&44100u32.to_le_bytes());
    b.extend_from_slice(&88200u32.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    b.resize(b.len() + data_len as usize, 0);
    std::fs::write(path, b).expect("write wav");
}

fn rows(db_path: &Path) -> Vec<tunecraft_lib::db::TrackRow> {
    let db = Db::open(db_path).expect("open");
    db.page(
        "",
        &[SortKey {
            key: "path".into(),
            desc: false,
        }],
        0,
        100,
    )
    .expect("page")
}

/// Waits until "ok" is true; returns how many seconds it took.
fn wait(what: &str, mut ok: impl FnMut() -> bool) -> f64 {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(30) {
        if ok() {
            let secs = t.elapsed().as_secs_f64();
            println!("PASS  {what}: noticed after {secs:.1} s");
            return secs;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    println!("FAIL  {what}: not noticed within 30 s");
    std::process::exit(1);
}

fn main() {
    let base = std::env::temp_dir().join("tunecraft-watch-test");
    let _ = std::fs::remove_dir_all(&base);
    let music = base.join("music");
    std::fs::create_dir_all(music.join("Album")).expect("create folder");
    let db_path = base.join("test.db");
    let seed = music.join("Album").join("seed.wav");
    write_wav(&seed, 4410);

    let mut db = Db::open(&db_path).expect("open");
    library::scan(&mut db, &music, &|_| {}).expect("first scan");
    println!("initial scan: {} track(s)", db.count("").expect("count"));
    drop(db);

    let (db_for_scan, music_for_scan): (PathBuf, PathBuf) = (db_path.clone(), music.clone());
    let _watcher = LibraryWatcher::start(
        std::slice::from_ref(&music),
        Duration::from_millis(1500),
        move || {
            Db::open(&db_for_scan)
                .and_then(|mut db| library::scan(&mut db, &music_for_scan, &|_| {}))
                .is_ok()
        },
    )
    .expect("start watcher");
    std::thread::sleep(Duration::from_millis(500));

    // 1. A file is added.
    let new = music.join("Album").join("new song.wav");
    write_wav(&new, 4410);
    wait("added file", || rows(&db_path).len() == 2);
    let path = new.to_string_lossy().into_owned();
    let before = rows(&db_path)
        .into_iter()
        .find(|r| r.path == path)
        .expect("new row");
    {
        let db = Db::open(&db_path).expect("open");
        db.set_rating(&path, Some(90)).expect("rating");
        db.set_favorite(&path, true).expect("favorite");
    }

    // 2. The file changes (a longer recording).
    write_wav(&new, 44100);
    wait("changed file", || {
        rows(&db_path)
            .iter()
            .any(|r| r.path == path && r.duration_ms.unwrap_or(0) > 500)
    });

    // 3. The file is removed.
    std::fs::remove_file(&new).expect("remove");
    wait("removed file", || rows(&db_path).len() == 1);

    // 4. The same file comes back: the user's data is still there.
    write_wav(&new, 4410);
    wait("re-added file", || rows(&db_path).len() == 2);
    let after = rows(&db_path)
        .into_iter()
        .find(|r| r.path == path)
        .expect("row again");
    let kept = after.rating == Some(90) && after.favorite && after.date_added == before.date_added;
    println!(
        "{}  user data after remove and re-add: rating {:?}, favorite {}, date added kept: {}",
        if kept { "PASS" } else { "FAIL" },
        after.rating,
        after.favorite,
        after.date_added == before.date_added
    );
    let _ = std::fs::remove_dir_all(&base);
    if !kept {
        std::process::exit(1);
    }
}
