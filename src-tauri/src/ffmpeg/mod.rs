//! The optional FFmpeg fallback decoder.
//!
//! TuneCraft never bundles FFmpeg. When the user enables "extra formats", an official static build
//! is downloaded on demand and checksummed (see install), or an FFmpeg already on the PATH or at a
//! chosen path is used. FFmpeg then runs as a separate sidecar process that decodes a file to raw
//! f32 PCM on its stdout, at the file's own sample rate and channel count; the normal pipeline
//! (channel mapping, resampler, output device) takes it from there. It is used only when symphonia
//! cannot decode a file: WMA and ASF always, and any other file symphonia fails to open.
//! DRM-protected WMA and ASF are recognized from the ASF header (and from FFmpeg's own refusal)
//! and fail with a plain-language message. FFmpeg cannot unlock those either.
//!
//! Playback features through the sidecar: seeking restarts the process with -ss at the new
//! position; pause just stops reading (the pipe fills and FFmpeg waits); stop and skip drop the
//! stream, which kills the child process. The next track is started ahead of time like any other,
//! so a join is nearly gapless, but WMA has no encoder-delay metadata that the pipeline could trim,
//! so a few milliseconds of codec delay can remain at the join. If the app is killed outright, the
//! child sees its pipe close and exits at its next write.

pub mod install;
pub mod setup;

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use crate::asf;

/// Errors for files that need FFmpeg start with this, so the UI can offer to enable it.
pub const NEEDS_FFMPEG: &str = "needs-ffmpeg";

/// Errors for DRM-protected WMA/ASF start with this, so the UI can explain that they cannot be played.
pub const DRM_WMA: &str = "drm-wma";

static ACTIVE: OnceLock<RwLock<Option<PathBuf>>> = OnceLock::new();

fn slot() -> &'static RwLock<Option<PathBuf>> {
    ACTIVE.get_or_init(|| RwLock::new(None))
}

/// The FFmpeg executable in use right now, if extra formats are enabled.
pub fn active() -> Option<PathBuf> {
    slot().read().ok().and_then(|g| g.clone())
}

/// Turns the fallback on (Some) or off (None) for every track opened from now on.
pub fn set_active(exe: Option<PathBuf>) {
    if let Ok(mut g) = slot().write() {
        *g = exe;
    }
}

/// Where a file should be decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Symphonia,
    Ffmpeg,
    /// The file needs FFmpeg and it is not enabled.
    NeedsFfmpeg,
}

/// Formats symphonia cannot decode at all, so they never try it.
pub fn prefers_ffmpeg(path: &Path) -> bool {
    let wma = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "wma" | "asf"));
    if !wma {
        return false;
    }
    // A misnamed file (a WAV or MP3 with a .wma extension) is not ASF. Symphonia can play it.
    // Unreadable headers keep the old route.
    !matches!(
        crate::magic::sniff(path),
        Some(kind) if kind != crate::magic::Container::Asf
    )
}

/// The first choice for a file.
pub fn route(path: &Path, ffmpeg_available: bool) -> Route {
    match (prefers_ffmpeg(path), ffmpeg_available) {
        (false, _) => Route::Symphonia,
        (true, true) => Route::Ffmpeg,
        (true, false) => Route::NeedsFfmpeg,
    }
}

/// The choice after symphonia failed to open a file.
pub fn route_after_failure(ffmpeg_available: bool) -> Route {
    if ffmpeg_available {
        Route::Ffmpeg
    } else {
        Route::NeedsFfmpeg
    }
}

