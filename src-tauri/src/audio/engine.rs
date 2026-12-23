//! The playback engine: a worker thread decodes the queue into a buffer; the cpal output callback
//! drains it. The device stays open between tracks, so a track change is just more samples.
//!
//! Pause, volume, shuffle and repeat are lock-light atomics or short mutex sections. Seek, next,
//! previous and stop go to the worker, which drops the buffered audio and refills from the new
//! position.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use serde::Serialize;

use super::Repeat;
use super::pipeline::{Event, Pipeline};
use super::replaygain::Config as RgConfig;

/// Frames decoded per worker step.
const CHUNK_FRAMES: usize = 2048;

/// Where a track begins in the sample buffer.
#[derive(Debug, Clone)]
struct Mark {
    index: usize,
    path: String,
    at_frame: u64,
    start_secs: f64,
    duration_secs: Option<f64>,
    open_ms: f64,
}

/// A track that became audible, as measured in the output callback.
#[derive(Debug, Clone)]
pub struct Transition {
    pub index: usize,
    pub path: String,
    /// Output frame (since play started) where this track begins.
    pub at_frame: u64,
    /// Estimated wall-clock time of that frame leaving the callback.
    pub at: Instant,
    /// Silent frames the callback had to insert so far because the buffer ran dry (0 = gapless).
    pub underrun_frames: u64,
    /// How long the track took to open and prime, in milliseconds.
    pub open_ms: f64,
}

#[derive(Default)]
struct Ring {
    buf: VecDeque<f32>,
    marks: VecDeque<Mark>,
    /// Frames played since the last flush; marks use the same counter.
    played: u64,
    playing: bool,
    /// The worker has no more audio to add.
    exhausted: bool,
    underrun_frames: u64,
    started_logged: bool,
    history: Vec<Transition>,
    queue_len: usize,
    /// The queue as file paths (for listing it); same order as the pipeline's.
    queue: Vec<String>,
    error: Option<String>,
}

impl Ring {
    fn flush(&mut self) {
        self.buf.clear();
        self.marks.clear();
        self.played = 0;
        self.started_logged = false;
    }
}

struct Shared {
    ring: Mutex<Ring>,
    paused: AtomicBool,
    volume: AtomicU32,
    shuffle: AtomicBool,
    repeat: AtomicU8,
    replaygain: Mutex<RgConfig>,
    out_rate: u32,
    out_ch: usize,
    /// Name of the output device that was opened.
    device_name: String,
    /// The device reported that it is gone.
    lost: AtomicBool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Ring> {
        self.ring.lock().unwrap_or_else(|e| e.into_inner())
    }
}

enum Cmd {
    Play(Vec<PathBuf>, f64),
    /// Restore a saved play-order queue at `index` / `start_secs`. Does not reshuffle.
    Restore(Vec<PathBuf>, usize, f64),
    Enqueue(Vec<PathBuf>),
    PlayNext(Vec<PathBuf>),
    RemoveAt(usize),
    MoveItem(usize, usize),
    ClearUpcoming,
    SetReplayGain(RgConfig),
    Next,
    /// Start this play-order position. The worker drops buffered audio first.
    Jump(usize),
    Stop,
    Seek(f64),
    SetShuffle(bool),
    SetRepeat(Repeat),
    Shutdown,
}

/// What the UI shows.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// "stopped", "playing" or "paused".
    pub state: &'static str,
    /// Position of the current track in the queue.
    pub index: Option<usize>,
    pub path: Option<String>,
    pub position_secs: f64,
    pub duration_secs: Option<f64>,
    pub volume: f32,
    pub queue_len: usize,
    pub underrun_frames: u64,
    pub error: Option<String>,
    /// True when the queue is played in a shuffled order.
    pub shuffle: bool,
    /// "off", "all" or "one".
    pub repeat: Repeat,
    /// ReplayGain mode: "off", "track" or "album".
    pub replaygain: String,
    /// Pre-amp in dB added before ReplayGain peak limiting.
    pub replaygain_preamp: f32,
}

