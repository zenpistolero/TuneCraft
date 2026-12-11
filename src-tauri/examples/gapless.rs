//! Plays files back to back through the gapless engine and logs each track change.
//!
//! cargo run --release --example gapless -- [--tail SECS] [--after SECS] [--device NAME] <file1> <file2> ...
//!
//! --tail SECS   start the first file SECS before its end so the first join comes quickly (default 8)
//! --device NAME  output device (default: the first one that is not HDMI)
//! --after SECS  keep playing SECS after the last track starts, then stop (default 3)
//!
//! Files are only read, never modified.

use std::path::PathBuf;
use std::thread::sleep;
use std::time::{Duration, Instant};

use tunecraft_lib::audio::Engine;
use tunecraft_lib::audio::decode::TrackSource;

fn main() {
    let (mut tail, mut after) = (8.0f64, 3.0f64);
    let mut device: Option<String> = None;
    let mut files = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--tail" => tail = args.next().and_then(|v| v.parse().ok()).unwrap_or(tail),
            "--device" => device = args.next(),
            "--after" => after = args.next().and_then(|v| v.parse().ok()).unwrap_or(after),
            _ => files.push(PathBuf::from(a)),
        }
    }
    if files.len() < 2 {
        eprintln!("usage: gapless [--tail SECS] [--after SECS] <file1> <file2> ...");
        std::process::exit(2);
    }

    // TUNECRAFT_FFMPEG=<path to ffmpeg> lets WMA and other FFmpeg-only files play.
    if let Ok(p) = std::env::var("TUNECRAFT_FFMPEG") {
        tunecraft_lib::ffmpeg::set_active(Some(p.into()));
    }

    // Never play through HDMI (the monitor): pick a non-HDMI device unless one is named.
    let device = device.or_else(tunecraft_lib::audio::first_non_hdmi_device);
    let Some(device) = device else {
        eprintln!("no non-HDMI output device found; pass --device NAME");
        std::process::exit(1);
    };
    if tunecraft_lib::audio::is_hdmi_like(&device) {
        eprintln!("refusing to play through HDMI-like device: {device}");
        std::process::exit(1);
    }
    println!("output device name: {device}");
    let engine = Engine::open(Some(&device)).unwrap_or_else(|e| {
        eprintln!("cannot open audio output: {e}");
        std::process::exit(1);
    });
    let (rate, channels) = engine.output_format();
    println!("output device: {rate} Hz, {channels} channels");

    // Where to start the first file: SECS before its end.
    let start = TrackSource::open(&files[0], rate, channels)
        .ok()
        .and_then(|t| t.duration_secs())
        .map_or(0.0, |d| (d - tail).max(0.0));
    println!("starting {} at {start:.1} s", files[0].display());

    let last = files.len() - 1;
    let t0 = Instant::now();
    engine.play(files, start);

    let mut seen = 0;
    let mut last_started: Option<Instant> = None;
    let mut done = false;
    while !done {
        sleep(Duration::from_millis(50));
        let status = engine.status();
        let transitions = engine.transitions();
        while seen < transitions.len() {
            let t = &transitions[seen];
            println!(
                "[{:6.2}s] track {} audible at output frame {} (opened in {:.1} ms, silent frames so far: {}): {}",
                t.at.saturating_duration_since(t0).as_secs_f64(),
                t.index + 1,
                t.at_frame,
                t.open_ms,
                t.underrun_frames,
                t.path
            );
            if t.index == last {
                last_started = Some(Instant::now());
            }
            seen += 1;
        }
        if let Some(e) = &status.error {
            println!("note: {e}");
        }
        done = status.state == "stopped" && seen > 0
            || last_started.is_some_and(|s| s.elapsed().as_secs_f64() >= after)
            || (seen == 0 && t0.elapsed().as_secs_f64() > 5.0)
            || t0.elapsed().as_secs_f64() > start + 600.0;
    }
    let status = engine.status();
    let transitions = engine.transitions();
    engine.stop();

    println!("\n== transition report ==");
    for pair in transitions.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        let frames = b.at_frame - a.at_frame;
        let expected_ms = frames as f64 * 1000.0 / f64::from(rate);
        let measured_ms = b.at.saturating_duration_since(a.at).as_secs_f64() * 1000.0;
        println!(
            "track {} -> {}: {frames} frames between starts = {expected_ms:.1} ms; wall clock {measured_ms:.1} ms (jitter {:+.1} ms); frames inserted at the join: {}",
            a.index + 1,
            b.index + 1,
            measured_ms - expected_ms,
            b.underrun_frames - a.underrun_frames,
        );
    }
    println!(
        "total silent frames (underruns): {}",
        status.underrun_frames
    );
}