fn file_label(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The error text for a file that needs FFmpeg while it is not enabled.
pub fn needs_ffmpeg_message(path: &Path) -> String {
    format!(
        "{NEEDS_FFMPEG}: {} needs FFmpeg to play (Settings > Extra formats)",
        file_label(path)
    )
}

pub fn is_needs_ffmpeg(error: &str) -> bool {
    error.contains(NEEDS_FFMPEG)
}

/// Plain-language explanation for a DRM-protected WMA or ASF file.
pub fn drm_message(path: &Path) -> String {
    format!(
        "{DRM_WMA}: {} is protected by DRM (Digital Rights Management) and cannot be played. The audio is locked in the file, and TuneCraft cannot unlock it.",
        file_label(path)
    )
}

pub fn is_drm_message(error: &str) -> bool {
    error.contains(DRM_WMA)
}

/// True when FFmpeg's own error text says the stream is DRM-protected or encrypted.
pub fn mentions_drm(stderr: &str) -> bool {
    let t = stderr.to_ascii_lowercase();
    t.contains("drm") || t.contains("encrypted content") || t.contains("content encryption")
}

/// The error to show when a decode produced no audio. DRM refusals from FFmpeg become [drm_message].
pub fn decode_failure_message(path: &Path, ffmpeg_stderr: &str, fallback: &str) -> String {
    if mentions_drm(ffmpeg_stderr) {
        return drm_message(path);
    }
    let name = file_label(path);
    let tail = ffmpeg_stderr.trim();
    if tail.is_empty() {
        format!("{name}: {fallback}")
    } else {
        format!("{name}: {tail}")
    }
}

/// A command for a child process that does not flash a console window on Windows.
pub fn command(exe: &Path) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut c = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// "9.1" from "ffmpeg version 9.1-essentials_build-www.gyan.dev Copyright ...".
pub fn parse_version(output: &str) -> Option<String> {
    let line = output.lines().next()?;
    let rest = line.split("version ").nth(1)?;
    Some(rest.split_whitespace().next()?.to_string())
}

/// Runs the executable with -version and returns its version text.
pub fn version(exe: &Path) -> Result<String, String> {
    let out = command(exe)
        .arg("-version")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run {}: {e}", exe.display()))?;
    parse_version(&String::from_utf8_lossy(&out.stdout))
        .ok_or_else(|| format!("{} does not look like FFmpeg", exe.display()))
}

/// The first ffmpeg on the PATH.
pub fn find_on_path() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// What FFmpeg needs to know about a file to decode it at its own rate and channel count.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioInfo {
    pub sample_rate: u32,
    pub channels: usize,
    pub duration_secs: Option<f64>,
}

/// Finds the sample rate, channels and length of a file: from the ASF header for WMA (no process
/// needed), else with ffprobe next to the FFmpeg executable, else from FFmpeg's own banner.
pub fn probe(exe: &Path, path: &Path) -> Result<AudioInfo, String> {
    if let Ok(info) = asf::read(path)
        && let (Some(rate), Some(ch)) = (info.sample_rate, info.channels)
        && rate > 0
        && ch > 0
    {
        return Ok(AudioInfo {
            sample_rate: rate as u32,
            channels: ch as usize,
            duration_secs: info.duration_ms.map(|ms| ms as f64 / 1000.0),
        });
    }
    let probe_exe = exe.with_file_name(if cfg!(windows) {
        "ffprobe.exe"
    } else {
        "ffprobe"
    });
    if probe_exe.is_file()
        && let Some(info) = probe_with_ffprobe(&probe_exe, path)
    {
        return Ok(info);
    }
    let out = command(exe)
        .args(["-hide_banner", "-nostdin", "-i"])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run {}: {e}", exe.display()))?;
    parse_banner(&String::from_utf8_lossy(&out.stderr))
        .ok_or_else(|| format!("{}: FFmpeg found no audio stream", path.display()))
}

