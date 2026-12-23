//! One track as a stream of f32 samples at the output rate and channel count.
//!
//! symphonia decodes (with its default gapless trimming of encoder delay and padding on, so MP3
//! with a LAME header and iTunes-style AAC lose their padding), channels are mapped to the output
//! layout, and rubato resamples when the file rate differs from the device rate.
//!
//! Files symphonia cannot decode (WMA and ASF always, anything else whose container or codec it
//! does not know) go to the optional FFmpeg sidecar when it is enabled (see crate::ffmpeg):
//! a separate process decodes to raw f32 PCM at the file's own rate and channels, and the same
//! channel mapping and resampling follow. Without FFmpeg such a file fails with a message that
//! starts with crate::ffmpeg::NEEDS_FFMPEG so the UI can offer to enable it. A DRM-protected
//! WMA or ASF file fails with crate::ffmpeg::DRM_WMA instead: nothing can decode it.

use std::fs::File;
use std::path::Path;

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Time, TimeBase, Timestamp};

use crate::ffmpeg::{self, Route};

/// Frames per resampler call.
const RESAMPLE_CHUNK: usize = 1024;
/// Frames read from the FFmpeg pipe per step.
const FFMPEG_CHUNK: usize = 4096;

/// The symphonia side of a track.
struct SymBackend {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    time_base: Option<TimeBase>,
}

/// What one step of a backend produced.
enum Fetch {
    /// Decoded frames (channel count, frame count) are in the scratch buffer.
    Frames(usize, usize),
    /// Nothing usable in this packet; try again.
    Skip,
    Eof,
}

impl SymBackend {
    fn next(&mut self, decoded: &mut Vec<f32>) -> Result<Fetch, String> {
        let packet = match self.format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) | Err(SymError::ResetRequired) => return Ok(Fetch::Eof),
            Err(e) => return Err(e.to_string()),
        };
        if packet.track_id != self.track_id {
            return Ok(Fetch::Skip);
        }
        let buf = match self.decoder.decode(&packet) {
            Ok(b) => b,
            // A damaged packet is skipped; playback continues with the next one.
            Err(SymError::DecodeError(_)) | Err(SymError::IoError(_)) => return Ok(Fetch::Skip),
            Err(e) => return Err(e.to_string()),
        };
        let src_ch = buf.spec().channels().count();
        let frames = buf.frames();
        if frames == 0 || src_ch == 0 {
            return Ok(Fetch::Skip);
        }
        decoded.clear();
        buf.copy_to_vec_interleaved::<f32>(decoded);
        Ok(Fetch::Frames(src_ch, frames))
    }

    /// Seeks; returns how many source frames to discard to land exactly on the requested time.
    fn seek(&mut self, secs: f64, src_rate: u32) -> Result<u64, String> {
        let time = Time::try_from_secs_f64(secs.max(0.0)).ok_or("bad seek time")?;
        let to = SeekTo::Time {
            time,
            track_id: Some(self.track_id),
        };
        let seeked = self
            .format
            .seek(SeekMode::Accurate, to)
            .map_err(|e| format!("seek failed: {e}"))?;
        self.decoder.reset();
        let delta = seeked.required_ts.get() - seeked.actual_ts.get();
        Ok(if delta <= 0 {
            0
        } else if let Some(tb) = self.time_base {
            let secs = tb.calc_time_saturating(Timestamp::new(delta)).as_secs_f64();
            (secs * f64::from(src_rate)).round() as u64
        } else {
            delta as u64
        })
    }
}

enum Backend {
    Symphonia(SymBackend),
    Ffmpeg(ffmpeg::Stream),
}

/// Why symphonia could not open a file.
enum SymOpenError {
    /// The container or codec is not one symphonia supports (or the file is not really audio).
    Unsupported(String),
    Other(String),
}

