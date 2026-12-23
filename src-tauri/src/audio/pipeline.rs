//! The track queue: plays `TrackSource`s back to back as one continuous sample stream.
//!
//! The next track is opened (and its decoder primed) while the current one is still playing, and
//! its first frames are appended in the same buffer as the last frames of the previous track. The
//! output device never sees a boundary, so the join has no gap.
//!
//! Shuffle is a permutation of that queue (each track once per pass), not a fresh random pick
//! per track. Repeat-all replays the current play order. Repeat-one restarts the current track
//! from the beginning when it ends.

use std::path::PathBuf;
use std::time::Instant;

use super::Repeat;
use super::decode::TrackSource;
use super::replaygain::{self, Config as RgConfig};

/// Something the engine should know about, in stream order.
#[derive(Debug, Clone)]
pub enum Event {
    /// A track's first frame is at output frame `at_frame` (counted since the last reset).
    Started {
        index: usize,
        path: PathBuf,
        at_frame: u64,
        start_secs: f64,
        duration_secs: Option<f64>,
        /// How long opening and priming this track took, in milliseconds.
        open_ms: f64,
    },
    /// A track could not be opened or decoded and was skipped.
    Failed { path: PathBuf, error: String },
}

struct Slot {
    src: TrackSource,
    path: PathBuf,
    /// Position in the play order (`order`), not an index into `paths`.
    index: usize,
    start_secs: f64,
    open_ms: f64,
}

/// Tiny deterministic generator so shuffle tests can lock a seed. Zero is avoided: xorshift
/// stays at zero forever.
struct Rng(u64);

impl Rng {
    fn new() -> Self {
        let ticks = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0xA11CE);
        Self(ticks | 1)
    }

    fn next_usize(&mut self, n: usize) -> usize {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x as usize) % n
    }
}

fn fisher_yates(items: &mut [usize], rng: &mut Rng) {
    if items.len() < 2 {
        return;
    }
    for i in (1..items.len()).rev() {
        let j = rng.next_usize(i + 1);
        items.swap(i, j);
    }
}

/// A queue of files turned into one stream of interleaved f32 frames.
pub struct Pipeline {
    out_rate: u32,
    out_ch: usize,
    /// Files in the order they were queued.
    paths: Vec<PathBuf>,
    /// Play order as indices into `paths`. Identity until shuffle.
    order: Vec<usize>,
    /// Next position in `order` to open.
    next_pos: usize,
    first_start_secs: f64,
    /// Apply `first_start_secs` to the first track opened after `set_queue`.
    pending_start: bool,
    current: Option<Slot>,
    next: Option<Slot>,
    produced: u64,
    /// Output frame where the current track last started. Repeat-one restarts only after
    /// the track has produced frames beyond this, so a zero-length file cannot spin.
    last_restart_at: u64,
    repeat: Repeat,
    shuffle: bool,
    rng: Rng,
    replaygain: RgConfig,
}

impl Pipeline {
    pub fn new(out_rate: u32, out_ch: usize) -> Self {
        Self {
            out_rate,
            out_ch,
            paths: Vec::new(),
            order: Vec::new(),
            next_pos: 0,
            first_start_secs: 0.0,
            pending_start: false,
            current: None,
            next: None,
            produced: 0,
            last_restart_at: 0,
            repeat: Repeat::Off,
            shuffle: false,
            rng: Rng::new(),
            replaygain: RgConfig::default(),
        }
    }

    /// Updates ReplayGain mode/pre-amp and reapplies it to the open tracks.
    pub fn set_replaygain(&mut self, cfg: RgConfig) {
        self.replaygain = cfg;
        if let Some(slot) = self.current.as_mut() {
            apply_gain(slot, cfg);
        }
        if let Some(slot) = self.next.as_mut() {
            apply_gain(slot, cfg);
        }
    }

    /// Replaces the queue. The first track that plays starts `start_secs` into the file.
    /// Shuffle and repeat stay as they were; a shuffled queue is permuted before it starts.
    pub fn set_queue(&mut self, paths: Vec<PathBuf>, start_secs: f64) {
        let (shuffle, repeat) = (self.shuffle, self.repeat);
        self.clear();
        self.shuffle = shuffle;
        self.repeat = repeat;
        self.paths = paths;
        self.order = (0..self.paths.len()).collect();
        self.first_start_secs = start_secs.max(0.0);
        self.pending_start = true;
        if self.shuffle {
            fisher_yates(&mut self.order, &mut self.rng);
        }
    }