fn probe_with_ffprobe(exe: &Path, path: &Path) -> Option<AudioInfo> {
    let out = command(exe)
        .args([
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=sample_rate,channels:format=duration",
            "-of",
            "json",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let s = v.get("streams")?.get(0)?;
    let rate: u32 = s.get("sample_rate")?.as_str()?.parse().ok()?;
    let channels = s.get("channels")?.as_u64()? as usize;
    let duration_secs = v
        .get("format")?
        .get("duration")?
        .as_str()?
        .parse::<f64>()
        .ok();
    (rate > 0 && channels > 0).then_some(AudioInfo {
        sample_rate: rate,
        channels,
        duration_secs,
    })
}

/// Tags and properties read by ffprobe (used for files whose tags the project's own readers cannot
/// parse, when FFmpeg is enabled).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Probed {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub genre: Option<String>,
    pub composer: Option<String>,
    pub comment: Option<String>,
    pub year: Option<i64>,
    pub track_no: Option<i64>,
    pub disc_no: Option<i64>,
    pub duration_ms: Option<i64>,
    pub sample_rate: Option<i64>,
    pub channels: Option<i64>,
    pub bit_depth: Option<i64>,
    pub bitrate: Option<i64>,
    pub codec: Option<String>,
}

/// Parses the JSON that "ffprobe -show_format -show_streams -of json" prints.
pub fn parse_probe_json(json: &str) -> Option<Probed> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let stream = v
        .get("streams")?
        .as_array()?
        .iter()
        .find(|s| s.get("codec_type").and_then(|t| t.as_str()) == Some("audio"))?;
    let format = v.get("format");
    // Tag names differ in case between containers; compare them lowercase.
    let tags: std::collections::HashMap<String, String> =
        [stream.get("tags"), format.and_then(|f| f.get("tags"))]
            .into_iter()
            .flatten()
            .filter_map(|t| t.as_object())
            .flat_map(|o| {
                o.iter()
                    .filter_map(|(k, v)| Some((k.to_lowercase(), v.as_str()?.trim().to_string())))
            })
            .filter(|(_, v)| !v.is_empty())
            .collect();
    let tag = |names: &[&str]| names.iter().find_map(|n| tags.get(*n).cloned());
    let num = |names: &[&str]| {
        tag(names).and_then(|t| {
            t.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse::<i64>()
                .ok()
        })
    };
    let int = |v: Option<&serde_json::Value>| {
        v.and_then(|x| x.as_i64().or_else(|| x.as_str()?.parse().ok()))
    };
    Some(Probed {
        title: tag(&["title"]),
        artist: tag(&["artist"]),
        album: tag(&["album"]),
        album_artist: tag(&["album_artist", "albumartist"]),
        genre: tag(&["genre"]),
        composer: tag(&["composer"]),
        comment: tag(&["comment", "description"]),
        year: num(&["date", "year"]).filter(|&y| y > 0),
        track_no: num(&["track", "tracknumber"]).filter(|&t| t > 0),
        disc_no: num(&["disc", "discnumber"]).filter(|&d| d > 0),
        duration_ms: format
            .and_then(|f| f.get("duration"))
            .and_then(|d| d.as_str()?.parse::<f64>().ok())
            .map(|s| (s * 1000.0).round() as i64),
        sample_rate: int(stream.get("sample_rate")),
        channels: int(stream.get("channels")),
        bit_depth: int(stream.get("bits_per_raw_sample"))
            .or_else(|| int(stream.get("bits_per_sample")))
            .filter(|&b| b > 0),
        bitrate: int(stream.get("bit_rate"))
            .or_else(|| int(format.and_then(|f| f.get("bit_rate"))))
            .map(|b| (b + 500) / 1000),
        codec: stream
            .get("codec_name")
            .and_then(|c| c.as_str())
            .map(|c| c.to_uppercase()),
    })
}

