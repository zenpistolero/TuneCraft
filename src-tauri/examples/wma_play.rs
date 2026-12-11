//! Plays WMA (or any) files through the FFmpeg sidecar on a non-HDMI output and checks seek,
//! pause and resume. Files are only read.
//!
//! cargo run --release --example wma_play -- <ffmpeg exe> <file> [<file> ...]
use std::path::PathBuf;
use std::thread::sleep;
use std::time::Duration;

use tunecraft_lib::audio::Engine;
use tunecraft_lib::ffmpeg;

fn main() {
    let mut args = std::env::args().skip(1);
    let exe = PathBuf::from(args.next().expect("usage: wma_play <ffmpeg exe> <file>..."));
    let files: Vec<PathBuf> = args.map(PathBuf::from).collect();
    println!("ffmpeg: {}", ffmpeg::version(&exe).expect("runs"));
    ffmpeg::set_active(Some(exe));

    let device = tunecraft_lib::audio::first_non_hdmi_device().expect("a non-HDMI output device");
    assert!(
        !tunecraft_lib::audio::is_hdmi_like(&device),
        "refusing HDMI"
    );
    println!("device: {device}");
    let engine = Engine::open(Some(&device)).expect("open output");
    let (rate, ch) = engine.output_format();
    println!("output: {rate} Hz, {ch} ch");

    for f in &files {
        println!("\n== {}", f.display());
        engine.play(vec![f.clone()], 0.0);
        sleep(Duration::from_millis(1500));
        let s = engine.status();
        println!(
            "after 1.5 s: {} at {:.2} s of {:?}, error {:?}, silent frames {}",
            s.state, s.position_secs, s.duration_secs, s.error, s.underrun_frames
        );
        let ok_play = s.state == "playing" && s.position_secs > 0.5 && s.error.is_none();
        sleep(Duration::from_secs(2));
        let target = (s.duration_secs.unwrap_or(120.0) / 2.0).max(10.0);
        engine.seek(target);
        sleep(Duration::from_millis(1500));
        let s2 = engine.status();
        println!(
            "after seek to {target:.0} s (+1.5 s): at {:.2} s; {s2:?}",
            s2.position_secs
        );
        let ok_seek = (s2.position_secs - (target + 1.5)).abs() < 1.5;
        engine.pause();
        sleep(Duration::from_millis(300));
        let p1 = engine.status().position_secs;
        sleep(Duration::from_millis(1000));
        let p2 = engine.status();
        let ok_pause = p2.state == "paused" && (p2.position_secs - p1).abs() < 0.05;
        engine.resume();
        sleep(Duration::from_millis(1000));
        let p3 = engine.status().position_secs;
        let ok_resume = p3 > p2.position_secs + 0.5;
        println!(
            "pause held position: {ok_pause}; resume advanced: {ok_resume} ({:.2} -> {p3:.2})",
            p2.position_secs
        );
        engine.stop();
        println!(
            "{}  play={ok_play} seek={ok_seek} pause={ok_pause} resume={ok_resume}",
            if ok_play && ok_seek && ok_pause && ok_resume {
                "PASS"
            } else {
                "FAIL"
            }
        );
    }
    // Gapless-ish join between two FFmpeg tracks, if two were given.
    if files.len() >= 2 {
        println!("\n== queue of {} (join)", files.len());
        engine.play(files.clone(), 0.0);
        sleep(Duration::from_millis(1500));
        engine.next();
        sleep(Duration::from_millis(1500));
        let s = engine.status();
        println!(
            "after skip: track {:?} {} at {:.2} s, silent frames {}",
            s.index.map(|i| i + 1),
            s.state,
            s.position_secs,
            s.underrun_frames
        );
    }
    engine.stop();
}