    /// Restores a saved play-order queue without permuting it again. Playback starts at
    /// `index` and `start_secs` into that track. Shuffle stays as it was so a later toggle
    /// still works; the saved order is treated as the current play order.
    pub fn restore_queue(&mut self, paths: Vec<PathBuf>, index: usize, start_secs: f64) {
        let (shuffle, repeat) = (self.shuffle, self.repeat);
        self.clear();
        self.shuffle = shuffle;
        self.repeat = repeat;
        self.paths = paths;
        self.order = (0..self.paths.len()).collect();
        if self.order.is_empty() {
            return;
        }
        self.next_pos = index.min(self.order.len() - 1);
        self.first_start_secs = start_secs.max(0.0);
        self.pending_start = true;
    }

    /// Adds files to the end of the queue. With shuffle on, the not-yet-playing tracks
    /// (including these) are permuted again.
    pub fn append(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let start = self.paths.len();
        self.paths.extend(paths);
        self.order.extend(start..self.paths.len());
        if self.shuffle {
            self.shuffle_upcoming();
        }
    }

    /// Inserts files immediately after the current track (or at the start if idle).
    /// Shuffle does not move these tracks: they play next, in the given order.
    pub fn play_next(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        self.rewind_preopen();
        let at = match &self.current {
            Some(c) => c.index + 1,
            None => self.next_pos.min(self.order.len()),
        };
        let start = self.paths.len();
        let n = paths.len();
        self.paths.extend(paths);
        let inserted: Vec<usize> = (start..start + n).collect();
        self.order.splice(at..at, inserted);
        if self.current.is_some() {
            self.next_pos = at;
        }
    }

    /// Removes the track at play-order position `pos`. Returns true when the current track
    /// was removed (the caller should drop buffered audio).
    pub fn remove_at(&mut self, pos: usize) -> Result<bool, String> {
        if pos >= self.order.len() {
            return Err("no such queue position".into());
        }
        self.rewind_preopen();
        let removing_current = self.current.as_ref().is_some_and(|c| c.index == pos);
        if removing_current {
            self.current = None;
        } else if let Some(slot) = self.current.as_mut()
            && slot.index > pos
        {
            slot.index -= 1;
        }
        self.order.remove(pos);
        self.compact_paths();
        self.next_pos = match &self.current {
            Some(c) => c.index + 1,
            None => pos.min(self.order.len()),
        };
        Ok(removing_current)
    }

    /// Moves the track at play-order `from` to `to`.
    pub fn move_item(&mut self, from: usize, to: usize) -> Result<(), String> {
        let len = self.order.len();
        if from >= len || to >= len {
            return Err("no such queue position".into());
        }
        if from == to {
            return Ok(());
        }
        self.rewind_preopen();
        let item = self.order.remove(from);
        self.order.insert(to, item);
        if let Some(slot) = self.current.as_mut() {
            let mut idx = slot.index;
            if idx == from {
                idx = to;
            } else if from < idx && to >= idx {
                idx -= 1;
            } else if from > idx && to <= idx {
                idx += 1;
            }
            slot.index = idx;
            self.next_pos = idx + 1;
        } else if self.next_pos == from {
            self.next_pos = to;
        }
        Ok(())
    }

    /// Drops every track after the one that is playing, keeping that one.
    pub fn clear_upcoming(&mut self) {
        self.next = None;
        let keep = match &self.current {
            Some(c) => c.index + 1,
            None => self.next_pos.min(self.order.len()),
        };
        self.order.truncate(keep);
        self.compact_paths();
        self.next_pos = self.order.len();
    }

    /// Empties the queue and stops producing audio. Shuffle and repeat are kept.
    pub fn clear(&mut self) {
        self.paths.clear();
        self.order.clear();
        self.next_pos = 0;
        self.first_start_secs = 0.0;
        self.pending_start = false;
        self.current = None;
        self.next = None;
        self.produced = 0;
        self.last_restart_at = 0;
    }

    pub fn set_repeat(&mut self, mode: Repeat) {
        if self.repeat == mode {
            return;
        }
        self.repeat = mode;
        if mode == Repeat::One {
            // A primed "next" track would play before the restart. Drop it.
            self.rewind_preopen();
        }
    }

