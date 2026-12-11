//! The track queue: plays `TrackSource`s back to back as one continuous sample stream.
//!
//! The next track is opened (and its decoder primed) while the current one is still playing, and
//! its first frames are appended in the same buffer as the last frames of the previous track. The
//! output device never sees a boundary, so the join has no gap.

use std::path::PathBuf;
use std::time::Instant;

use super::decode::TrackSource;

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
    index: usize,
    start_secs: f64,
    open_ms: f64,
}

/// A queue of files turned into one stream of interleaved f32 frames.
pub struct Pipeline {
    out_rate: u32,
    out_ch: usize,
    paths: Vec<PathBuf>,
    next_idx: usize,
    first_start_secs: f64,
    current: Option<Slot>,
    next: Option<Slot>,
    produced: u64,
}

impl Pipeline {
    pub fn new(out_rate: u32, out_ch: usize) -> Self {
        Self {
            out_rate,
            out_ch,
            paths: Vec::new(),
            next_idx: 0,
            first_start_secs: 0.0,
            current: None,
            next: None,
            produced: 0,
        }
    }

    /// Replaces the queue. The first track starts `start_secs` into the file.
    pub fn set_queue(&mut self, paths: Vec<PathBuf>, start_secs: f64) {
        self.clear();
        self.paths = paths;
        self.first_start_secs = start_secs;
    }

    /// Adds files to the end of the queue.
    pub fn append(&mut self, paths: Vec<PathBuf>) {
        self.paths.extend(paths);
    }

    /// Drops every track after the one that is playing, keeping that one.
    pub fn clear_upcoming(&mut self) {
        let keep = match &self.current {
            Some(c) => c.index + 1,
            None => self.next_idx.min(self.paths.len()),
        };
        self.paths.truncate(keep);
        self.next_idx = self.next_idx.min(keep);
        self.next = None;
    }

    /// Empties the queue and stops producing audio.
    pub fn clear(&mut self) {
        self.paths.clear();
        self.next_idx = 0;
        self.first_start_secs = 0.0;
        self.current = None;
        self.next = None;
        self.produced = 0;
    }

    /// Restarts the frame counter (used when the consumer drops its buffered audio).
    pub fn reset_counter(&mut self) {
        self.produced = 0;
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

    /// The track being played: (queue index, path, start offset in seconds, length in seconds).
    pub fn current_info(&self) -> Option<(usize, PathBuf, f64, Option<f64>)> {
        let s = self.current.as_ref()?;
        Some((s.index, s.path.clone(), s.start_secs, s.src.duration_secs()))
    }

    /// True when every queued track has been played.
    pub fn is_done(&self) -> bool {
        self.current.is_none() && self.next.is_none() && self.next_idx >= self.paths.len()
    }

    pub fn queue_len(&self) -> usize {
        self.paths.len()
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
                self.preopen(events); // prime the track after this one right away
            }
            if added >= want {
                break;
            }
            let Some(slot) = self.current.as_mut() else {
                break;
            };
            match slot.src.read(buf, want - added) {
                Ok(n) => {
                    added += n;
                    self.produced += n as u64;
                    if slot.src.is_finished() {
                        self.current = None;
                    }
                }
                Err(error) => {
                    events.push(Event::Failed {
                        path: slot.path.clone(),
                        error,
                    });
                    self.current = None;
                }
            }
        }
        added
    }

    /// Opens the next queued file so its decoder is ready before it is needed.
    fn preopen(&mut self, events: &mut Vec<Event>) {
        while self.next.is_none() && self.next_idx < self.paths.len() {
            let index = self.next_idx;
            self.next_idx += 1;
            let path = self.paths[index].clone();
            let t0 = Instant::now();
            let opened =
                TrackSource::open(&path, self.out_rate, self.out_ch).and_then(|mut src| {
                    let start = if index == 0 {
                        self.first_start_secs
                    } else {
                        0.0
                    };
                    if start > 0.0 {
                        src.seek(start)?;
                    }
                    Ok((src, start))
                });
            match opened {
                Ok((src, start_secs)) => {
                    let open_ms = t0.elapsed().as_secs_f64() * 1000.0;
                    self.next = Some(Slot {
                        src,
                        path,
                        index,
                        start_secs,
                        open_ms,
                    });
                }
                Err(error) => events.push(Event::Failed { path, error }),
            }
        }
    }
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
}