/// A decodable track whose output matches the audio device.
pub struct TrackSource {
    backend: Backend,
    src_rate: u32,
    out_rate: u32,
    out_ch: usize,
    duration_secs: Option<f64>,
    /// Interleaved decoder output in the file's own channel layout (scratch).
    decoded: Vec<f32>,
    /// Channel-mapped frames at the file rate, waiting for the resampler.
    mapped: Vec<f32>,
    rs: Option<Fft<f32>>,
    rs_out: Vec<f32>,
    /// Source frames still to discard after an accurate seek.
    skip_frames: u64,
    /// Source frames kept so far (sets the exact resampled length at the end of the track).
    real_in: u64,
    out_frames: u64,
    delay_left: usize,
    eof: bool,
    finished: bool,
    /// Linear ReplayGain multiplier (1.0 = unchanged).
    gain: f32,
}

impl TrackSource {
    /// Opens a file for output at out_rate Hz with out_ch channels, using the FFmpeg sidecar when
    /// it is enabled and the file needs it.
    pub fn open(path: &Path, out_rate: u32, out_ch: usize) -> Result<Self, String> {
        Self::open_with(path, out_rate, out_ch, ffmpeg::active().as_deref())
    }

    /// Like open with an explicit FFmpeg executable (None = not enabled).
    pub fn open_with(
        path: &Path,
        out_rate: u32,
        out_ch: usize,
        ffmpeg_exe: Option<&Path>,
    ) -> Result<Self, String> {
        // DRM-protected WMA cannot be decoded by FFmpeg either, so say so instead of offering
        // to download a decoder that would still fail.
        if ffmpeg::prefers_ffmpeg(path) && crate::asf::is_drm_protected(path) {
            return Err(ffmpeg::drm_message(path));
        }
        match ffmpeg::route(path, ffmpeg_exe.is_some()) {
            Route::NeedsFfmpeg => Err(ffmpeg::needs_ffmpeg_message(path)),
            Route::Ffmpeg => Self::open_ffmpeg(path, out_rate, out_ch, ffmpeg_exe.expect("routed")),
            Route::Symphonia => match Self::open_symphonia(path, out_rate, out_ch) {
                Ok(src) => Ok(src),
                Err(SymOpenError::Other(e)) => Err(e),
                Err(SymOpenError::Unsupported(e)) => {
                    match ffmpeg::route_after_failure(ffmpeg_exe.is_some()) {
                        Route::Ffmpeg => {
                            Self::open_ffmpeg(path, out_rate, out_ch, ffmpeg_exe.expect("routed"))
                                .map_err(|f| format!("{e}; FFmpeg: {f}"))
                        }
                        _ => Err(format!("{} ({e})", ffmpeg::needs_ffmpeg_message(path))),
                    }
                }
            },
        }
    }

    fn open_ffmpeg(path: &Path, out_rate: u32, out_ch: usize, exe: &Path) -> Result<Self, String> {
        let info = ffmpeg::probe(exe, path)?;
        let stream = ffmpeg::Stream::spawn(exe, path, &info, 0.0)?;
        let rs = make_resampler(info.sample_rate, out_rate, out_ch)?;
        let delay_left = rs.as_ref().map_or(0, |r| r.output_delay());
        Ok(Self {
            backend: Backend::Ffmpeg(stream),
            src_rate: info.sample_rate,
            out_rate,
            out_ch,
            duration_secs: info.duration_secs,
            decoded: Vec::new(),
            mapped: Vec::new(),
            rs,
            rs_out: Vec::new(),
            skip_frames: 0,
            real_in: 0,
            out_frames: 0,
            delay_left,
            eof: false,
            finished: false,
            gain: 1.0,
        })
    }