    /// Turns shuffle on (permute everything not yet playing) or off (restore queue order
    /// and continue after the current track).
    pub fn set_shuffle(&mut self, on: bool) {
        if self.shuffle == on {
            return;
        }
        self.shuffle = on;
        if self.paths.is_empty() {
            return;
        }
        if on {
            self.shuffle_upcoming();
        } else {
            self.restore_order();
        }
    }

    /// Makes the next `fill` start at play-order position `pos`. The current track is abandoned.
    pub fn jump(&mut self, pos: usize) -> Result<(), String> {
        if self.order.is_empty() {
            return Err("nothing is playing".into());
        }
        if pos >= self.order.len() {
            return Err("no such queue position".into());
        }
        self.current = None;
        self.next = None;
        self.next_pos = pos;
        self.pending_start = false;
        self.last_restart_at = 0;
        Ok(())
    }

    /// Paths in play order, for the queue listing.
    pub fn play_paths(&self) -> Vec<PathBuf> {
        self.order
            .iter()
            .filter_map(|&i| self.paths.get(i).cloned())
            .collect()
    }

    /// Play-order position of the track being decoded, if one is open.
    pub fn current_order_pos(&self) -> Option<usize> {
        self.current.as_ref().map(|s| s.index)
    }

    fn rewind_preopen(&mut self) {
        if self.next.take().is_some() {
            self.next_pos = self.next_pos.saturating_sub(1);
        }
    }

    fn shuffle_upcoming(&mut self) {
        self.rewind_preopen();
        let start = self.next_pos.min(self.order.len());
        if start < self.order.len() {
            fisher_yates(&mut self.order[start..], &mut self.rng);
        }
    }

    fn restore_order(&mut self) {
        self.rewind_preopen();
        let current_path = self
            .current
            .as_ref()
            .and_then(|s| self.order.get(s.index).copied());
        let upcoming = if self.current.is_none() && self.next_pos < self.order.len() {
            self.order.get(self.next_pos).copied()
        } else {
            None
        };
        self.order = (0..self.paths.len()).collect();
        if let Some(pi) = current_path {
            if let Some(slot) = self.current.as_mut() {
                slot.index = pi;
            }
            self.next_pos = pi + 1;
        } else if let Some(pi) = upcoming {
            self.next_pos = pi;
        } else {
            self.next_pos = self.order.len();
        }
    }

    /// Drops path entries that the play order no longer mentions and remaps the indices.
    fn compact_paths(&mut self) {
        let mut new_paths = Vec::with_capacity(self.order.len());
        let mut map = vec![usize::MAX; self.paths.len()];
        for idx in &mut self.order {
            if *idx >= self.paths.len() {
                continue;
            }
            if map[*idx] == usize::MAX {
                map[*idx] = new_paths.len();
                new_paths.push(self.paths[*idx].clone());
            }
            *idx = map[*idx];
        }
        self.paths = new_paths;
    }

    #[cfg(test)]
    fn reseed(&mut self, seed: u64) {
        self.rng = Rng(seed | 1);
    }

    /// Restarts the frame counter (used when the consumer drops its buffered audio).
    pub fn reset_counter(&mut self) {
        self.produced = 0;
        self.last_restart_at = 0;
    }

    /// Abandons the current track; the pre-opened next track takes over on the next `fill`.
    pub fn skip(&mut self) {
        self.current = None;
    }

    /// Seeks within the current track.
    pub fn seek(&mut self, secs: f64) -> Result<(), String> {
        match self.current.as_mut() {
            Some(slot) => {
                slot.src.seek(secs)?;
                slot.start_secs = secs;
                Ok(())
            }
            None => Err("nothing is playing".into()),
        }
    }

    /// The track being played: (play-order position, path, start offset in seconds, length).
    pub fn current_info(&self) -> Option<(usize, PathBuf, f64, Option<f64>)> {
        let s = self.current.as_ref()?;
        Some((s.index, s.path.clone(), s.start_secs, s.src.duration_secs()))
    }

    /// True when every queued track has been played and repeat will not start another.
    pub fn is_done(&self) -> bool {
        if self.current.is_some() || self.next.is_some() {
            return false;
        }
        if self.next_pos < self.order.len() {
            return false;
        }
        self.repeat != Repeat::All || self.order.is_empty()
    }

