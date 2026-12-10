//! Moved-file tracking check on temporary copies of real music files (the originals are only read).
//!
//! cargo run --release --example relink_sim -- <music file> [<music file> ...]
//!
//! Copies each file into a temp folder, scans and hashes it, rates it, then edits its tags,
//! renames it into another folder and checks that the hash did not change and the rating,
//! favorite and play count followed the file. Only the copies in the temp folder are ever written.
use std::path::Path;
use std::sync::atomic::AtomicBool;

use lofty::config::WriteOptions;
use lofty::prelude::*;
use lofty::tag::Tag;
use tunecraft_lib::db::Db;
use tunecraft_lib::{hash, library};

fn pass(db: &Db) -> hash::HashSummary {
    hash::run_pass(db, 2, &AtomicBool::new(false), &|| false, &|_| {}).expect("hash pass")
}

fn main() {
    let sources: Vec<String> = std::env::args().skip(1).collect();
    assert!(!sources.is_empty(), "usage: relink_sim <music file> ...");
    let base = std::env::temp_dir().join("tunecraft-relink-sim");
    let _ = std::fs::remove_dir_all(&base);
    let music = base.join("music");
    std::fs::create_dir_all(&music).unwrap();
    let mut db = Db::open(&base.join("sim.db")).unwrap();
    let mut copies = Vec::new();
    for (i, s) in sources.iter().enumerate() {
        let src = Path::new(s);
        let name = format!("{i} {}", src.file_name().unwrap().to_string_lossy());
        let dst = music.join(name);
        std::fs::copy(src, &dst).expect("copy");
        copies.push(dst);
    }
    library::scan(&mut db, &music, &|_| {}).unwrap();
    let s = pass(&db);
    println!(
        "scanned and hashed {} copies ({} unreadable)",
        s.hashed, s.unreadable
    );
    let mut failed = false;
    for (i, c) in copies.iter().enumerate() {
        let path = c.to_string_lossy().into_owned();
        let h0 = db.audio_hash_of(&path).unwrap();
        db.set_rating(&path, Some(80)).unwrap();
        db.set_favorite(&path, true).unwrap();
        db.record_play(&path).unwrap();
        // Edit the tags of the copy (title and artist, and add a comment).
        let mut tagged = lofty::read_from_path(c).expect("read copy");
        let tag = match tagged.primary_tag_mut() {
            Some(t) => t,
            None => {
                let kind = tagged.primary_tag_type();
                tagged.insert_tag(Tag::new(kind));
                tagged.primary_tag_mut().unwrap()
            }
        };
        tag.set_title(
            "Edited by relink_sim with a rather long title to change the tag size".into(),
        );
        tag.set_comment("simulation".into());
        tagged
            .save_to_path(c, WriteOptions::default())
            .expect("write tags to the COPY");
        library::scan(&mut db, &music, &|_| {}).unwrap();
        let s = pass(&db);
        let h1 = db.audio_hash_of(&path).unwrap();
        // Rename into another folder.
        let dir = music.join(format!("moved {i}"));
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join(format!(
            "renamed {i}{}",
            c.extension()
                .map(|e| format!(".{}", e.to_string_lossy()))
                .unwrap_or_default()
        ));
        std::fs::rename(c, &dest).unwrap();
        library::scan(&mut db, &music, &|_| {}).unwrap();
        let orphans = db.orphan_count().unwrap();
        let s2 = pass(&db);
        let dest_path = dest.to_string_lossy().into_owned();
        let row = db
            .page("", &[], 0, 100)
            .unwrap()
            .into_iter()
            .find(|r| r.path == dest_path);
        let ok = h0.is_some()
            && h0 == h1
            && s.moved == 0
            && s2.moved == 1
            && row
                .as_ref()
                .is_some_and(|r| r.rating == Some(80) && r.favorite && r.play_count == 1);
        failed |= !ok;
        println!(
            "{}  {}: hash {} after tag edit, {} orphan(s) before relink, moved={} -> rating {:?}",
            if ok { "PASS" } else { "FAIL" },
            c.extension().unwrap_or_default().to_string_lossy(),
            if h0 == h1 { "unchanged" } else { "CHANGED" },
            orphans,
            s2.moved,
            row.as_ref().and_then(|r| r.rating)
        );
    }
    println!("relink log: {} entries", db.relink_log(50).unwrap().len());
    let _ = std::fs::remove_dir_all(&base);
    if failed {
        std::process::exit(1);
    }
}