    fn open_symphonia(path: &Path, out_rate: u32, out_ch: usize) -> Result<Self, SymOpenError> {
        use SymOpenError::{Other, Unsupported};
        let file = File::open(path).map_err(|e| Other(format!("{}: {e}", path.display())))?;
        let mss = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let format = symphonia::default::get_probe()
            .probe(
                &hint,
                mss,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(|e| {
                Unsupported(format!(
                    "{}: unsupported or damaged file ({e})",
                    path.display()
                ))
            })?;
        let track = format
            .default_track(TrackType::Audio)
            .ok_or_else(|| Unsupported(format!("{}: no audio track", path.display())))?;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|p| p.audio())
            .ok_or_else(|| Unsupported(format!("{}: no audio parameters", path.display())))?;
        let src_rate = params
            .sample_rate
            .ok_or_else(|| Unsupported(format!("{}: unknown sample rate", path.display())))?;
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default())
            .map_err(|e| Unsupported(format!("{}: no decoder ({e})", path.display())))?;
        let track_id = track.id;
        let time_base = track.time_base;
        let duration_secs = track.num_frames.map(|n| n as f64 / f64::from(src_rate));

        let rs = make_resampler(src_rate, out_rate, out_ch).map_err(Other)?;
        let delay_left = rs.as_ref().map_or(0, |r| r.output_delay());
        Ok(Self {
            backend: Backend::Symphonia(SymBackend {
                format,
                decoder,
                track_id,
                time_base,
            }),
            src_rate,
            out_rate,
            out_ch,
            duration_secs,
            decoded: Vec::new(),
            mapped: Vec::new(),
            rs,
            rs_out: Vec::new(),
            skip_frames: 0,
            real_in: 0,
            out_frames: 0,
            delay_left,
            eof: false,
            finished: false,
            gain: 1.0,
        })
    }

    /// Sets the linear ReplayGain multiplier applied to every sample this track produces.
    pub fn set_gain(&mut self, gain: f32) {
        self.gain = if gain.is_finite() && gain >= 0.0 {
            gain
        } else {
            1.0
        };
    }

    /// Track length in seconds (without encoder delay and padding), when the file says.
    pub fn duration_secs(&self) -> Option<f64> {
        self.duration_secs
    }

    /// True once every frame has been returned by read.
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Appends at least min_frames output frames to dst (fewer only at the end of the
    /// track) and returns how many were added.
    pub fn read(&mut self, dst: &mut Vec<f32>, min_frames: usize) -> Result<usize, String> {
        let start = dst.len();
        while (dst.len() - start) / self.out_ch < min_frames && !self.finished {
            self.step(dst)?;
        }
        let added = (dst.len() - start) / self.out_ch;
        super::replaygain::apply(&mut dst[start..], self.gain);
        Ok(added)
    }

    /// Jumps to secs from the start of the track (sample-accurate; an FFmpeg track restarts
    /// its decoder process at that position).
    pub fn seek(&mut self, secs: f64) -> Result<(), String> {
        self.skip_frames = match &mut self.backend {
            Backend::Symphonia(s) => s.seek(secs, self.src_rate)?,
            Backend::Ffmpeg(f) => {
                f.restart(secs)?;
                0
            }
        };
        self.mapped.clear();
        self.real_in = 0;
        self.out_frames = 0;
        self.eof = false;
        self.finished = false;
        if let Some(rs) = self.rs.as_mut() {
            rs.reset();
            self.delay_left = rs.output_delay();
        }
        Ok(())
    }

    fn step(&mut self, dst: &mut Vec<f32>) -> Result<(), String> {
        if self.eof {
            self.flush_resampler(dst)?;
            self.finished = true;
            return Ok(());
        }
        let fetched = match &mut self.backend {
            Backend::Symphonia(s) => s.next(&mut self.decoded)?,
            Backend::Ffmpeg(f) => {
                self.decoded.clear();
                match f.read_frames(&mut self.decoded, FFMPEG_CHUNK)? {
                    0 => Fetch::Eof,
                    n => Fetch::Frames(f.channels(), n),
                }
            }
        };
        let (src_ch, frames) = match fetched {
            Fetch::Frames(ch, n) => (ch, n),
            Fetch::Skip => return Ok(()),
            Fetch::Eof => {
                self.eof = true;
                return Ok(());
            }
        };

        let skip = (self.skip_frames as usize).min(frames);
        self.skip_frames -= skip as u64;
        self.real_in += (frames - skip) as u64;
        let src = &self.decoded[skip * src_ch..];
        if self.rs.is_some() {
            map_channels(src, src_ch, self.out_ch, &mut self.mapped);
            self.resample_ready(dst, None)
        } else {
            map_channels(src, src_ch, self.out_ch, dst);
            self.out_frames += (frames - skip) as u64;
            Ok(())
        }
    }

    /// Runs the resampler on every full chunk in `mapped`. `cap` limits total output frames.
    fn resample_ready(&mut self, dst: &mut Vec<f32>, cap: Option<u64>) -> Result<(), String> {
        let ch = self.out_ch;
        let Some(rs) = self.rs.as_mut() else {
            return Ok(());
        };
        loop {
            let need = rs.input_frames_next();
            if self.mapped.len() < need * ch {
                return Ok(());
            }
            let max = rs.output_frames_max();
            self.rs_out.resize(max * ch, 0.0);
            let input = InterleavedSlice::new(&self.mapped[..need * ch], ch, need)
                .map_err(|e| format!("resampler: {e}"))?;
            let mut output = InterleavedSlice::new_mut(&mut self.rs_out[..], ch, max)
                .map_err(|e| format!("resampler: {e}"))?;
            let (used, produced) = rs
                .process_into_buffer(&input, &mut output, None)
                .map_err(|e| format!("resampler: {e}"))?;
            self.mapped.drain(..used * ch);

            // Drop the resampler's start-up delay, and (at the end of a track) anything past the
            // exact expected length.
            let start = self.delay_left.min(produced);
            self.delay_left -= start;
            let mut end = produced;
            if let Some(cap) = cap {
                let room = cap.saturating_sub(self.out_frames) as usize;
                end = end.min(start + room);
            }
            dst.extend_from_slice(&self.rs_out[start * ch..end * ch]);
            self.out_frames += (end - start) as u64;
        }
    }

    /// Pushes silence through the resampler to get its last frames, then trims to the exact length.
    fn flush_resampler(&mut self, dst: &mut Vec<f32>) -> Result<(), String> {
        let Some(need) = self.rs.as_ref().map(|r| r.input_frames_next()) else {
            return Ok(());
        };
        let expected = (self.real_in as f64 * f64::from(self.out_rate) / f64::from(self.src_rate))
            .ceil() as u64;
        let mut guard = 0;
        while self.out_frames < expected && guard < 1000 {
            let target = self.mapped.len().div_ceil(need * self.out_ch).max(1) * need * self.out_ch;
            self.mapped.resize(target, 0.0);
            self.resample_ready(dst, Some(expected))?;
            guard += 1;
        }
        Ok(())
    }
}