    pub fn queue_len(&self) -> usize {
        self.order.len()
    }

    /// Appends about `want` frames to `buf` and returns how many were added (0 only at the end of the
    /// queue). A track change inside the chunk is not a break: the next track continues the buffer.
    pub fn fill(&mut self, buf: &mut Vec<f32>, want: usize, events: &mut Vec<Event>) -> usize {
        let mut added = 0;
        loop {
            if self.current.is_none() {
                self.preopen(events);
                let Some(slot) = self.next.take() else { break };
                events.push(Event::Started {
                    index: slot.index,
                    path: slot.path.clone(),
                    at_frame: self.produced,
                    start_secs: slot.start_secs,
                    duration_secs: slot.src.duration_secs(),
                    open_ms: slot.open_ms,
                });
                self.current = Some(slot);
                self.last_restart_at = self.produced;
                self.preopen(events); // prime the track after this one right away
            }
            if added >= want {
                break;
            }
            let outcome = {
                let Some(slot) = self.current.as_mut() else {
                    break;
                };
                match slot.src.read(buf, want - added) {
                    Ok(n) => {
                        added += n;
                        self.produced += n as u64;
                        if !slot.src.is_finished() {
                            ReadOutcome::Continue
                        } else if self.repeat == Repeat::One && self.produced > self.last_restart_at
                        {
                            // n can be 0: the read that notices the end sometimes adds no frames.
                            match slot.src.seek(0.0) {
                                Ok(()) => {
                                    slot.start_secs = 0.0;
                                    self.last_restart_at = self.produced;
                                    events.push(Event::Started {
                                        index: slot.index,
                                        path: slot.path.clone(),
                                        at_frame: self.produced,
                                        start_secs: 0.0,
                                        duration_secs: slot.src.duration_secs(),
                                        open_ms: 0.0,
                                    });
                                    ReadOutcome::Continue
                                }
                                Err(error) => ReadOutcome::Failed(error),
                            }
                        } else {
                            ReadOutcome::Finished
                        }
                    }
                    Err(error) => ReadOutcome::Failed(error),
                }
            };
            match outcome {
                ReadOutcome::Continue => {}
                ReadOutcome::Finished => self.current = None,
                ReadOutcome::Failed(error) => {
                    let path = self
                        .current
                        .as_ref()
                        .map(|s| s.path.clone())
                        .unwrap_or_default();
                    events.push(Event::Failed { path, error });
                    self.current = None;
                }
            }
        }
        added
    }

    /// Opens the next queued file so its decoder is ready before it is needed.
    fn preopen(&mut self, events: &mut Vec<Event>) {
        // Repeat-one restarts the open track in place, so it must not prime a different file.
        // The first track still has to be opened, which is when nothing is current or primed.
        if self.repeat == Repeat::One && (self.current.is_some() || self.next.is_some()) {
            return;
        }
        if self.next.is_none()
            && self.next_pos >= self.order.len()
            && self.repeat == Repeat::All
            && !self.order.is_empty()
        {
            // Replay the current play order. A shuffled order repeats as shuffled; toggling
            // shuffle builds a new permutation. Reshuffling here would skip tracks that landed
            // before the one still playing.
            self.next_pos = 0;
        }
        while self.next.is_none() && self.next_pos < self.order.len() {
            let pos = self.next_pos;
            self.next_pos += 1;
            let Some(path) = self
                .order
                .get(pos)
                .and_then(|&i| self.paths.get(i).cloned())
            else {
                continue;
            };
            let t0 = Instant::now();
            let start_at = if self.pending_start {
                self.pending_start = false;
                self.first_start_secs
            } else {
                0.0
            };
            let opened =
                TrackSource::open(&path, self.out_rate, self.out_ch).and_then(|mut src| {
                    if start_at > 0.0 {
                        src.seek(start_at)?;
                    }
                    Ok((src, start_at))
                });
            match opened {
                Ok((mut src, start_secs)) => {
                    let tags = replaygain::read_file(&path);
                    src.set_gain(self.replaygain.linear_gain(&tags));
                    let open_ms = t0.elapsed().as_secs_f64() * 1000.0;
                    self.next = Some(Slot {
                        src,
                        path,
                        index: pos,
                        start_secs,
                        open_ms,
                    });
                }
                Err(error) => events.push(Event::Failed { path, error }),
            }
        }
    }
}

