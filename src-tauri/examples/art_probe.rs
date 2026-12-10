//! Checks which embedded pictures cannot be turned into thumbnails (reads the database copy and
//! the music files, writes nothing). Usage: art_probe <library.db>
use lofty::prelude::*;
use std::collections::{BTreeMap, HashSet};
use tunecraft_lib::art::make_thumb;
use tunecraft_lib::db::Db;

fn main() {
    let db = Db::open(std::path::Path::new(
        &std::env::args().nth(1).expect("db path"),
    ))
    .unwrap();
    let rows = db.page("", &[], 0, 100_000).unwrap();
    let mut seen = HashSet::new();
    let (mut ok, mut bad) = (0, 0);
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut examples = Vec::new();
    for r in rows.iter().filter(|r| r.has_art) {
        let dir = std::path::Path::new(&r.path)
            .parent()
            .map(|p| p.to_path_buf());
        if !seen.insert(dir) {
            continue;
        }
        let Ok(tagged) = lofty::read_from_path(&r.path) else {
            continue;
        };
        let pics: Vec<_> = tagged.tags().iter().flat_map(|t| t.pictures()).collect();
        let Some(p) = pics
            .iter()
            .find(|p| p.pic_type() == lofty::picture::PictureType::CoverFront)
            .or(pics.first())
        else {
            continue;
        };
        if make_thumb(p.data()).is_some() {
            ok += 1;
        } else {
            bad += 1;
            let magic: String = p
                .data()
                .iter()
                .take(8)
                .map(|b| format!("{b:02x}"))
                .collect();
            *kinds
                .entry(format!(
                    "{:?} magic {}",
                    p.mime_type(),
                    &magic[..8.min(magic.len())]
                ))
                .or_default() += 1;
            if examples.len() < 3 {
                examples.push((r.path.clone(), p.data().len()));
            }
        }
    }
    println!("embedded pictures (one per folder): {ok} decode, {bad} do not");
    for (k, n) in kinds {
        println!("  {n:4}  {k}");
    }
    println!("{examples:?}");
}