/// Appends `src` (interleaved, `src_ch` channels) to `dst` as `out_ch` channels.
///
/// Mono is copied to left and right; stereo to mono is averaged; any other layout keeps the first
/// `out_ch` channels and fills missing ones with silence (no surround downmix yet).
pub fn map_channels(src: &[f32], src_ch: usize, out_ch: usize, dst: &mut Vec<f32>) {
    if src_ch == out_ch {
        dst.extend_from_slice(src);
        return;
    }
    for frame in src.chunks_exact(src_ch) {
        if out_ch == 1 {
            dst.push(frame.iter().sum::<f32>() / src_ch as f32);
        } else if src_ch == 1 {
            (0..out_ch).for_each(|c| dst.push(if c < 2 { frame[0] } else { 0.0 }));
        } else {
            (0..out_ch).for_each(|c| dst.push(frame.get(c).copied().unwrap_or(0.0)));
        }
    }
}

fn make_resampler(src_rate: u32, out_rate: u32, out_ch: usize) -> Result<Option<Fft<f32>>, String> {
    if src_rate == out_rate {
        return Ok(None);
    }
    Fft::<f32>::new(
        src_rate as usize,
        out_rate as usize,
        RESAMPLE_CHUNK,
        out_ch,
        FixedSync::Input,
    )
    .map(Some)
    .map_err(|e| format!("resampler: {e}"))
}