fn apply_gain(slot: &mut Slot, cfg: RgConfig) {
    let tags = replaygain::read_file(&slot.path);
    slot.src.set_gain(cfg.linear_gain(&tags));
}

enum ReadOutcome {
    Continue,
    Finished,
    Failed(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;
    use std::path::Path;

    /// Writes a 16-bit PCM WAV file.
    fn write_wav(path: &Path, rate: u32, channels: u16, samples: &[i16]) {
        let data_len = (samples.len() * 2) as u32;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data_len).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes()); // PCM
        b.extend_from_slice(&channels.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
        b.extend_from_slice(&(channels * 2).to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data_len.to_le_bytes());
        for s in samples {
            b.extend_from_slice(&s.to_le_bytes());
        }
        std::fs::write(path, b).unwrap();
    }

    /// `n` frames of a sine wave starting at frame `offset` of a longer wave.
    fn sine(freq: f32, rate: u32, offset: usize, n: usize) -> Vec<i16> {
        (offset..offset + n)
            .map(|i| ((TAU * freq * i as f32 / rate as f32).sin() * 0.5 * 32767.0) as i16)
            .collect()
    }

    /// The in-memory sink: pulls the whole queue in odd-sized chunks, as the engine would.
    fn render_all(p: &mut Pipeline) -> (Vec<f32>, Vec<Event>) {
        let (mut out, mut events) = (Vec::new(), Vec::new());
        while p.fill(&mut out, 1000, &mut events) > 0 {}
        (out, events)
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("tunecraft-test-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Two WAVs cut from one sine wave must come out as that exact sine wave: same frame count,
    /// same values, nothing inserted or dropped at the join.
    #[test]
    fn same_rate_files_join_without_gap() {
        let dir = temp_dir("same-rate");
        let whole = sine(440.0, 44100, 0, 20000);
        let (a, b) = whole.split_at(12345);
        let (pa, pb) = (dir.join("a.wav"), dir.join("b.wav"));
        let stereo = |s: &[i16]| s.iter().flat_map(|&v| [v, v]).collect::<Vec<_>>();
        write_wav(&pa, 44100, 2, &stereo(a));
        write_wav(&pb, 44100, 2, &stereo(b));

        let mut p = Pipeline::new(44100, 2);
        p.set_queue(vec![pa, pb], 0.0);
        let (out, events) = render_all(&mut p);

        assert_eq!(
            out.len(),
            2 * 20000,
            "total frames must equal the sum of both files"
        );
        for (i, frame) in out.chunks(2).enumerate() {
            let want = f32::from(whole[i]) / 32768.0;
            assert!(
                (frame[0] - want).abs() < 1e-4 && (frame[1] - want).abs() < 1e-4,
                "frame {i}"
            );
        }
        let starts: Vec<u64> = events
            .iter()
            .filter_map(|e| match e {
                Event::Started { at_frame, .. } => Some(*at_frame),
                _ => None,
            })
            .collect();
        assert_eq!(starts, vec![0, 12345]);
        assert!(p.is_done());
        std::fs::remove_dir_all(dir).ok();
    }

    /// A 22.05 kHz mono file after a 44.1 kHz stereo file: the output has the exact expected
    /// length and the waveform stays smooth across the join.
    #[test]
    fn resampled_mono_file_joins_smoothly() {
        let dir = temp_dir("resample");
        // Whole periods, so both files start and end at zero crossings.
        let a = sine(441.0, 44100, 0, 10000);
        let b = sine(441.0, 22050, 0, 5000);
        let (pa, pb) = (dir.join("a.wav"), dir.join("b.wav"));
        write_wav(
            &pa,
            44100,
            2,
            &a.iter().flat_map(|&v| [v, v]).collect::<Vec<_>>(),
        );
        write_wav(&pb, 22050, 1, &b);

        let mut p = Pipeline::new(44100, 2);
        p.set_queue(vec![pa, pb], 0.0);
        let (out, events) = render_all(&mut p);

        assert_eq!(out.len(), 2 * 20000);
        let left: Vec<f32> = out.chunks(2).map(|f| f[0]).collect();
        // A 441 Hz sine at half scale moves at most ~0.031 per frame; allow some resampler ripple.
        let worst = left[9990..10010]
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max);
        assert!(worst < 0.08, "discontinuity at the join: {worst}");
        assert!(
            left[10100..19900].iter().any(|v| v.abs() > 0.4),
            "second track is audible"
        );
        assert!(events.iter().all(|e| matches!(e, Event::Started { .. })));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn unreadable_file_is_skipped() {
        let dir = temp_dir("skip");
        let good = dir.join("good.wav");
        write_wav(&good, 44100, 2, &[0i16; 2000]);
        let mut p = Pipeline::new(44100, 2);
        p.set_queue(vec![dir.join("missing.wav"), good], 0.0);
        let (out, events) = render_all(&mut p);
        assert_eq!(out.len(), 2000);
        assert!(events.iter().any(|e| matches!(e, Event::Failed { .. })));
        std::fs::remove_dir_all(dir).ok();
    }

    fn starts_of(p: &mut Pipeline, n: usize) -> Vec<(usize, std::path::PathBuf, u64)> {
        let (mut buf, mut events) = (Vec::new(), Vec::new());
        let mut starts = Vec::new();
        for _ in 0..20_000 {
            if starts.len() >= n {
                break;
            }
            buf.clear();
            let added = p.fill(&mut buf, 400, &mut events);
            for e in events.drain(..) {
                if let Event::Started {
                    index,
                    path,
                    at_frame,
                    ..
                } = e
                {
                    starts.push((index, path, at_frame));
                    if starts.len() >= n {
                        return starts;
                    }
                }
            }
            if added == 0 {
                break;
            }
        }
        starts
    }

    #[test]
    fn shuffle_is_a_deterministic_permutation_and_unshuffle_restores_order() {
        let paths: Vec<PathBuf> = (0..6).map(|i| PathBuf::from(format!("t{i}.wav"))).collect();
        let identity: Vec<usize> = (0..6).collect();
        let seed = (1..200u64)
            .find(|seed| {
                let mut p = Pipeline::new(44100, 2);
                p.reseed(*seed);
                p.set_shuffle(true);
                p.set_queue(paths.clone(), 0.0);
                p.order != identity
            })
            .expect("some seed shuffles six tracks");
        let mut once = Pipeline::new(44100, 2);
        once.reseed(seed);
        once.set_shuffle(true);
        once.set_queue(paths.clone(), 0.0);
        let mut twice = Pipeline::new(44100, 2);
        twice.reseed(seed);
        twice.set_shuffle(true);
        twice.set_queue(paths.clone(), 0.0);
        assert_eq!(once.order, twice.order, "same seed, same shuffle");
        let mut sorted = once.order.clone();
        sorted.sort();
        assert_eq!(sorted, identity, "each track once");
        once.set_shuffle(false);
        assert_eq!(once.order, identity);
        assert!(!once.shuffle);
    }

    #[test]
    fn shuffle_keeps_the_current_track_and_permutes_only_the_rest() {
        let dir = temp_dir("shuf-current");
        let files: Vec<PathBuf> = (0..4)
            .map(|i| {
                let path = dir.join(format!("{i}.wav"));
                write_wav(&path, 44100, 2, &sine(440.0, 44100, 0, 2000));
                path
            })
            .collect();
        let mut p = Pipeline::new(44100, 2);
        p.set_queue(files.clone(), 0.0);
        let mut buf = Vec::new();
        let mut events = Vec::new();
        assert!(p.fill(&mut buf, 100, &mut events) > 0);
        assert_eq!(p.current.as_ref().unwrap().path, files[0]);
        p.reseed(1);
        p.set_shuffle(true);
        assert_eq!(p.current.as_ref().unwrap().path, files[0]);
        assert_eq!(p.order[0], 0, "the playing track stays put");
        let mut rest = p.order[1..].to_vec();
        rest.sort();
        assert_eq!(rest, vec![1, 2, 3]);
        p.set_shuffle(false);
        assert_eq!(p.order, vec![0, 1, 2, 3]);
        assert_eq!(
            p.next_pos, 1,
            "playback continues with the original next track"
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn repeat_one_restarts_the_same_track_and_does_not_prime_the_next() {
        let dir = temp_dir("repeat-one");
        let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
        let stereo = |freq| {
            sine(freq, 44100, 0, 800)
                .into_iter()
                .flat_map(|v| [v, v])
                .collect::<Vec<_>>()
        };
        write_wav(&a, 44100, 2, &stereo(440.0));
        write_wav(&b, 44100, 2, &stereo(880.0));
        let mut p = Pipeline::new(44100, 2);
        p.set_repeat(Repeat::One);
        p.set_queue(vec![a.clone(), b], 0.0);
        let starts = starts_of(&mut p, 2);
        assert_eq!(starts.len(), 2, "{starts:?}");
        assert_eq!(starts[0].1, a);
        assert_eq!(starts[1].1, a);
        assert_eq!(
            starts[1].2, 800,
            "the restart begins where the first copy ended"
        );
        assert!(
            p.next.is_none(),
            "repeat-one does not open the following track"
        );
        assert!(!p.is_done());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn repeat_all_wraps_to_the_first_track() {
        let dir = temp_dir("repeat-all");
        let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
        let stereo = |freq| {
            sine(freq, 44100, 0, 600)
                .into_iter()
                .flat_map(|v| [v, v])
                .collect::<Vec<_>>()
        };
        write_wav(&a, 44100, 2, &stereo(440.0));
        write_wav(&b, 44100, 2, &stereo(880.0));
        let mut p = Pipeline::new(44100, 2);
        p.set_repeat(Repeat::All);
        p.set_queue(vec![a.clone(), b.clone()], 0.0);
        let starts = starts_of(&mut p, 3);
        assert_eq!(starts.len(), 3, "{starts:?}");
        assert_eq!(starts[0].1, a);
        assert_eq!(starts[1].1, b);
        assert_eq!(starts[2].1, a);
        assert_eq!(starts[2].0, 0);
        assert_eq!(starts[2].2, 1200);
        assert!(!p.is_done());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn jump_starts_a_later_track_and_keeps_the_queue() {
        let dir = temp_dir("jump");
        let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
        write_wav(&a, 44100, 2, &sine(440.0, 44100, 0, 500));
        write_wav(&b, 44100, 2, &sine(880.0, 44100, 0, 500));
        let mut p = Pipeline::new(44100, 2);
        p.set_queue(vec![a, b.clone()], 0.0);
        p.jump(1).unwrap();
        let starts = starts_of(&mut p, 1);
        assert_eq!(starts.len(), 1);
        assert_eq!((starts[0].0, starts[0].1.clone()), (1, b));
        assert_eq!(p.queue_len(), 2);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn restore_queue_starts_paused_order_at_the_saved_track() {
        let dir = temp_dir("restore");
        let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
        write_wav(&a, 44100, 2, &sine(440.0, 44100, 0, 800));
        write_wav(&b, 44100, 2, &sine(880.0, 44100, 0, 800));
        let mut p = Pipeline::new(44100, 2);
        p.set_shuffle(true);
        p.restore_queue(vec![a.clone(), b.clone()], 1, 0.0);
        let starts = starts_of(&mut p, 1);
        assert_eq!(starts.len(), 1);
        assert_eq!((starts[0].0, starts[0].1.clone()), (1, b.clone()));
        assert_eq!(p.play_paths(), vec![a, b]);
        assert!(p.jump(9).is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn play_next_inserts_after_the_current_track() {
        let paths: Vec<PathBuf> = (0..3).map(|i| PathBuf::from(format!("t{i}.wav"))).collect();
        let mut p = Pipeline::new(44100, 2);
        p.set_queue(paths, 0.0);
        p.play_next(vec![PathBuf::from("next.wav")]);
        let order: Vec<String> = p
            .play_paths()
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        // Nothing is open yet, so "next" lands at the start of the upcoming list.
        assert_eq!(order[0], "next.wav");
        assert_eq!(p.queue_len(), 4);
    }

    #[test]
    fn remove_and_reorder_update_the_play_order() {
        let paths: Vec<PathBuf> = (0..4).map(|i| PathBuf::from(format!("t{i}.wav"))).collect();
        let mut p = Pipeline::new(44100, 2);
        p.set_queue(paths, 0.0);
        p.move_item(0, 2).unwrap();
        let names = |p: &Pipeline| {
            p.play_paths()
                .iter()
                .map(|x| x.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&p), vec!["t1.wav", "t2.wav", "t0.wav", "t3.wav"]);
        p.remove_at(1).unwrap();
        assert_eq!(names(&p), vec!["t1.wav", "t0.wav", "t3.wav"]);
        assert!(p.remove_at(9).is_err());
        assert!(p.move_item(0, 9).is_err());
    }
}