/// Runs ffprobe (next to the FFmpeg executable) on a file; None when it is not there or fails.
pub fn probe_tags(exe: &Path, path: &Path) -> Option<Probed> {
    let probe_exe = exe.with_file_name(if cfg!(windows) {
        "ffprobe.exe"
    } else {
        "ffprobe"
    });
    if !probe_exe.is_file() {
        return None;
    }
    let out = command(&probe_exe)
        .args([
            "-v",
            "error",
            "-show_format",
            "-show_streams",
            "-of",
            "json",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    parse_probe_json(&String::from_utf8_lossy(&out.stdout))
}

/// Reads rate, channels and duration from the text "ffmpeg -i file" prints on stderr.
pub fn parse_banner(text: &str) -> Option<AudioInfo> {
    let line = text.lines().find(|l| l.contains("Audio:"))?;
    let fields: Vec<&str> = line
        .split("Audio:")
        .nth(1)?
        .split(',')
        .map(str::trim)
        .collect();
    let sample_rate = fields
        .iter()
        .find_map(|f| f.strip_suffix(" Hz")?.trim().parse::<u32>().ok())?;
    let channels = fields.iter().find_map(|f| {
        let word = f.split(['(', ' ']).next().unwrap_or("");
        match word {
            "mono" => Some(1),
            "stereo" => Some(2),
            "quad" => Some(4),
            "5.0" => Some(5),
            "5.1" => Some(6),
            "6.1" => Some(7),
            "7.1" => Some(8),
            _ => f.strip_suffix(" channels")?.trim().parse::<usize>().ok(),
        }
    })?;
    let duration_secs = text.lines().find_map(|l| {
        let t = l.trim().strip_prefix("Duration: ")?.split(',').next()?;
        let mut parts = t.split(':');
        let h: f64 = parts.next()?.parse().ok()?;
        let m: f64 = parts.next()?.parse().ok()?;
        let s: f64 = parts.next()?.parse().ok()?;
        Some(h * 3600.0 + m * 60.0 + s)
    });
    Some(AudioInfo {
        sample_rate,
        channels,
        duration_secs,
    })
}

/// The FFmpeg arguments that decode `path` to raw f32 little-endian PCM on stdout.
pub fn decode_args(path: &Path, info: &AudioInfo, start_secs: f64) -> Vec<OsString> {
    let mut a: Vec<OsString> = ["-hide_banner", "-nostdin", "-v", "error"]
        .map(OsString::from)
        .to_vec();
    if start_secs > 0.0 {
        a.push("-ss".into());
        a.push(format!("{start_secs:.3}").into());
    }
    a.push("-i".into());
    a.push(path.as_os_str().to_owned());
    for s in [
        "-map",
        "0:a:0",
        "-vn",
        "-sn",
        "-dn",
        "-f",
        "f32le",
        "-acodec",
        "pcm_f32le",
        "-ar",
    ] {
        a.push(s.into());
    }
    a.push(info.sample_rate.to_string().into());
    a.push("-ac".into());
    a.push(info.channels.to_string().into());
    a.push("pipe:1".into());
    a
}

/// A running FFmpeg decode: raw f32 frames come out of read_frames.
pub struct Stream {
    exe: PathBuf,
    path: PathBuf,
    info: AudioInfo,
    child: Option<Child>,
    out: Option<ChildStdout>,
    errors: Arc<Mutex<String>>,
    /// Bytes read from the pipe that do not yet make a whole frame.
    carry: Vec<u8>,
    frames: u64,
}

impl Stream {
    /// Starts decoding at start_secs and waits for the first audio (or the failure).
    pub fn spawn(
        exe: &Path,
        path: &Path,
        info: &AudioInfo,
        start_secs: f64,
    ) -> Result<Self, String> {
        let mut s = Self {
            exe: exe.to_path_buf(),
            path: path.to_path_buf(),
            info: info.clone(),
            child: None,
            out: None,
            errors: Arc::default(),
            carry: Vec::new(),
            frames: 0,
        };
        s.start(start_secs)?;
        Ok(s)
    }

    fn start(&mut self, start_secs: f64) -> Result<(), String> {
        self.stop();
        self.carry.clear();
        self.frames = 0;
        self.errors = Arc::default();
        let mut child = command(&self.exe)
            .args(decode_args(&self.path, &self.info, start_secs))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot start FFmpeg ({}): {e}", self.exe.display()))?;
        if let Some(mut err) = child.stderr.take() {
            let tail = self.errors.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 1024];
                while let Ok(n) = err.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    if let Ok(mut t) = tail.lock() {
                        t.push_str(&String::from_utf8_lossy(&buf[..n]));
                        if t.len() > 2000 {
                            let cut = t.len() - 2000;
                            let at = (cut..t.len())
                                .find(|&i| t.is_char_boundary(i))
                                .unwrap_or(t.len());
                            t.drain(..at);
                        }
                    }
                }
            });
        }
        self.out = child.stdout.take();
        self.child = Some(child);
        // Prime: wait for the first bytes so that a failure is reported when the track is opened.
        let mut first = vec![0u8; 4096];
        let n = self.read_some(&mut first)?;
        self.carry.extend_from_slice(&first[..n]);
        if n == 0 {
            return Err(self.failure("FFmpeg produced no audio"));
        }
        Ok(())
    }

    fn read_some(&mut self, buf: &mut [u8]) -> Result<usize, String> {
        match self.out.as_mut() {
            Some(o) => o.read(buf).map_err(|e| format!("FFmpeg pipe: {e}")),
            None => Ok(0),
        }
    }

    /// The reason a decode ended without audio: FFmpeg's own message when it has one.
    fn failure(&mut self, fallback: &str) -> String {
        if let Some(mut c) = self.child.take() {
            let _ = c.wait();
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
        let tail = self
            .errors
            .lock()
            .map(|t| t.trim().to_string())
            .unwrap_or_default();
        decode_failure_message(&self.path, &tail, fallback)
    }

    pub fn channels(&self) -> usize {
        self.info.channels
    }

    /// Appends up to max_frames interleaved frames to out; returns 0 at the end of the file.
    pub fn read_frames(&mut self, out: &mut Vec<f32>, max_frames: usize) -> Result<usize, String> {
        let frame_bytes = 4 * self.info.channels;
        let want = max_frames * frame_bytes;
        let mut buf = vec![0u8; want.saturating_sub(self.carry.len()).max(1)];
        let mut filled = 0;
        while self.carry.len() + filled < want {
            let n = self.read_some(&mut buf[filled..])?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        self.carry.extend_from_slice(&buf[..filled]);
        let whole = self.carry.len() / frame_bytes * frame_bytes;
        let (words, _) = self.carry[..whole].as_chunks::<4>();
        out.extend(words.iter().map(|b| f32::from_le_bytes(*b)));
        self.carry.drain(..whole);
        let frames = whole / frame_bytes;
        self.frames += frames as u64;
        if frames == 0 && self.frames == 0 {
            return Err(self.failure("FFmpeg produced no audio"));
        }
        if frames == 0 {
            self.stop();
        }
        Ok(frames)
    }

    /// Restarts decoding at start_secs (a seek).
    pub fn restart(&mut self, start_secs: f64) -> Result<(), String> {
        self.start(start_secs)
    }

    fn stop(&mut self) {
        self.out = None;
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routing_decisions() {
        let wma = Path::new("/m/a.WMA");
        let mp3 = Path::new("/m/a.mp3");
        assert_eq!(route(wma, false), Route::NeedsFfmpeg);
        assert_eq!(route(wma, true), Route::Ffmpeg);
        assert_eq!(route(Path::new("x.asf"), true), Route::Ffmpeg);
        assert_eq!(route(mp3, false), Route::Symphonia);
        assert_eq!(
            route(mp3, true),
            Route::Symphonia,
            "FFmpeg is only a fallback for what symphonia can read"
        );
        assert_eq!(route_after_failure(true), Route::Ffmpeg);
        assert_eq!(route_after_failure(false), Route::NeedsFfmpeg);
        assert!(is_needs_ffmpeg(&needs_ffmpeg_message(wma)));
        assert!(!is_needs_ffmpeg("skipped x.mp3: no such file"));
        let drm = drm_message(wma);
        assert!(is_drm_message(&drm), "{drm}");
        assert!(!is_needs_ffmpeg(&drm));
        assert_eq!(
            decode_failure_message(wma, "DRM protected stream detected", "no audio"),
            drm
        );
        assert_eq!(
            decode_failure_message(wma, "[asf] Encrypted content, not supported\n", "no audio"),
            drm
        );
        assert_eq!(
            decode_failure_message(mp3, "Invalid data found when processing input", "no audio"),
            "a.mp3: Invalid data found when processing input"
        );
        assert_eq!(
            decode_failure_message(mp3, "  ", "FFmpeg produced no audio"),
            "a.mp3: FFmpeg produced no audio"
        );
    }

    #[test]
    fn a_wma_without_ffmpeg_asks_for_it_and_a_missing_mp3_does_not() {
        use crate::audio::decode::TrackSource;
        let dir = std::env::temp_dir().join(format!("tunecraft-route-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wma = dir.join("song.wma");
        std::fs::write(&wma, b"whatever").unwrap();
        let e = TrackSource::open_with(&wma, 44100, 2, None).err().unwrap();
        assert!(is_needs_ffmpeg(&e), "{e}");
        // A DRM-protected WMA is explained in plain language, with or without FFmpeg.
        let protected = dir.join("locked.wma");
        std::fs::write(
            &protected,
            crate::asf::testing::Builder {
                content_encryption: true,
                ..crate::asf::testing::Builder::default()
            }
            .build(),
        )
        .unwrap();
        let e = TrackSource::open_with(&protected, 44100, 2, None)
            .err()
            .unwrap();
        assert!(is_drm_message(&e), "{e}");
        assert!(!is_needs_ffmpeg(&e), "{e}");
        let e = TrackSource::open_with(&protected, 44100, 2, Some(Path::new("ffmpeg")))
            .err()
            .unwrap();
        assert!(is_drm_message(&e), "{e}");
        // Not audio at all and no FFmpeg: also offered, since FFmpeg might know the format.
        let junk = dir.join("song.mka");
        std::fs::write(&junk, b"not audio").unwrap();
        assert!(is_needs_ffmpeg(
            &TrackSource::open_with(&junk, 44100, 2, None).err().unwrap()
        ));
        // A file that does not exist is a plain error.
        let e = TrackSource::open_with(&dir.join("gone.mp3"), 44100, 2, None)
            .err()
            .unwrap();
        assert!(!is_needs_ffmpeg(&e), "{e}");
        std::fs::remove_dir_all(dir).ok();
    }

    /// A real WMA written by FFmpeg's ASF muxer (generated 0.6 s sine tone, mono, 22.05 kHz).
    fn fixture() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tone.wma")
    }

    fn real_ffmpeg() -> Option<PathBuf> {
        std::env::var_os("TUNECRAFT_FFMPEG")
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .or_else(find_on_path)
    }

    #[test]
    fn a_real_ffmpeg_decodes_a_wma_with_seek_and_resampling() {
        use crate::audio::decode::TrackSource;
        let Some(exe) = real_ffmpeg() else {
            eprintln!("skipped: no ffmpeg (set TUNECRAFT_FFMPEG or put ffmpeg on the PATH)");
            return;
        };
        let read_all = |t: &mut TrackSource| {
            let mut v = Vec::new();
            while !t.is_finished() {
                t.read(&mut v, 4096).unwrap();
            }
            v
        };
        let mut t = TrackSource::open_with(&fixture(), 48000, 2, Some(&exe)).unwrap();
        assert!(
            (t.duration_secs().unwrap() - 0.6).abs() < 0.1,
            "{:?}",
            t.duration_secs()
        );
        let all = read_all(&mut t);
        let frames = all.len() / 2;
        assert!(
            (frames as f64 - 0.6 * 48000.0).abs() < 4800.0,
            "{frames} frames at 48 kHz"
        );
        let peak = all.iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.1 && peak <= 1.0, "a sine tone, peak {peak}");
        assert!(
            all.as_chunks::<2>().0.iter().all(|f| f[0] == f[1]),
            "mono is copied to both channels"
        );
        // Seek restarts the decoder process at the new position.
        t.seek(0.3).unwrap();
        let rest = read_all(&mut t).len() / 2;
        assert!(
            (rest as f64 - 0.3 * 48000.0).abs() < 4800.0,
            "{rest} frames after seeking to 0.3 s"
        );
        // No resampling when the rates match.
        let mut same = TrackSource::open_with(&fixture(), 22050, 1, Some(&exe)).unwrap();
        let n = read_all(&mut same).len();
        assert!((n as f64 - 0.6 * 22050.0).abs() < 2200.0, "{n}");
        // A file FFmpeg cannot decode is an error that says why.
        let dir = std::env::temp_dir().join(format!("tunecraft-ffbad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bad = dir.join("bad.wma");
        std::fs::write(&bad, b"this is not a wma file at all").unwrap();
        assert!(TrackSource::open_with(&bad, 48000, 2, Some(&exe)).is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn ffprobe_json_gives_tags_and_properties() {
        let json = r#"{"streams":[{"codec_type":"audio","codec_name":"wmav2","sample_rate":"44100","channels":2,"bit_rate":"128000"}],
          "format":{"duration":"225.120000","bit_rate":"131000","tags":{"TITLE":"Song","Artist":"Band","album":"Rec","track":"3/12","date":"1999-05-01","WM/Foo":"x"}}}"#;
        let p = parse_probe_json(json).unwrap();
        assert_eq!(
            (p.title.as_deref(), p.artist.as_deref(), p.album.as_deref()),
            (Some("Song"), Some("Band"), Some("Rec"))
        );
        assert_eq!(
            (
                p.track_no,
                p.year,
                p.sample_rate,
                p.channels,
                p.bitrate,
                p.duration_ms
            ),
            (
                Some(3),
                Some(1999),
                Some(44100),
                Some(2),
                Some(128),
                Some(225_120)
            )
        );
        assert_eq!(p.codec.as_deref(), Some("WMAV2"));
        assert!(parse_probe_json("{}").is_none() && parse_probe_json("not json").is_none());
    }

    #[test]
    fn version_banner_and_args() {
        assert_eq!(
            parse_version(
                "ffmpeg version 9.1-essentials_build-www.gyan.dev Copyright (c) 2000-2026"
            )
            .as_deref(),
            Some("9.1-essentials_build-www.gyan.dev")
        );
        assert_eq!(
            parse_version("ffmpeg version n7.0.2-static https://johnvansickle.com/ffmpeg/")
                .as_deref(),
            Some("n7.0.2-static")
        );
        assert_eq!(parse_version("not ffmpeg"), None);
        let banner = "Input #0, asf, from 'a.wma':\n  Duration: 00:03:45.12, start: 0.000000, bitrate: 128 kb/s\n  Stream #0:0: Audio: wmav2 (a[1][0][0] / 0x0161), 44100 Hz, stereo, fltp, 128 kb/s\n";
        let i = parse_banner(banner).unwrap();
        assert_eq!((i.sample_rate, i.channels), (44100, 2));
        assert!((i.duration_secs.unwrap() - 225.12).abs() < 1e-6);
        let six = "Stream #0:0: Audio: wmapro, 48000 Hz, 5.1(side), fltp, 384 kb/s";
        assert_eq!(parse_banner(six).unwrap().channels, 6);
        assert_eq!(
            parse_banner("Stream #0:0: Audio: x, 8000 Hz, 3 channels, s16")
                .unwrap()
                .channels,
            3
        );
        assert!(parse_banner("Stream #0:0: Video: h264").is_none());
        let a = decode_args(Path::new("a b.wma"), &i, 12.3456);
        let s: Vec<String> = a.iter().map(|x| x.to_string_lossy().into_owned()).collect();
        let joined = s.join(" ");
        assert!(joined.contains("-ss 12.346 -i a b.wma"), "{joined}");
        assert!(joined.ends_with("-ar 44100 -ac 2 pipe:1"), "{joined}");
        assert!(
            !decode_args(Path::new("a.wma"), &i, 0.0)
                .iter()
                .any(|x| x == "-ss")
        );
    }
}
