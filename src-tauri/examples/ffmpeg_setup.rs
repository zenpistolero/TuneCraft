//! Downloads FFmpeg the way the Settings button does (into a temporary data folder) and reports
//! size and time. Nothing is installed outside that folder.
//!
//! cargo run --release --example ffmpeg_setup -- <data folder> [remove]
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use tunecraft_lib::ffmpeg::install;

fn main() {
    let dir = std::env::args()
        .nth(1)
        .expect("usage: ffmpeg_setup <data folder> [remove]");
    let dir = Path::new(&dir);
    if std::env::args().nth(2).as_deref() == Some("remove") {
        install::remove(dir).expect("remove");
        println!(
            "removed; installed now: {}",
            install::managed_exe(dir).is_some()
        );
        return;
    }
    let info = install::download_info().expect("a download is listed for this platform");
    println!(
        "platform {}: FFmpeg {} from {} ({:.1} MB)",
        install::platform_key(),
        info.version,
        info.host,
        info.size_bytes as f64 / 1e6
    );
    let t = Instant::now();
    let last = std::cell::Cell::new(0);
    let installed = install::install(dir, &AtomicBool::new(false), &|p| {
        if p.phase != "downloading" || p.done / 20_000_000 != last.get() {
            last.set(p.done / 20_000_000);
            println!(
                "  {} {} / {}  ({:.1} s)",
                p.phase,
                p.done,
                p.total,
                t.elapsed().as_secs_f64()
            );
        }
    })
    .expect("install");
    let exe = install::managed_exe(dir).expect("installed exe");
    let size = std::fs::metadata(&exe).map(|m| m.len()).unwrap_or(0);
    println!(
        "installed {:?} in {:.1} s; ffmpeg is {:.1} MB on disk",
        installed,
        t.elapsed().as_secs_f64(),
        size as f64 / 1e6
    );
    println!("version: {}", tunecraft_lib::ffmpeg::version(&exe).unwrap());
    println!("exe: {}", exe.display());
}