/// Handle to the playback engine. Dropping it stops playback and closes the device.
pub struct Engine {
    tx: Sender<Cmd>,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Engine {
    /// Opens the default output device.
    pub fn new() -> Result<Self, String> {
        Self::open(None)
    }

    /// Opens the output device called `device` (see [`super::list_output_devices`]), or the
    /// system default when `None`.
    pub fn open(device: Option<&str>) -> Result<Self, String> {
        let device = device.map(str::to_owned);
        let (tx, rx) = mpsc::channel();
        let (init_tx, init_rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("tunecraft-audio".into())
            .spawn(move || worker_main(rx, init_tx, device))
            .map_err(|e| e.to_string())?;
        let shared = init_rx
            .recv()
            .map_err(|_| "audio thread stopped".to_string())??;
        Ok(Self {
            tx,
            shared,
            thread: Some(thread),
        })
    }

    /// Name of the output device in use.
    pub fn device_name(&self) -> &str {
        &self.shared.device_name
    }

    /// True once the output device has reported that it is no longer available.
    pub fn is_lost(&self) -> bool {
        self.shared.lost.load(Ordering::Relaxed)
    }

    /// Output sample rate and channel count of the device.
    pub fn output_format(&self) -> (u32, usize) {
        (self.shared.out_rate, self.shared.out_ch)
    }

    /// Replaces the queue and starts playing; the first file starts `start_secs` in.
    pub fn play(&self, paths: Vec<PathBuf>, start_secs: f64) {
        self.shared.paused.store(false, Ordering::Relaxed);
        self.send(Cmd::Play(paths, start_secs));
    }

    /// Loads a saved queue at `index` and `start_secs`, paused. Never starts audible playback.
    pub fn restore_paused(&self, paths: Vec<PathBuf>, index: usize, start_secs: f64) {
        self.shared.paused.store(true, Ordering::Relaxed);
        self.send(Cmd::Restore(paths, index, start_secs));
    }

    /// Adds files to the end of the queue (playback starts if it was idle).
    pub fn enqueue(&self, paths: Vec<PathBuf>) {
        self.send(Cmd::Enqueue(paths));
    }

    /// Inserts files immediately after the current track.
    pub fn play_next(&self, paths: Vec<PathBuf>) {
        self.send(Cmd::PlayNext(paths));
    }

    /// Removes the track at play-order position `pos`.
    pub fn remove_at(&self, pos: usize) {
        self.send(Cmd::RemoveAt(pos));
    }

    /// Moves the track at play-order `from` to `to`.
    pub fn move_item(&self, from: usize, to: usize) {
        self.send(Cmd::MoveItem(from, to));
    }

    /// Sets ReplayGain mode and pre-amp. Applied to the tracks already open.
    pub fn set_replaygain(&self, cfg: RgConfig) {
        if let Ok(mut slot) = self.shared.replaygain.lock() {
            *slot = cfg;
        }
        self.send(Cmd::SetReplayGain(cfg));
    }

    /// Removes every queued track after the current one.
    pub fn clear_upcoming(&self) {
        self.send(Cmd::ClearUpcoming);
    }

    /// The queue as file paths, including tracks already played.
    pub fn queue(&self) -> Vec<String> {
        self.shared.lock().queue.clone()
    }

    pub fn pause(&self) {
        self.shared.paused.store(true, Ordering::Relaxed);
    }

    pub fn resume(&self) {
        self.shared.paused.store(false, Ordering::Relaxed);
    }

    pub fn next(&self) {
        self.send(Cmd::Next);
    }

    /// Abandons the current track and starts play-order position `pos`.
    pub fn jump(&self, pos: usize) {
        self.send(Cmd::Jump(pos));
    }

    /// Shuffles the tracks that have not started yet, or restores queue order.
    /// Does not by itself open an output device; the caller holds the engine already.
    pub fn set_shuffle(&self, on: bool) {
        self.shared.shuffle.store(on, Ordering::Relaxed);
        self.send(Cmd::SetShuffle(on));
    }

    pub fn set_repeat(&self, mode: Repeat) {
        self.shared.repeat.store(mode as u8, Ordering::Relaxed);
        self.send(Cmd::SetRepeat(mode));
    }

    pub fn stop(&self) {
        self.send(Cmd::Stop);
    }

    pub fn seek(&self, secs: f64) {
        self.send(Cmd::Seek(secs));
    }

    /// Sets the volume, 0.0 (silent) to 1.0 (full).
    pub fn set_volume(&self, volume: f32) {
        let v = volume.clamp(0.0, 1.0);
        self.shared.volume.store(v.to_bits(), Ordering::Relaxed);
    }

    /// Every track start the output callback has seen since `play`, for timing checks.
    pub fn transitions(&self) -> Vec<Transition> {
        self.shared.lock().history.clone()
    }

    pub fn status(&self) -> Status {
        let ring = self.shared.lock();
        let volume = f32::from_bits(self.shared.volume.load(Ordering::Relaxed));
        let mut status = Status {
            state: "stopped",
            index: None,
            path: None,
            position_secs: 0.0,
            duration_secs: None,
            volume,
            queue_len: ring.queue_len,
            underrun_frames: ring.underrun_frames,
            error: ring.error.clone(),
            shuffle: self.shared.shuffle.load(Ordering::Relaxed),
            repeat: Repeat::from_u8(self.shared.repeat.load(Ordering::Relaxed)),
            replaygain: self
                .shared
                .replaygain
                .lock()
                .map(|c| c.mode.as_str().to_string())
                .unwrap_or_else(|_| "off".into()),
            replaygain_preamp: self
                .shared
                .replaygain
                .lock()
                .map(|c| c.preamp_db)
                .unwrap_or(0.0),
        };
        if ring.playing {
            status.state = if self.shared.paused.load(Ordering::Relaxed) {
                "paused"
            } else {
                "playing"
            };
            if let Some(m) = ring.marks.front() {
                let into = ring.played.saturating_sub(m.at_frame) as f64;
                status.index = Some(m.index);
                status.path = Some(m.path.clone());
                status.position_secs = m.start_secs + into / f64::from(self.shared.out_rate);
                status.duration_secs = m.duration_secs;
            }
        }
        status
    }

    fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Shutdown);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The audio thread: owns the cpal stream (it must stay on this thread) and decodes the queue.
fn worker_main(
    rx: Receiver<Cmd>,
    init: Sender<Result<Arc<Shared>, String>>,
    device: Option<String>,
) {
    let (shared, _stream) = match open_output(device.as_deref()) {
        Ok(v) => v,
        Err(e) => {
            let _ = init.send(Err(e));
            return;
        }
    };
    let _ = init.send(Ok(shared.clone()));

    let mut pipeline = Pipeline::new(shared.out_rate, shared.out_ch);
    let target_frames = (shared.out_rate / 2) as usize; // keep about half a second buffered
    let (mut buf, mut events) = (Vec::new(), Vec::new());
    let mut active = false;

    loop {
        let queued = shared.lock().buf.len() / shared.out_ch;
        let wait = if active && queued < target_frames {
            Duration::ZERO
        } else {
            Duration::from_millis(10)
        };
        match rx.recv_timeout(wait) {
            Ok(Cmd::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(cmd) => {
                let mut ring = shared.lock();
                match cmd {
                    Cmd::Play(paths, start) => {
                        ring.flush();
                        ring.history.clear();
                        ring.underrun_frames = 0;
                        ring.error = None;
                        ring.playing = true;
                        ring.exhausted = false;
                        pipeline.set_repeat(Repeat::from_u8(shared.repeat.load(Ordering::Relaxed)));
                        pipeline.set_shuffle(shared.shuffle.load(Ordering::Relaxed));
                        if let Ok(cfg) = shared.replaygain.lock() {
                            pipeline.set_replaygain(*cfg);
                        }
                        pipeline.set_queue(paths, start);
                        sync_queue(&mut ring, &pipeline);
                        active = true;
                    }
                    Cmd::Restore(paths, index, start) => {
                        ring.flush();
                        ring.history.clear();
                        ring.underrun_frames = 0;
                        ring.error = None;
                        ring.playing = true;
                        ring.exhausted = false;
                        pipeline.set_repeat(Repeat::from_u8(shared.repeat.load(Ordering::Relaxed)));
                        pipeline.set_shuffle(shared.shuffle.load(Ordering::Relaxed));
                        if let Ok(cfg) = shared.replaygain.lock() {
                            pipeline.set_replaygain(*cfg);
                        }
                        pipeline.restore_queue(paths, index, start);
                        sync_queue(&mut ring, &pipeline);
                        active = true;
                    }
                    Cmd::Enqueue(paths) => {
                        pipeline.append(paths);
                        sync_queue(&mut ring, &pipeline);
                        if ring.playing {
                            ring.exhausted = false;
                            active = true;
                        }
                    }
                    Cmd::PlayNext(paths) => {
                        pipeline.play_next(paths);
                        sync_queue(&mut ring, &pipeline);
                        if ring.playing {
                            ring.exhausted = false;
                            active = true;
                        }
                    }
                    Cmd::RemoveAt(pos) => match pipeline.remove_at(pos) {
                        Ok(removed_current) => {
                            sync_queue(&mut ring, &pipeline);
                            if removed_current {
                                ring.flush();
                                pipeline.reset_counter();
                                ring.exhausted = false;
                                active = ring.playing && pipeline.queue_len() > 0;
                                if pipeline.queue_len() == 0 {
                                    ring.playing = false;
                                    active = false;
                                }
                            }
                        }
                        Err(e) => ring.error = Some(e),
                    },
                    Cmd::MoveItem(from, to) => match pipeline.move_item(from, to) {
                        Ok(()) => {
                            sync_queue(&mut ring, &pipeline);
                        }
                        Err(e) => ring.error = Some(e),
                    },
                    Cmd::SetReplayGain(cfg) => pipeline.set_replaygain(cfg),
                    Cmd::ClearUpcoming => {
                        pipeline.clear_upcoming();
                        sync_queue(&mut ring, &pipeline);
                    }
                    Cmd::Next => {
                        pipeline.skip();
                        ring.flush();
                        pipeline.reset_counter();
                        active = ring.playing;
                        ring.exhausted = false;
                    }
                    Cmd::Jump(pos) => match pipeline.jump(pos) {
                        Ok(()) => {
                            ring.flush();
                            pipeline.reset_counter();
                            ring.exhausted = false;
                            active = ring.playing;
                        }
                        Err(e) => ring.error = Some(e),
                    },
                    Cmd::SetShuffle(on) => {
                        pipeline.set_shuffle(on);
                        sync_queue(&mut ring, &pipeline);
                    }
                    Cmd::SetRepeat(mode) => pipeline.set_repeat(mode),
                    Cmd::Seek(secs) => match pipeline.seek(secs) {
                        Ok(()) => {
                            // The flush drops the marks; keep the current track known.
                            let current = ring.marks.front().cloned();
                            ring.flush();
                            pipeline.reset_counter();
                            if let Some(m) = current {
                                ring.marks.push_back(Mark {
                                    at_frame: 0,
                                    start_secs: secs,
                                    ..m
                                });
                            }
                        }
                        Err(e) => ring.error = Some(e),
                    },
                    Cmd::Stop => {
                        pipeline.clear();
                        ring.queue.clear();
                        ring.queue_len = 0;
                        ring.flush();
                        ring.playing = false;
                        active = false;
                    }
                    Cmd::Shutdown => {}
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if active && queued < target_frames {
                    buf.clear();
                    events.clear();
                    let n = pipeline.fill(&mut buf, CHUNK_FRAMES, &mut events);
                    let mut ring = shared.lock();
                    for ev in events.drain(..) {
                        match ev {
                            Event::Started {
                                index,
                                path,
                                at_frame,
                                start_secs,
                                duration_secs,
                                open_ms,
                            } => ring.marks.push_back(Mark {
                                index,
                                path: path.display().to_string(),
                                at_frame,
                                start_secs,
                                duration_secs,
                                open_ms,
                            }),
                            Event::Failed { path, error } => {
                                ring.error = Some(format!("skipped {}: {error}", path.display()))
                            }
                        }
                    }
                    ring.buf.extend(buf.iter().copied());
                    if n == 0 && pipeline.is_done() {
                        ring.exhausted = true;
                        active = false;
                    }
                }
            }
        }
    }
}

/// Opens the default device and starts its stream (silent until audio is queued).
fn open_output(name: Option<&str>) -> Result<(Arc<Shared>, cpal::Stream), String> {
    let host = cpal::default_host();
    let device = match name {
        Some(name) => host
            .output_devices()
            .map_err(|e| e.to_string())?
            .find(|d| super::device_name(d) == name)
            .ok_or_else(|| format!("audio output device not found: {name}"))?,
        None => host
            .default_output_device()
            .ok_or("no audio output device")?,
    };
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let shared = Arc::new(Shared {
        ring: Mutex::new(Ring::default()),
        paused: AtomicBool::new(false),
        volume: AtomicU32::new(1.0f32.to_bits()),
        shuffle: AtomicBool::new(false),
        repeat: AtomicU8::new(Repeat::Off as u8),
        replaygain: Mutex::new(RgConfig::default()),
        out_rate: supported.sample_rate(),
        out_ch: usize::from(supported.channels()),
        device_name: super::device_name(&device),
        lost: AtomicBool::new(false),
    });
    let config = supported.config();
    let sh = shared.clone();
    let for_errors = shared.clone();
    let err_fn = move |e: cpal::Error| {
        eprintln!("audio stream error: {e}");
        if e.kind() == cpal::ErrorKind::DeviceNotAvailable {
            for_errors.lost.store(true, Ordering::Relaxed);
        }
    };
    macro_rules! build {
        ($t:ty) => {
            device.build_output_stream(
                config,
                move |out: &mut [$t], _| fill_output(&sh, out),
                err_fn,
                None,
            )
        };
    }
    let stream = match supported.sample_format() {
        SampleFormat::F32 => build!(f32),
        SampleFormat::I16 => build!(i16),
        SampleFormat::U16 => build!(u16),
        SampleFormat::I32 => build!(i32),
        other => return Err(format!("unsupported output sample format {other:?}")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok((shared, stream))
}

/// The output callback: copies buffered frames to the device and tracks track boundaries.
fn fill_output<T: SizedSample + FromSample<f32>>(shared: &Shared, out: &mut [T]) {
    let ch = shared.out_ch;
    let vol = f32::from_bits(shared.volume.load(Ordering::Relaxed));
    let mut ring = shared.lock();
    let mut written = 0;
    if ring.playing && !shared.paused.load(Ordering::Relaxed) {
        let before = ring.played;
        while written < out.len() {
            match ring.buf.pop_front() {
                Some(s) => out[written] = T::from_sample(s * vol),
                None => break,
            }
            written += 1;
        }
        let frames = (written / ch) as u64;
        ring.played += frames;
        let now = Instant::now();
        if frames > 0 && !ring.started_logged {
            ring.started_logged = true;
            if let Some(m) = ring.marks.front().cloned() {
                let underruns = ring.underrun_frames;
                ring.history.push(transition(&m, now, underruns));
            }
        }
        while ring.marks.len() > 1 && ring.marks[1].at_frame <= ring.played {
            ring.marks.pop_front();
            let m = ring.marks[0].clone();
            let offset = m.at_frame.saturating_sub(before) as f64 / f64::from(shared.out_rate);
            let at = now + Duration::from_secs_f64(offset);
            let underruns = ring.underrun_frames;
            ring.history.push(transition(&m, at, underruns));
        }
        let short = ((out.len() - written) / ch) as u64;
        if short > 0 {
            if ring.exhausted {
                ring.playing = false; // the queue finished
                ring.flush();
            } else if ring.started_logged {
                ring.underrun_frames += short; // ran dry mid-playback
            }
        }
    }
    out[written..].fill(T::EQUILIBRIUM);
}

/// Copies the pipeline's play order into the ring the UI and the callback read.
fn sync_queue(ring: &mut Ring, pipeline: &Pipeline) {
    ring.queue = pipeline
        .play_paths()
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    ring.queue_len = ring.queue.len();
    if let Some(idx) = pipeline.current_order_pos()
        && let Some(mark) = ring.marks.front_mut()
    {
        mark.index = idx;
    }
}

fn transition(m: &Mark, at: Instant, underrun_frames: u64) -> Transition {
    Transition {
        index: m.index,
        path: m.path.clone(),
        at_frame: m.at_frame,
        at,
        underrun_frames,
        open_ms: m.open_ms,
    }
}
