//! tunecraft: command-line control for the TuneCraft music player, plus an MCP server for AI agents.
//!
//! The app must be running with Agent control switched on. See docs/AGENT_CONTROL.md.

mod client;
mod mcp;
mod tools;

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use serde_json::{Value, json};

use client::{Api, enc};

#[derive(Parser, Debug)]
#[command(
    name = "tunecraft",
    version,
    about = "Control the TuneCraft music player from a terminal, a script or an AI agent"
)]
struct Cli {
    /// Print the app's JSON reply instead of text
    #[arg(long, global = true)]
    json: bool,
    /// The app's data folder (where api.json lives)
    #[arg(long, global = true, env = "TUNECRAFT_DATA_DIR")]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// What is playing now
    Status,
    /// Play something (no arguments: resume)
    Play(PlayArgs),
    Pause,
    Resume,
    /// Pause if playing, resume if paused
    Toggle,
    Stop,
    Next,
    #[command(alias = "prev")]
    Previous,
    /// Seek: seconds (90), relative (+10 or -10) or minutes:seconds (1:30)
    Seek {
        #[arg(allow_hyphen_values = true)]
        to: String,
    },
    /// Volume from 0 to 100
    Volume {
        level: u32,
    },
    /// Turn shuffle on or off
    Shuffle {
        /// on or off
        state: String,
    },
    /// Repeat mode: off, all, or one
    Repeat {
        mode: String,
    },
    /// Show the queue, or add to / clear it
    Queue {
        #[command(subcommand)]
        cmd: Option<QueueCmd>,
    },
    /// ReplayGain: off, track, or album, with optional pre-amp in dB
    Replaygain {
        mode: String,
        /// Pre-amp in dB (kept when omitted)
        #[arg(long)]
        preamp: Option<f32>,
    },
    /// List files the last scan skipped or only partly read
    Problems {
        /// Keep only one reason (for example "DRM-protected")
        #[arg(long)]
        reason: Option<String>,
        #[arg(long, default_value_t = 200)]
        limit: u32,
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
    /// Search the library
    Search {
        query: Vec<String>,
        #[arg(long, default_value_t = 25)]
        limit: u32,
        /// Sort keys, comma separated, '-' for descending (genre,artist,-year)
        #[arg(long, allow_hyphen_values = true)]
        sort: Option<String>,
        /// Search albums instead of tracks
        #[arg(long)]
        albums: bool,
    },
    /// Show one track ("current" for the playing one)
    Info {
        track: String,
    },
    /// Rate a track: 0 to 5 in half steps, or "none"
    Rate {
        track: String,
        stars: String,
    },
    /// Mark a track as a favorite
    Fav {
        track: String,
        /// Remove the favorite mark
        #[arg(long)]
        off: bool,
    },
    /// Set custom field 1 to 4 (no value clears it)
    Custom {
        track: String,
        slot: u8,
        value: Vec<String>,
    },
    /// Playlists
    #[command(alias = "playlists")]
    Playlist {
        #[command(subcommand)]
        cmd: PlaylistCmd,
    },
    /// List audio outputs, or choose one
    Devices {
        #[command(subcommand)]
        cmd: Option<DeviceCmd>,
    },
    /// Look up album covers online (MusicBrainz and the Cover Art Archive)
    FetchArt {
        /// Album name (use with --artist)
        #[arg(long, requires = "artist")]
        album: Option<String>,
        /// Album artist (use with --album)
        #[arg(long, requires = "album")]
        artist: Option<String>,
        /// Start the background search for albums that have no cover
        #[arg(long, conflicts_with_all = ["album", "artist", "cancel"])]
        missing: bool,
        /// With --missing, also search again where an earlier search found nothing
        #[arg(long, requires = "missing")]
        retry: bool,
        /// Stop the background search after the album it is on
        #[arg(long, conflicts_with_all = ["album", "artist", "missing"])]
        cancel: bool,
    },
    /// Print playback changes as they happen (Ctrl+C to stop)
    Events,
    /// Run the MCP (Model Context Protocol) server on stdin/stdout
    Mcp,
    /// Library folders: list, add, remove, or scan
    Library {
        #[command(subcommand)]
        cmd: Option<LibraryCmd>,
    },
    /// Scan every online library folder (same as `library scan`)
    Scan {
        /// Also add this folder first (keeps the old single-folder habit)
        folder: Option<String>,
    },
    /// Preview or apply an Apple Music / iTunes Library.xml import
    ImportItunes {
        path: String,
        /// Apply after showing the preview (without this flag only the preview is printed)
        #[arg(long)]
        apply: bool,
    },
    /// Plan, apply or undo tag and cover-art edits (preview first; apply needs --confirm)
    Tags {
        #[command(subcommand)]
        cmd: TagsCmd,
    },
    /// Ingest, forensic audit, organize, quarantine and report export
    Ingest {
        #[command(subcommand)]
        cmd: IngestCmd,
    },
    /// Suno cloud library: connect, sync, list, download, hide
    Suno {
        #[command(subcommand)]
        cmd: SunoCmd,
    },
    /// LAN media server (DLNA / OpenSubsonic)
    MediaServer {
        #[command(subcommand)]
        cmd: MediaServerCmd,
    },
}

#[derive(Subcommand, Debug)]
enum MediaServerCmd {
    /// Running state, URL, adapters and recent clients
    Status,
    /// Turn the media server on
    Start,
    /// Turn the media server off
    Stop,
    /// Show or change configuration (JSON object)
    Config {
        /// Optional JSON patch, e.g. {"friendlyName":"Living Room"}
        patch: Option<String>,
    },
    /// List Subsonic users, or add/remove one
    Users {
        #[command(subcommand)]
        cmd: Option<MediaServerUsersCmd>,
    },
}

#[derive(Subcommand, Debug)]
enum MediaServerUsersCmd {
    /// Create or update a user. The password is stored locally and never logged.
    Set { username: String, password: String },
    /// Remove a user (at least one must remain)
    Remove { username: String },
}

#[derive(Subcommand, Debug)]
enum SunoCmd {
    /// Connection and sync status
    Status,
    /// Capabilities, including credit-spending actions that are coming soon
    Capabilities,
    /// Connect with an API key or suno.com token
    Connect {
        token: String,
        #[arg(long)]
        kind: Option<String>,
    },
    Disconnect,
    /// Import or refresh the Suno library
    Sync {
        #[arg(long)]
        liked: bool,
    },
    /// List stored Suno clips
    List {
        #[arg(long, default_value_t = 50)]
        limit: i64,
    },
    /// One clip's metadata
    Get {
        id: String,
    },
    /// Lyrics and alignment
    Lyrics {
        id: String,
    },
    /// Preview a download (does not write files)
    DownloadPlan {
        /// JSON: {"ids":["..."],"format":"mp3","folder":"..."}
        options: String,
    },
    /// Apply a download plan
    DownloadApply {
        plan_id: String,
        #[arg(long)]
        confirm: bool,
        #[arg(long)]
        confirm_credit: bool,
    },
    DownloadUndo {
        plan_id: String,
    },
    Hide {
        id: String,
    },
    Unhide {
        id: String,
    },
}

#[derive(Subcommand, Debug)]
enum IngestCmd {
    /// List ingest presets, options, and runtime capabilities
    Capabilities,
    /// Dry-run an ingest profile (JSON, @file.json, or -)
    Plan {
        /// Options JSON; omit for the zero-touch default
        options: Option<String>,
    },
    /// Start an ingest / audit job
    Run {
        /// Options JSON; omit for the zero-touch default
        options: Option<String>,
        /// Wait until the job finishes
        #[arg(long)]
        wait: bool,
    },
    /// Progress of the running or last ingest job
    Status,
    /// List exact and audio-identical duplicate groups
    Duplicates,
    /// Export scan problems or duplicates
    Export {
        /// problems or duplicates
        #[arg(long, default_value = "problems")]
        report: String,
        /// csv or json
        #[arg(long, default_value = "json")]
        format: String,
    },
    /// Plan, apply or undo organize / rename / copy / quarantine
    Organize {
        #[command(subcommand)]
        cmd: OrganizeCmd,
    },
    /// List or restore quarantined files
    Quarantine {
        #[command(subcommand)]
        cmd: QuarantineCmd,
    },
    /// Acoustic fingerprint, AcoustID lookup, review queue and write-back
    Fingerprint {
        #[command(subcommand)]
        cmd: FingerprintCmd,
    },
}

#[derive(Subcommand, Debug)]
enum FingerprintCmd {
    /// Compute fingerprints locally (no network)
    Run {
        /// Also look up AcoustID / MusicBrainz (needs a key; sends fingerprints, not audio)
        #[arg(long)]
        lookup: bool,
        /// Wait until the job finishes
        #[arg(long)]
        wait: bool,
    },
    /// Progress of the fingerprint job
    Status,
    /// Fingerprints, matches, mismatches, acoustic duplicates, review queue, art offers
    Results,
    /// Opt-in AcoustID + MusicBrainz lookup
    Lookup {
        #[arg(long)]
        wait: bool,
    },
    /// Stop the running fingerprint job
    Cancel,
    /// Review queue
    Review {
        #[command(subcommand)]
        cmd: FingerprintReviewCmd,
    },
    /// Preview a write-back from accepted review rows
    Plan {
        /// db or tags
        #[arg(long, default_value = "db")]
        target: String,
    },
    /// Apply a write-back plan
    Apply {
        plan_id: String,
        #[arg(long)]
        confirm: bool,
    },
    /// Undo an applied write-back
    Undo { plan_id: String },
    /// Cover Art Archive upgrade
    Art {
        #[command(subcommand)]
        cmd: FingerprintArtCmd,
    },
}

#[derive(Subcommand, Debug)]
enum FingerprintReviewCmd {
    /// List review rows
    List,
    /// Accept one id, or every pending row at or above --threshold
    Accept {
        id: Option<i64>,
        #[arg(long)]
        threshold: Option<f64>,
    },
    /// Reject one review row
    Reject { id: i64 },
}

#[derive(Subcommand, Debug)]
enum FingerprintArtCmd {
    /// Preview embedding a Cover Art Archive front cover
    Plan { path: String },
    /// Apply a previewed art upgrade
    Apply {
        plan_id: String,
        #[arg(long)]
        confirm: bool,
    },
}

#[derive(Subcommand, Debug)]
enum OrganizeCmd {
    /// Build a preview. Pass options as JSON, @file.json, or - for stdin
    Plan {
        /// Organize options JSON; omit for leave-in-place
        options: Option<String>,
    },
    /// List saved organize plans
    Plans {
        #[arg(long, default_value_t = 50)]
        limit: u32,
    },
    /// Show one saved plan
    Show { plan_id: String },
    /// Apply a previewed plan. Requires --confirm
    Apply {
        plan_id: String,
        /// Write the files (without this flag the command refuses)
        #[arg(long)]
        confirm: bool,
    },
    /// Undo an applied plan
    Undo { plan_id: String },
}

#[derive(Subcommand, Debug)]
enum QuarantineCmd {
    /// List files currently in quarantine
    List,
    /// Restore one quarantined file. Requires --confirm
    Restore {
        id: i64,
        #[arg(long)]
        confirm: bool,
    },
}

#[derive(Subcommand, Debug)]
enum TagsCmd {
    /// Build a preview. Pass the plan as JSON, @file.json, or - for stdin
    Plan {
        /// Plan JSON, @file.json, or - for stdin
        request: String,
    },
    /// Write a previously previewed plan. Requires --confirm
    Apply {
        plan_id: String,
        /// Write the files (without this flag the command refuses)
        #[arg(long)]
        confirm: bool,
    },
    /// Undo an applied batch (the latest applied batch if no id is given)
    Undo { batch_id: Option<String> },
    /// Recent applied and undone batches
    History {
        #[arg(long, default_value_t = 50)]
        limit: u32,
    },
}

#[derive(Subcommand, Debug)]
enum LibraryCmd {
    /// Add a music folder
    Add { folder: String },
    /// Stop using a music folder (tracks under it leave the index; history is kept)
    Remove { folder: String },
    /// Scan every online folder
    Scan,
}

#[derive(clap::Args, Debug, Default)]
struct PlayArgs {
    /// Library search text
    query: Vec<String>,
    #[arg(long)]
    id: Option<i64>,
    /// A playlist id or name
    #[arg(long)]
    playlist: Option<String>,
    /// An album name (use with --artist, the album artist)
    #[arg(long, requires = "artist")]
    album: Option<String>,
    #[arg(long, requires = "album")]
    artist: Option<String>,
    #[arg(long, allow_hyphen_values = true)]
    sort: Option<String>,
    #[arg(long)]
    limit: Option<u64>,
    /// Allow an HDMI/display output
    #[arg(long)]
    force: bool,
}

#[derive(Subcommand, Debug)]
enum QueueCmd {
    /// Add tracks (a search) to the end of the queue
    Add(PlayArgs),
    /// Insert tracks immediately after the current one
    Next(PlayArgs),
    /// Remove the track at this queue position (1-based)
    Remove {
        position: usize,
    },
    /// Move a track from one queue position to another (1-based)
    Move {
        from: usize,
        to: usize,
    },
    Clear,
}

#[derive(Subcommand, Debug)]
enum PlaylistCmd {
    List,
    /// Show a playlist's tracks
    Show {
        playlist: String,
    },
    /// Create a playlist; --smart takes the rules as JSON (or @file.json)
    Create {
        name: String,
        #[arg(long)]
        smart: Option<String>,
        /// Fill a manual playlist from a search
        #[arg(long)]
        query: Option<String>,
    },
    /// Add the tracks matching a search to a manual playlist
    Add {
        playlist: String,
        query: Vec<String>,
    },
    /// Replace a smart playlist's rules (JSON)
    Rules {
        playlist: String,
        json: String,
    },
    Rename {
        playlist: String,
        name: String,
    },
    Delete {
        playlist: String,
    },
    /// Import an M3U or M3U8 file as a new manual playlist
    Import {
        path: String,
    },
    /// List playlist folders
    Folders,
    /// Create a playlist folder
    FolderCreate {
        name: String,
        /// Parent folder id (omit for the root)
        #[arg(long)]
        parent: Option<i64>,
    },
    /// Rename a playlist folder
    FolderRename {
        id: i64,
        name: String,
    },
    /// Delete a playlist folder (playlists and subfolders move to its parent)
    FolderDelete {
        id: i64,
    },
    /// Move a folder under another folder, or to the root with --parent omitted and --root
    FolderMove {
        id: i64,
        #[arg(long)]
        parent: Option<i64>,
        /// Move the folder to the root
        #[arg(long)]
        root: bool,
    },
    /// Move a playlist into a folder, or to the root with --root
    Move {
        playlist: String,
        #[arg(long)]
        folder: Option<i64>,
        #[arg(long)]
        root: bool,
    },
}

#[derive(Subcommand, Debug)]
enum DeviceCmd {
    List,
    /// Choose an output by exact name ("default" for the system default)
    Select {
        name: String,
        /// Allow an HDMI/display output
        #[arg(long)]
        force: bool,
    },
}

type Human = Box<dyn Fn(&Value, &mut dyn Write) -> std::io::Result<()>>;

/// A JSON argument: the text itself, "@file.json" to read a file, or "-" for standard input.
/// (Quoting JSON on a Windows command line is awkward, so a file is often easier.)
fn json_arg(arg: &str, what: &str) -> Result<Value, String> {
    let raw = if let Some(path) = arg.strip_prefix('@') {
        std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?
    } else if arg == "-" {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut s).map_err(|e| e.to_string())?;
        s
    } else {
        arg.to_string()
    };
    serde_json::from_str(&raw).map_err(|e| format!("{what} is not valid JSON: {e}"))
}

fn text(parts: &[String]) -> String {
    parts.join(" ")
}

fn play_body(a: &PlayArgs, api: &dyn Api) -> Result<Value, String> {
    let mut b = serde_json::Map::new();
    if !a.query.is_empty() {
        b.insert("query".into(), json!(text(&a.query)));
    }
    if let Some(id) = a.id {
        b.insert("id".into(), json!(id));
    }
    if let Some(p) = &a.playlist {
        b.insert("playlist".into(), json!(playlist_id(api, p)?));
    }
    if let (Some(album), Some(artist)) = (&a.album, &a.artist) {
        b.insert(
            "album".into(),
            json!({ "albumArtist": artist, "album": album }),
        );
    }
    if let Some(s) = &a.sort {
        b.insert("sort".into(), json!(s));
    }
    if let Some(l) = a.limit {
        b.insert("limit".into(), json!(l));
    }
    if a.force {
        b.insert("force".into(), json!(true));
    }
    Ok(Value::Object(b))
}

fn ok(api: &dyn Api, method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
    let (status, v) = api.call(method, path, body.as_ref())?;
    if status >= 400 {
        return Err(v["error"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| format!("HTTP {status}")));
    }
    Ok(v)
}

/// A playlist given as an id or a name.
fn playlist_id(api: &dyn Api, which: &str) -> Result<i64, String> {
    if let Ok(id) = which.parse() {
        return Ok(id);
    }
    let list = ok(api, "GET", "/v1/playlists", None)?;
    let hits: Vec<&Value> = list["playlists"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| {
            p["name"]
                .as_str()
                .is_some_and(|n| n.eq_ignore_ascii_case(which))
        })
        .collect();
    match hits.as_slice() {
        [one] => one["id"].as_i64().ok_or_else(|| "bad playlist".into()),
        [] => Err(format!("no playlist named \"{which}\"")),
        _ => Err(format!(
            "more than one playlist is named \"{which}\"; use its id"
        )),
    }
}

fn mmss(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn stars(rating: &Value) -> String {
    match rating.as_i64() {
        Some(r) => format!("{}*", r as f64 / 20.0),
        None => "-".into(),
    }
}

fn track_line(t: &Value) -> String {
    let s = |k: &str| t[k].as_str().unwrap_or("?").to_string();
    format!(
        "{:>6}  {} - {}  [{}]  {}{}",
        t["id"],
        s("artist"),
        s("title"),
        s("album"),
        stars(&t["rating"]),
        if t["favorite"] == true { "  fav" } else { "" }
    )
}

fn print_status(v: &Value, out: &mut dyn Write) -> std::io::Result<()> {
    let state = v["state"].as_str().unwrap_or("?");
    if state == "stopped" {
        return writeln!(out, "Stopped.");
    }
    let t = &v["track"];
    let title = t["title"]
        .as_str()
        .or_else(|| v["path"].as_str())
        .unwrap_or("?");
    writeln!(
        out,
        "{}: {} - {} [{}]  {} / {}  vol {:.0}%",
        if state == "playing" {
            "Playing"
        } else {
            "Paused"
        },
        t["artist"].as_str().unwrap_or("?"),
        title,
        t["album"].as_str().unwrap_or("?"),
        mmss(v["positionSecs"].as_f64().unwrap_or(0.0)),
        mmss(v["durationSecs"].as_f64().unwrap_or(0.0)),
        v["volume"].as_f64().unwrap_or(1.0) * 100.0
    )?;
    writeln!(
        out,
        "id {}  rating {}{}  plays {}  queue {}/{}  output: {}  shuffle {}  repeat {}",
        t["id"],
        stars(&t["rating"]),
        if t["favorite"] == true { " fav" } else { "" },
        t["playCount"],
        v["index"].as_u64().map_or(0, |i| i + 1),
        v["queueLen"],
        v["device"].as_str().unwrap_or("?"),
        if v["shuffle"].as_bool().unwrap_or(false) {
            "on"
        } else {
            "off"
        },
        v["repeat"].as_str().unwrap_or("off")
    )?;
    if let Some(n) = v["audioNotice"].as_str() {
        writeln!(out, "note: {n}")?;
    }
    Ok(())
}

fn seek_body(to: &str) -> Result<Value, String> {
    let bad = || format!("cannot read \"{to}\" as a time; use 90, +10, -10 or 1:30");
    if let Some(d) = to
        .strip_prefix('+')
        .or_else(|| to.strip_prefix('-').filter(|r| !r.is_empty()))
    {
        let n: f64 = d.parse().map_err(|_| bad())?;
        return Ok(json!({ "delta": if to.starts_with('-') { -n } else { n } }));
    }
    let secs = match to.split_once(':') {
        Some((m, s)) => {
            m.parse::<f64>().map_err(|_| bad())? * 60.0 + s.parse::<f64>().map_err(|_| bad())?
        }
        None => to.parse().map_err(|_| bad())?,
    };
    Ok(json!({ "secs": secs }))
}

fn track_path(t: &str) -> String {
    enc(t)
}

/// Runs one command against the app and writes the result. Not used for "mcp" and "events".
fn run(cli: &Cli, api: &dyn Api, out: &mut dyn Write) -> Result<(), String> {
    let json_out = cli.json;
    let w = |e: std::io::Error| e.to_string();
    // Each arm produces the JSON reply; text mode then formats it.
    let (reply, human): (Value, Human) = match &cli.cmd {
        Cmd::Status => (ok(api, "GET", "/v1/status", None)?, Box::new(print_status)),
        Cmd::Play(a) => {
            let r = ok(api, "POST", "/v1/play", Some(play_body(a, api)?))?;
            (
                r,
                Box::new(|v, o| match v["first"].as_object() {
                    Some(_) => writeln!(
                        o,
                        "Playing {} track(s), starting with: {}",
                        v["queued"],
                        track_line(&v["first"]).trim()
                    ),
                    None => writeln!(o, "ok"),
                }),
            )
        }
        Cmd::Pause | Cmd::Resume | Cmd::Stop | Cmd::Next | Cmd::Previous => {
            let name = match &cli.cmd {
                Cmd::Pause => "pause",
                Cmd::Resume => "resume",
                Cmd::Stop => "stop",
                Cmd::Next => "next",
                _ => "previous",
            };
            (
                ok(api, "POST", &format!("/v1/{name}"), None)?,
                Box::new(|_, o| writeln!(o, "ok")),
            )
        }
        Cmd::Toggle => {
            let st = ok(api, "GET", "/v1/status", None)?;
            let name = if st["state"] == "playing" {
                "pause"
            } else {
                "resume"
            };
            (
                ok(api, "POST", &format!("/v1/{name}"), None)?,
                Box::new(move |_, o| writeln!(o, "{name}d")),
            )
        }
        Cmd::Seek { to } => (
            ok(api, "POST", "/v1/seek", Some(seek_body(to)?))?,
            Box::new(|_, o| writeln!(o, "ok")),
        ),
        Cmd::Shuffle { state } => {
            let on = match state.as_str() {
                "on" | "true" => true,
                "off" | "false" => false,
                _ => return Err("shuffle is on or off".into()),
            };
            (
                ok(api, "POST", "/v1/shuffle", Some(json!({ "on": on })))?,
                Box::new(|_, o| writeln!(o, "ok")),
            )
        }
        Cmd::Repeat { mode } => {
            let mode = mode.to_ascii_lowercase();
            if !matches!(mode.as_str(), "off" | "all" | "one") {
                return Err("repeat is off, all or one".into());
            }
            (
                ok(api, "POST", "/v1/repeat", Some(json!({ "mode": mode })))?,
                Box::new(|_, o| writeln!(o, "ok")),
            )
        }
        Cmd::Volume { level } => {
            if *level > 100 {
                return Err("volume is 0 to 100".into());
            }
            (
                ok(
                    api,
                    "POST",
                    "/v1/volume",
                    Some(json!({ "volume": *level as f64 / 100.0 })),
                )?,
                Box::new(|_, o| writeln!(o, "ok")),
            )
        }
        Cmd::Queue { cmd: None } => (
            ok(api, "GET", "/v1/queue", None)?,
            Box::new(|v, o| {
                writeln!(
                    o,
                    "Queue: {} track(s), current is #{}",
                    v["total"],
                    v["index"].as_u64().map_or(0, |i| i + 1)
                )?;
                for it in v["items"].as_array().into_iter().flatten() {
                    let t = &it["track"];
                    let line = if t.is_null() {
                        it["path"].as_str().unwrap_or("?").to_string()
                    } else {
                        track_line(t)
                    };
                    writeln!(o, "{:>5}. {line}", it["position"].as_u64().unwrap_or(0) + 1)?;
                }
                Ok(())
            }),
        ),
        Cmd::Queue {
            cmd: Some(QueueCmd::Add(a)),
        } => (
            ok(api, "POST", "/v1/queue", Some(play_body(a, api)?))?,
            Box::new(|v, o| writeln!(o, "queued {} track(s)", v["queued"])),
        ),
        Cmd::Queue {
            cmd: Some(QueueCmd::Clear),
        } => (
            ok(api, "DELETE", "/v1/queue", None)?,
            Box::new(|_, o| writeln!(o, "cleared")),
        ),
        Cmd::Queue {
            cmd: Some(QueueCmd::Next(a)),
        } => (
            ok(api, "POST", "/v1/queue/next", Some(play_body(a, api)?))?,
            Box::new(|v, o| writeln!(o, "playing next: {} track(s)", v["queued"])),
        ),
        Cmd::Queue {
            cmd: Some(QueueCmd::Remove { position }),
        } => {
            let position = *position;
            if position == 0 {
                return Err("queue positions start at 1".into());
            }
            (
                ok(api, "DELETE", &format!("/v1/queue/{}", position - 1), None)?,
                Box::new(|_, o| writeln!(o, "removed")),
            )
        }
        Cmd::Queue {
            cmd: Some(QueueCmd::Move { from, to }),
        } => {
            let (from, to) = (*from, *to);
            if from == 0 || to == 0 {
                return Err("queue positions start at 1".into());
            }
            (
                ok(
                    api,
                    "POST",
                    "/v1/queue/move",
                    Some(json!({ "from": from - 1, "to": to - 1 })),
                )?,
                Box::new(|_, o| writeln!(o, "moved")),
            )
        }
        Cmd::Replaygain { mode, preamp } => {
            if !["off", "track", "album"].contains(&mode.as_str()) {
                return Err("replaygain is off, track or album".into());
            }
            let mut body = json!({ "mode": mode });
            if let Some(p) = preamp {
                body["preamp"] = json!(p);
            }
            let mode = mode.clone();
            (
                ok(api, "POST", "/v1/replaygain", Some(body))?,
                Box::new(move |_, o| writeln!(o, "replaygain {mode}")),
            )
        }
        Cmd::Problems {
            reason,
            limit,
            offset,
        } => {
            let mut path = format!("/v1/problems?limit={limit}&offset={offset}");
            if let Some(r) = reason {
                path.push_str(&format!("&reason={}", enc(r)));
            }
            (
                ok(api, "GET", &path, None)?,
                Box::new(|v, o| {
                    writeln!(o, "{} problem file(s)", v["total"])?;
                    for p in v["problems"].as_array().into_iter().flatten() {
                        writeln!(
                            o,
                            "[{}] {}",
                            p["reason"].as_str().unwrap_or("?"),
                            p["path"].as_str().unwrap_or("?")
                        )?;
                        if let Some(d) = p["detail"].as_str().filter(|d| !d.is_empty()) {
                            writeln!(o, "    {d}")?;
                        }
                    }
                    Ok(())
                }),
            )
        }
        Cmd::Search {
            query,
            limit,
            sort,
            albums,
        } => {
            let mut path = format!(
                "/v1/{}?q={}&limit={limit}",
                if *albums { "albums" } else { "search" },
                enc(&text(query))
            );
            if let Some(s) = sort {
                path.push_str(&format!("&sort={}", enc(s)));
            }
            let albums = *albums;
            (
                ok(api, "GET", &path, None)?,
                Box::new(move |v, o| {
                    writeln!(o, "{} match(es)", v["total"])?;
                    if albums {
                        for a in v["albums"].as_array().into_iter().flatten() {
                            writeln!(
                                o,
                                "{} - {} ({}, {} tracks)",
                                a["albumArtist"].as_str().unwrap_or("?"),
                                a["album"].as_str().unwrap_or("?"),
                                a["year"],
                                a["tracks"]
                            )?;
                        }
                    } else {
                        for t in v["tracks"].as_array().into_iter().flatten() {
                            writeln!(o, "{}", track_line(t))?;
                        }
                    }
                    Ok(())
                }),
            )
        }
        Cmd::Info { track } => (
            ok(
                api,
                "GET",
                &format!("/v1/tracks/{}", track_path(track)),
                None,
            )?,
            Box::new(print_track),
        ),
        Cmd::Rate { track, stars: s } => {
            let value = if s.eq_ignore_ascii_case("none") {
                Value::Null
            } else {
                json!(
                    s.parse::<f64>()
                        .map_err(|_| "stars must be 0 to 5 (half steps) or none".to_string())?
                )
            };
            (
                ok(
                    api,
                    "POST",
                    &format!("/v1/tracks/{}/rating", track_path(track)),
                    Some(json!({ "stars": value })),
                )?,
                Box::new(|v, o| writeln!(o, "{}", track_line(v))),
            )
        }
        Cmd::Fav { track, off } => (
            ok(
                api,
                "POST",
                &format!("/v1/tracks/{}/favorite", track_path(track)),
                Some(json!({ "favorite": !off })),
            )?,
            Box::new(|v, o| writeln!(o, "{}", track_line(v))),
        ),
        Cmd::Custom { track, slot, value } => {
            let v = if value.is_empty() {
                Value::Null
            } else {
                json!(text(value))
            };
            (
                ok(
                    api,
                    "POST",
                    &format!("/v1/tracks/{}/custom/{slot}", track_path(track)),
                    Some(json!({ "value": v })),
                )?,
                Box::new(|v, o| print_track(v, o)),
            )
        }
        Cmd::Library { cmd } => return library_cmd(cli, cmd.as_ref(), api, out),
        Cmd::Scan { folder } => {
            let body = folder.as_ref().map(|f| json!({ "folder": f }));
            (
                ok(api, "POST", "/v1/library/scan", body)?,
                Box::new(|v, o| print_scan(v, o)),
            )
        }
        Cmd::ImportItunes { path, apply } => (
            ok(
                api,
                "POST",
                "/v1/library/itunes",
                Some(json!({ "path": path, "apply": apply })),
            )?,
            Box::new(|v, o| print_itunes(v, o)),
        ),
        Cmd::Playlist { cmd } => return playlist(cli, cmd, api, out),
        Cmd::Devices {
            cmd: None | Some(DeviceCmd::List),
        } => (
            ok(api, "GET", "/v1/devices", None)?,
            Box::new(|v, o| {
                for d in v["devices"].as_array().into_iter().flatten() {
                    let name = d["name"].as_str().unwrap_or("?");
                    writeln!(
                        o,
                        "{}{}{}{}",
                        name,
                        if d["isDefault"] == true {
                            "  (system default)"
                        } else {
                            ""
                        },
                        if d["isHdmi"] == true {
                            "  (HDMI/display: refused)"
                        } else {
                            ""
                        },
                        if v["active"].as_str() == Some(name) {
                            "  <- playing"
                        } else {
                            ""
                        }
                    )?;
                }
                Ok(())
            }),
        ),
        Cmd::Devices {
            cmd: Some(DeviceCmd::Select { name, force }),
        } => {
            let n = if name.eq_ignore_ascii_case("default") {
                Value::Null
            } else {
                json!(name)
            };
            (
                ok(
                    api,
                    "POST",
                    "/v1/devices/select",
                    Some(json!({ "name": n, "force": force })),
                )?,
                Box::new(|_, o| writeln!(o, "ok")),
            )
        }
        Cmd::FetchArt {
            album,
            artist,
            missing,
            retry,
            cancel,
        } => {
            let (reply, human): (Value, Human) = if *cancel {
                (
                    ok(api, "POST", "/v1/art/cancel", None)?,
                    Box::new(|_, o| {
                        writeln!(o, "The cover search will stop after the album it is on.")
                    }),
                )
            } else if *missing {
                (
                    ok(
                        api,
                        "POST",
                        "/v1/art/fetch",
                        Some(json!({ "missing": true, "retryNone": *retry })),
                    )?,
                    Box::new(|_, o| {
                        writeln!(
                            o,
                            "Started looking up albums that have no cover. Run \"tunecraft fetch-art\" to see progress."
                        )
                    }),
                )
            } else if let (Some(album), Some(artist)) = (album, artist) {
                (
                    ok(
                        api,
                        "POST",
                        "/v1/art/fetch",
                        Some(json!({ "album": album, "albumArtist": artist })),
                    )?,
                    Box::new(print_fetch),
                )
            } else {
                (ok(api, "GET", "/v1/art", None)?, Box::new(print_art_status))
            };
            if json_out {
                return writeln!(out, "{reply}").map_err(w);
            }
            return human(&reply, out).map_err(w);
        }
        Cmd::Tags { cmd } => {
            let (reply, human): (Value, Human) = match cmd {
                TagsCmd::Plan { request } => (
                    ok(
                        api,
                        "POST",
                        "/v1/tags/plan",
                        Some(json_arg(request, "plan")?),
                    )?,
                    Box::new(print_tag_plan),
                ),
                TagsCmd::Apply { plan_id, confirm } => {
                    if !confirm {
                        return Err("refusing to write tags without --confirm (preview with tags plan first)".into());
                    }
                    (
                        ok(
                            api,
                            "POST",
                            "/v1/tags/apply",
                            Some(json!({ "planId": plan_id, "confirm": true })),
                        )?,
                        Box::new(|v, o| {
                            writeln!(
                                o,
                                "{} (batch {})",
                                v["summary"].as_str().unwrap_or("ok"),
                                v["batchId"].as_str().unwrap_or("-")
                            )
                        }),
                    )
                }
                TagsCmd::Undo { batch_id } => (
                    ok(
                        api,
                        "POST",
                        "/v1/tags/undo",
                        Some(json!({ "batchId": batch_id })),
                    )?,
                    Box::new(|v, o| {
                        writeln!(
                            o,
                            "Restored {} track(s) from batch {}",
                            v["restored"],
                            v["batchId"].as_str().unwrap_or("?")
                        )
                    }),
                ),
                TagsCmd::History { limit } => (
                    ok(api, "GET", &format!("/v1/tags/history?limit={limit}"), None)?,
                    Box::new(|v, o| {
                        for b in v["batches"].as_array().into_iter().flatten() {
                            writeln!(
                                o,
                                "{}  {}  {}  {}",
                                b["id"].as_str().unwrap_or("?"),
                                b["status"].as_str().unwrap_or("?"),
                                b["trackCount"],
                                b["summary"].as_str().unwrap_or("")
                            )?;
                        }
                        Ok(())
                    }),
                ),
            };
            if json_out {
                return writeln!(out, "{reply}").map_err(w);
            }
            return human(&reply, out).map_err(w);
        }
        Cmd::Ingest { cmd } => return ingest_cmd(cli, cmd, api, out),
        Cmd::Suno { cmd } => return suno_cmd(cli, cmd, api, out),
        Cmd::MediaServer { cmd } => return media_server_cmd(cli, cmd, api, out),
        Cmd::Events | Cmd::Mcp => return Err("handled elsewhere".into()),
    };
    if json_out {
        writeln!(out, "{reply}").map_err(w)
    } else {
        human(&reply, out).map_err(w)
    }
}

fn suno_cmd(cli: &Cli, cmd: &SunoCmd, api: &dyn Api, out: &mut dyn Write) -> Result<(), String> {
    let reply = match cmd {
        SunoCmd::Status => ok(api, "GET", "/v1/suno/status", None)?,
        SunoCmd::Capabilities => ok(api, "GET", "/v1/suno/capabilities", None)?,
        SunoCmd::Connect { token, kind } => ok(
            api,
            "POST",
            "/v1/suno/connect",
            Some(json!({ "token": token, "kind": kind })),
        )?,
        SunoCmd::Disconnect => ok(api, "POST", "/v1/suno/disconnect", Some(json!({})))?,
        SunoCmd::Sync { liked } => ok(
            api,
            "POST",
            "/v1/suno/sync",
            Some(json!({ "includeLiked": liked })),
        )?,
        SunoCmd::List { limit } => ok(api, "GET", &format!("/v1/suno/clips?limit={limit}"), None)?,
        SunoCmd::Get { id } => ok(api, "GET", &format!("/v1/suno/clips/{}", enc(id)), None)?,
        SunoCmd::Lyrics { id } => ok(
            api,
            "GET",
            &format!("/v1/suno/clips/{}/lyrics", enc(id)),
            None,
        )?,
        SunoCmd::DownloadPlan { options } => ok(
            api,
            "POST",
            "/v1/suno/download/plan",
            Some(json_arg(options, "download plan")?),
        )?,
        SunoCmd::DownloadApply {
            plan_id,
            confirm,
            confirm_credit,
        } => {
            if !confirm {
                return Err("refusing to download without --confirm (preview with suno download-plan first)".into());
            }
            ok(
                api,
                "POST",
                "/v1/suno/download/apply",
                Some(
                    json!({ "planId": plan_id, "confirm": true, "confirmCredit": confirm_credit }),
                ),
            )?
        }
        SunoCmd::DownloadUndo { plan_id } => ok(
            api,
            "POST",
            "/v1/suno/download/undo",
            Some(json!({ "planId": plan_id })),
        )?,
        SunoCmd::Hide { id } => ok(api, "POST", "/v1/suno/hide", Some(json!({ "id": id })))?,
        SunoCmd::Unhide { id } => ok(api, "POST", "/v1/suno/unhide", Some(json!({ "id": id })))?,
    };
    if cli.json {
        writeln!(out, "{reply}").map_err(|e| e.to_string())
    } else {
        writeln!(out, "{reply}").map_err(|e| e.to_string())
    }
}

fn media_server_cmd(
    cli: &Cli,
    cmd: &MediaServerCmd,
    api: &dyn Api,
    out: &mut dyn Write,
) -> Result<(), String> {
    let reply = match cmd {
        MediaServerCmd::Status => ok(api, "GET", "/v1/media-server/status", None)?,
        MediaServerCmd::Start => ok(api, "POST", "/v1/media-server/start", Some(json!({})))?,
        MediaServerCmd::Stop => ok(api, "POST", "/v1/media-server/stop", Some(json!({})))?,
        MediaServerCmd::Config { patch } => {
            if let Some(p) = patch {
                ok(
                    api,
                    "POST",
                    "/v1/media-server/config",
                    Some(json_arg(p, "media server config")?),
                )?
            } else {
                ok(api, "GET", "/v1/media-server/config", None)?
            }
        }
        MediaServerCmd::Users { cmd } => match cmd {
            None => ok(api, "GET", "/v1/media-server/users", None)?,
            Some(MediaServerUsersCmd::Set { username, password }) => ok(
                api,
                "POST",
                "/v1/media-server/users",
                Some(json!({ "username": username, "password": password })),
            )?,
            Some(MediaServerUsersCmd::Remove { username }) => ok(
                api,
                "DELETE",
                &format!("/v1/media-server/users/{}", enc(username)),
                None,
            )?,
        },
    };
    if cli.json {
        writeln!(out, "{reply}").map_err(|e| e.to_string())
    } else {
        writeln!(out, "{reply}").map_err(|e| e.to_string())
    }
}

fn ingest_options(raw: Option<&String>) -> Result<Value, String> {
    match raw {
        Some(s) => json_arg(s, "ingest options"),
        None => Ok(json!({})),
    }
}

fn ingest_cmd(
    cli: &Cli,
    cmd: &IngestCmd,
    api: &dyn Api,
    out: &mut dyn Write,
) -> Result<(), String> {
    let w = |e: std::io::Error| e.to_string();
    let reply = match cmd {
        IngestCmd::Capabilities => ok(api, "GET", "/v1/ingest/capabilities", None)?,
        IngestCmd::Plan { options } => ok(
            api,
            "POST",
            "/v1/ingest/plan",
            Some(ingest_options(options.as_ref())?),
        )?,
        IngestCmd::Run { options, wait } => {
            let started = ok(
                api,
                "POST",
                "/v1/ingest/run",
                Some(ingest_options(options.as_ref())?),
            )?;
            if *wait {
                loop {
                    let st = ok(api, "GET", "/v1/ingest/status", None)?;
                    if st["running"] != true && st["phase"] != "starting" {
                        if cli.json {
                            return writeln!(out, "{st}").map_err(w);
                        }
                        if let Some(err) = st["error"].as_str() {
                            return Err(err.to_string());
                        }
                        writeln!(
                            out,
                            "ingest {}: {} file(s), {} problem(s)",
                            st["phase"].as_str().unwrap_or("done"),
                            st["summary"]["filesFound"],
                            st["summary"]["problems"]
                        )
                        .map_err(w)?;
                        return Ok(());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
            }
            started
        }
        IngestCmd::Status => ok(api, "GET", "/v1/ingest/status", None)?,
        IngestCmd::Duplicates => ok(api, "GET", "/v1/ingest/duplicates", None)?,
        IngestCmd::Export { report, format } => ok(
            api,
            "GET",
            &format!(
                "/v1/ingest/export?report={}&format={}",
                enc(report),
                enc(format)
            ),
            None,
        )?,
        IngestCmd::Organize { cmd } => return organize_cmd(cli, cmd, api, out),
        IngestCmd::Quarantine { cmd } => return quarantine_cmd(cli, cmd, api, out),
        IngestCmd::Fingerprint { cmd } => return fingerprint_cmd(cli, cmd, api, out),
    };
    if cli.json {
        return writeln!(out, "{reply}").map_err(w);
    }
    match cmd {
        IngestCmd::Export { .. } => {
            write!(out, "{}", reply["text"].as_str().unwrap_or("")).map_err(w)?;
        }
        IngestCmd::Capabilities => {
            writeln!(
                out,
                "Zero-touch ingest (touches disk: {}). Presets:",
                reply["touches_disk"]
            )
            .map_err(w)?;
            for p in reply["presets"].as_array().into_iter().flatten() {
                writeln!(
                    out,
                    "  {}  {}{}",
                    p["id"].as_str().unwrap_or("?"),
                    p["label"].as_str().unwrap_or(""),
                    if p["implemented"] == false {
                        "  (coming soon)"
                    } else {
                        ""
                    }
                )
                .map_err(w)?;
            }
        }
        _ => {
            writeln!(out, "{reply}").map_err(w)?;
        }
    }
    Ok(())
}

fn fingerprint_cmd(
    cli: &Cli,
    cmd: &FingerprintCmd,
    api: &dyn Api,
    out: &mut dyn Write,
) -> Result<(), String> {
    let w = |e: std::io::Error| e.to_string();
    let wait_done = |api: &dyn Api| -> Result<Value, String> {
        loop {
            let st = ok(api, "GET", "/v1/ingest/fingerprint/status", None)?;
            if st["running"] != true {
                return Ok(st);
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    };
    let reply = match cmd {
        FingerprintCmd::Run { lookup, wait } => {
            let started = ok(
                api,
                "POST",
                "/v1/ingest/fingerprint/run",
                Some(json!({ "lookup": lookup })),
            )?;
            if *wait { wait_done(api)? } else { started }
        }
        FingerprintCmd::Status => ok(api, "GET", "/v1/ingest/fingerprint/status", None)?,
        FingerprintCmd::Results => ok(api, "GET", "/v1/ingest/fingerprint/results", None)?,
        FingerprintCmd::Lookup { wait } => {
            let started = ok(
                api,
                "POST",
                "/v1/ingest/fingerprint/lookup",
                Some(json!({ "lookup": true })),
            )?;
            if *wait { wait_done(api)? } else { started }
        }
        FingerprintCmd::Cancel => ok(
            api,
            "POST",
            "/v1/ingest/fingerprint/cancel",
            Some(json!({})),
        )?,
        FingerprintCmd::Review { cmd } => match cmd {
            FingerprintReviewCmd::List => ok(api, "GET", "/v1/ingest/fingerprint/review", None)?,
            FingerprintReviewCmd::Accept { id, threshold } => {
                let body = if let Some(th) = threshold {
                    json!({ "threshold": th })
                } else if let Some(id) = id {
                    json!({ "id": id })
                } else {
                    return Err("give a review id or --threshold".into());
                };
                ok(
                    api,
                    "POST",
                    "/v1/ingest/fingerprint/review/accept",
                    Some(body),
                )?
            }
            FingerprintReviewCmd::Reject { id } => ok(
                api,
                "POST",
                "/v1/ingest/fingerprint/review/reject",
                Some(json!({ "id": id })),
            )?,
        },
        FingerprintCmd::Plan { target } => ok(
            api,
            "POST",
            "/v1/ingest/fingerprint/plan",
            Some(json!({ "target": target })),
        )?,
        FingerprintCmd::Apply { plan_id, confirm } => {
            if !confirm {
                return Err("apply needs --confirm".into());
            }
            ok(
                api,
                "POST",
                "/v1/ingest/fingerprint/apply",
                Some(json!({ "planId": plan_id, "confirm": true })),
            )?
        }
        FingerprintCmd::Undo { plan_id } => ok(
            api,
            "POST",
            "/v1/ingest/fingerprint/undo",
            Some(json!({ "planId": plan_id })),
        )?,
        FingerprintCmd::Art { cmd } => match cmd {
            FingerprintArtCmd::Plan { path } => ok(
                api,
                "POST",
                "/v1/ingest/fingerprint/art-upgrade/plan",
                Some(json!({ "path": path })),
            )?,
            FingerprintArtCmd::Apply { plan_id, confirm } => {
                if !confirm {
                    return Err("apply needs --confirm".into());
                }
                ok(
                    api,
                    "POST",
                    "/v1/ingest/fingerprint/art-upgrade/apply",
                    Some(json!({ "planId": plan_id, "confirm": true })),
                )?
            }
        },
    };
    let _ = cli.json;
    writeln!(out, "{reply}").map_err(w)?;
    Ok(())
}

fn organize_cmd(
    cli: &Cli,
    cmd: &OrganizeCmd,
    api: &dyn Api,
    out: &mut dyn Write,
) -> Result<(), String> {
    let w = |e: std::io::Error| e.to_string();
    let reply = match cmd {
        OrganizeCmd::Plan { options } => ok(
            api,
            "POST",
            "/v1/ingest/organize/plan",
            Some(ingest_options(options.as_ref())?),
        )?,
        OrganizeCmd::Plans { limit } => ok(
            api,
            "GET",
            &format!("/v1/ingest/organize/plans?limit={limit}"),
            None,
        )?,
        OrganizeCmd::Show { plan_id } => ok(
            api,
            "GET",
            &format!("/v1/ingest/organize/plans/{}", enc(plan_id)),
            None,
        )?,
        OrganizeCmd::Apply { plan_id, confirm } => {
            if !confirm {
                return Err(
                    "refusing to organize files without --confirm (preview with ingest organize plan first)"
                        .into(),
                );
            }
            ok(
                api,
                "POST",
                &format!("/v1/ingest/organize/plans/{}/apply", enc(plan_id)),
                Some(json!({ "confirm": true })),
            )?
        }
        OrganizeCmd::Undo { plan_id } => ok(
            api,
            "POST",
            &format!("/v1/ingest/organize/plans/{}/undo", enc(plan_id)),
            Some(json!({})),
        )?,
    };
    if cli.json {
        return writeln!(out, "{reply}").map_err(w);
    }
    match cmd {
        OrganizeCmd::Plan { .. } => {
            writeln!(
                out,
                "Plan {}: {} move, {} rename, {} copy, {} quarantine, {} skip. Nothing has been written.",
                reply["id"].as_str().unwrap_or("?"),
                reply["counts"]["moveCount"],
                reply["counts"]["rename"],
                reply["counts"]["copy"],
                reply["counts"]["quarantine"],
                reply["counts"]["skip"]
            )
            .map_err(w)?;
            writeln!(
                out,
                "Apply with: tunecraft ingest organize apply {} --confirm",
                reply["id"].as_str().unwrap_or("PLAN_ID")
            )
            .map_err(w)?;
        }
        _ => {
            writeln!(out, "{reply}").map_err(w)?;
        }
    }
    Ok(())
}

fn quarantine_cmd(
    _cli: &Cli,
    cmd: &QuarantineCmd,
    api: &dyn Api,
    out: &mut dyn Write,
) -> Result<(), String> {
    let w = |e: std::io::Error| e.to_string();
    let reply = match cmd {
        QuarantineCmd::List => ok(api, "GET", "/v1/ingest/quarantine", None)?,
        QuarantineCmd::Restore { id, confirm } => {
            if !confirm {
                return Err("refusing to restore a quarantined file without --confirm".into());
            }
            ok(
                api,
                "POST",
                &format!("/v1/ingest/quarantine/{id}/restore"),
                Some(json!({ "confirm": true })),
            )?
        }
    };
    writeln!(out, "{reply}").map_err(w)
}

fn print_tag_plan(v: &Value, o: &mut dyn Write) -> std::io::Result<()> {
    writeln!(
        o,
        "Plan {}: {} writable, {} skipped. Nothing has been written.",
        v["id"].as_str().unwrap_or("?"),
        v["writable"],
        v["skipped"]
    )?;
    for t in v["tracks"].as_array().into_iter().flatten() {
        writeln!(
            o,
            "  {}  {}  {}",
            t["action"].as_str().unwrap_or("?"),
            t["path"].as_str().unwrap_or("?"),
            t["skipReason"].as_str().unwrap_or("")
        )?;
        if t["action"] == "write" {
            writeln!(
                o,
                "    title {:?} -> {:?}  artist {:?} -> {:?}",
                t["before"]["title"],
                t["after"]["title"],
                t["before"]["artist"],
                t["after"]["artist"]
            )?;
        }
    }
    writeln!(
        o,
        "Apply with: tunecraft tags apply {} --confirm",
        v["id"].as_str().unwrap_or("PLAN_ID")
    )?;
    Ok(())
}

fn print_fetch(v: &Value, o: &mut dyn Write) -> std::io::Result<()> {
    let outcome = v["outcome"].as_str().unwrap_or("?");
    let what = match outcome {
        "applied" => "Cover saved",
        "review" => "Cover saved for review",
        "none" => "No cover found",
        _ => outcome,
    };
    write!(
        o,
        "{what}: {} — {}",
        v["albumArtist"].as_str().unwrap_or("?"),
        v["album"].as_str().unwrap_or("?")
    )?;
    if let Some(c) = v["confidence"].as_f64() {
        write!(o, " ({:.0}% match)", c * 100.0)?;
    }
    writeln!(o)?;
    if v["hasLocal"] == true {
        writeln!(
            o,
            "This album already has art in its files or folder, which is still what is shown."
        )?;
    }
    Ok(())
}

fn print_art_status(v: &Value, o: &mut dyn Write) -> std::io::Result<()> {
    writeln!(
        o,
        "Online covers: {}",
        if v["enabled"] == true { "on" } else { "off" }
    )?;
    writeln!(
        o,
        "Job: {} ({} / {})",
        v["phase"].as_str().unwrap_or("idle"),
        v["done"].as_u64().unwrap_or(0),
        v["total"].as_u64().unwrap_or(0)
    )?;
    if let Some(cur) = v["current"].as_str() {
        writeln!(o, "Looking up: {cur}")?;
    }
    if let Some(msg) = v["message"].as_str() {
        writeln!(o, "{msg}")?;
    }
    writeln!(
        o,
        "Saved: {} covers, {} waiting for review, {} not found",
        v["totalApplied"].as_i64().unwrap_or(0),
        v["totalReview"].as_i64().unwrap_or(0),
        v["totalNone"].as_i64().unwrap_or(0)
    )
}

fn print_track(t: &Value, o: &mut dyn Write) -> std::io::Result<()> {
    writeln!(o, "{}", track_line(t))?;
    writeln!(
        o,
        "  genre {}  year {}  bpm {}  plays {}  skips {}  file {}",
        t["genre"].as_str().unwrap_or("-"),
        t["year"],
        t["bpm"],
        t["playCount"],
        t["skipCount"],
        t["path"].as_str().unwrap_or("?")
    )?;
    for n in 1..=4 {
        if let Some(c) = t[format!("custom{n}")].as_str() {
            writeln!(o, "  custom{n}: {c}")?;
        }
    }
    Ok(())
}

fn playlist(
    cli: &Cli,
    cmd: &PlaylistCmd,
    api: &dyn Api,
    out: &mut dyn Write,
) -> Result<(), String> {
    let w = |e: std::io::Error| e.to_string();
    let reply = match cmd {
        PlaylistCmd::List => ok(api, "GET", "/v1/playlists", None)?,
        PlaylistCmd::Show { playlist } => ok(
            api,
            "GET",
            &format!(
                "/v1/playlists/{}/tracks?limit=200",
                playlist_id(api, playlist)?
            ),
            None,
        )?,
        PlaylistCmd::Create { name, smart, query } => {
            let mut b = json!({ "name": name });
            if let Some(r) = smart {
                b["rules"] = json_arg(r, "--smart")?;
            }
            if let Some(q) = query {
                b["query"] = json!(q);
            }
            ok(api, "POST", "/v1/playlists", Some(b))?
        }
        PlaylistCmd::Add { playlist, query } => ok(
            api,
            "POST",
            &format!("/v1/playlists/{}/tracks", playlist_id(api, playlist)?),
            Some(json!({ "query": text(query) })),
        )?,
        PlaylistCmd::Rules { playlist, json: r } => {
            let rules = json_arg(r, "rules")?;
            ok(
                api,
                "PATCH",
                &format!("/v1/playlists/{}", playlist_id(api, playlist)?),
                Some(json!({ "rules": rules })),
            )?
        }
        PlaylistCmd::Rename { playlist, name } => ok(
            api,
            "PATCH",
            &format!("/v1/playlists/{}", playlist_id(api, playlist)?),
            Some(json!({ "name": name })),
        )?,
        PlaylistCmd::Delete { playlist } => ok(
            api,
            "DELETE",
            &format!("/v1/playlists/{}", playlist_id(api, playlist)?),
            None,
        )?,
        PlaylistCmd::Import { path } => ok(
            api,
            "POST",
            "/v1/playlists/import",
            Some(json!({ "path": path })),
        )?,
        PlaylistCmd::Folders => ok(api, "GET", "/v1/playlist-folders", None)?,
        PlaylistCmd::FolderCreate { name, parent } => {
            let mut b = json!({ "name": name });
            if let Some(p) = parent {
                b["parentId"] = json!(p);
            }
            ok(api, "POST", "/v1/playlist-folders", Some(b))?
        }
        PlaylistCmd::FolderRename { id, name } => ok(
            api,
            "PATCH",
            &format!("/v1/playlist-folders/{id}"),
            Some(json!({ "name": name })),
        )?,
        PlaylistCmd::FolderDelete { id } => {
            ok(api, "DELETE", &format!("/v1/playlist-folders/{id}"), None)?
        }
        PlaylistCmd::FolderMove { id, parent, root } => {
            let parent_id = if *root { Value::Null } else { json!(parent) };
            if !*root && parent.is_none() {
                return Err("give --parent <id> or --root".into());
            }
            ok(
                api,
                "PATCH",
                &format!("/v1/playlist-folders/{id}"),
                Some(json!({ "parentId": parent_id })),
            )?
        }
        PlaylistCmd::Move {
            playlist,
            folder,
            root,
        } => {
            if !*root && folder.is_none() {
                return Err("give --folder <id> or --root".into());
            }
            let folder_id = if *root { Value::Null } else { json!(folder) };
            ok(
                api,
                "PATCH",
                &format!("/v1/playlists/{}", playlist_id(api, playlist)?),
                Some(json!({ "folderId": folder_id })),
            )?
        }
    };
    if cli.json {
        return writeln!(out, "{reply}").map_err(w);
    }
    match cmd {
        PlaylistCmd::List => {
            for p in reply["playlists"].as_array().into_iter().flatten() {
                writeln!(
                    out,
                    "{:>4}  {}{}  ({} tracks){}",
                    p["id"],
                    p["name"].as_str().unwrap_or("?"),
                    if p["smart"] == true { "  [smart]" } else { "" },
                    p["tracks"],
                    p["folderId"]
                        .as_i64()
                        .map(|id| format!("  [folder {id}]"))
                        .unwrap_or_default()
                )
                .map_err(w)?;
            }
        }
        PlaylistCmd::Folders => {
            for f in reply["folders"].as_array().into_iter().flatten() {
                writeln!(
                    out,
                    "{:>4}  {}{}",
                    f["id"],
                    f["name"].as_str().unwrap_or("?"),
                    f["parentId"]
                        .as_i64()
                        .map(|id| format!("  (in {id})"))
                        .unwrap_or_default()
                )
                .map_err(w)?;
            }
        }
        PlaylistCmd::FolderCreate { .. } => {
            writeln!(out, "created folder {}", reply["id"]).map_err(w)?
        }
        PlaylistCmd::Show { .. } => {
            writeln!(out, "{} track(s)", reply["total"]).map_err(w)?;
            for t in reply["tracks"].as_array().into_iter().flatten() {
                writeln!(out, "{}", track_line(t)).map_err(w)?;
            }
        }
        PlaylistCmd::Create { .. } => {
            writeln!(out, "created playlist {}", reply["id"]).map_err(w)?
        }
        PlaylistCmd::Add { .. } => writeln!(out, "added {} track(s)", reply["added"]).map_err(w)?,
        PlaylistCmd::Import { .. } => {
            writeln!(
                out,
                "imported playlist {}: {} matched, {} unmatched",
                reply["playlistId"], reply["matched"], reply["unmatched"]
            )
            .map_err(w)?;
        }
        _ => writeln!(out, "ok").map_err(w)?,
    }
    Ok(())
}

fn library_cmd(
    cli: &Cli,
    cmd: Option<&LibraryCmd>,
    api: &dyn Api,
    out: &mut dyn Write,
) -> Result<(), String> {
    let w = |e: std::io::Error| e.to_string();
    let reply = match cmd {
        None => ok(api, "GET", "/v1/library", None)?,
        Some(LibraryCmd::Add { folder }) => ok(
            api,
            "POST",
            "/v1/library/folders",
            Some(json!({ "path": folder })),
        )?,
        Some(LibraryCmd::Remove { folder }) => ok(
            api,
            "DELETE",
            "/v1/library/folders",
            Some(json!({ "path": folder })),
        )?,
        Some(LibraryCmd::Scan) => ok(api, "POST", "/v1/library/scan", None)?,
    };
    if cli.json {
        return writeln!(out, "{reply}").map_err(w);
    }
    match cmd {
        Some(LibraryCmd::Scan) => print_scan(&reply, out).map_err(w),
        _ => {
            for f in reply["folders"].as_array().into_iter().flatten() {
                writeln!(
                    out,
                    "{}{}",
                    f["path"].as_str().unwrap_or("?"),
                    if f["online"] == false {
                        "  (offline)"
                    } else {
                        ""
                    }
                )
                .map_err(w)?;
            }
            Ok(())
        }
    }
}

fn print_scan(v: &Value, o: &mut dyn Write) -> std::io::Result<()> {
    writeln!(
        o,
        "{} files: {} added, {} updated, {} removed, {} skipped, {} offline folder(s)",
        v["filesFound"], v["added"], v["updated"], v["removed"], v["failed"], v["skippedOffline"]
    )
}

fn print_itunes(v: &Value, o: &mut dyn Write) -> std::io::Result<()> {
    writeln!(
        o,
        "{}: {} matched, {} unmatched, {} ratings, {} playlists{}",
        if v["applied"] == true {
            "applied"
        } else {
            "preview"
        },
        v["matched"],
        v["unmatched"],
        v["ratings"],
        v["playlists"].as_array().map(|a| a.len()).unwrap_or(0),
        if v["applied"] == true {
            ""
        } else {
            " (run again with --apply to write)"
        }
    )
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let dir = cli
        .data_dir
        .clone()
        .unwrap_or_else(client::default_data_dir);
    let conn = match client::locate(&dir) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("tunecraft: {e}");
            return ExitCode::from(2);
        }
    };
    let result = match &cli.cmd {
        Cmd::Mcp => mcp::serve(&conn, std::io::stdin().lock(), std::io::stdout().lock())
            .map_err(|e| e.to_string()),
        Cmd::Events => conn.events(|data| {
            println!("{data}");
            std::io::stdout().flush().is_ok()
        }),
        _ => run(&cli, &conn, &mut std::io::stdout().lock()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("tunecraft: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    struct Fake(RefCell<Vec<String>>);
    impl Api for Fake {
        fn call(
            &self,
            method: &str,
            path: &str,
            body: Option<&Value>,
        ) -> Result<(u16, Value), String> {
            self.0.borrow_mut().push(format!(
                "{method} {path} {}",
                body.map(Value::to_string).unwrap_or_default()
            ));
            Ok((
                200,
                match path {
                    "/v1/playlists" if method == "GET" => {
                        json!({"playlists": [{"id": 4, "name": "Chill", "smart": false, "tracks": 2}]})
                    }
                    _ => {
                        json!({"ok": true, "queued": 3, "first": {"id": 1, "title": "T", "artist": "A", "album": "B", "rating": 90}})
                    }
                },
            ))
        }
    }

    fn run_args(args: &[&str]) -> (Vec<String>, String) {
        let cli =
            Cli::try_parse_from(std::iter::once("tunecraft").chain(args.iter().copied())).unwrap();
        let fake = Fake(RefCell::new(vec![]));
        let mut out = Vec::new();
        run(&cli, &fake, &mut out).unwrap();
        (fake.0.into_inner(), String::from_utf8(out).unwrap())
    }

    #[test]
    fn parses_and_maps_commands() {
        let (calls, out) = run_args(&["play", "dark", "side"]);
        assert_eq!(calls, vec![r#"POST /v1/play {"query":"dark side"}"#]);
        assert!(out.contains("Playing 3 track(s)"), "{out}");
        assert_eq!(
            run_args(&["rate", "current", "4.5"]).0,
            vec![r#"POST /v1/tracks/current/rating {"stars":4.5}"#]
        );
        assert_eq!(
            run_args(&["rate", "7", "none"]).0,
            vec![r#"POST /v1/tracks/7/rating {"stars":null}"#]
        );
        assert_eq!(
            run_args(&["fav", "current", "--off"]).0,
            vec![r#"POST /v1/tracks/current/favorite {"favorite":false}"#]
        );
        assert_eq!(
            run_args(&["volume", "50"]).0,
            vec![r#"POST /v1/volume {"volume":0.5}"#]
        );
        assert_eq!(
            run_args(&["shuffle", "on"]).0,
            vec![r#"POST /v1/shuffle {"on":true}"#]
        );
        assert_eq!(
            run_args(&["repeat", "all"]).0,
            vec![r#"POST /v1/repeat {"mode":"all"}"#]
        );
        assert_eq!(
            run_args(&["seek", "1:30"]).0,
            vec![r#"POST /v1/seek {"secs":90.0}"#]
        );
        assert_eq!(
            run_args(&["seek", "-10"]).0,
            vec![r#"POST /v1/seek {"delta":-10.0}"#]
        );
        assert_eq!(
            run_args(&[
                "search", "miles", "davis", "--sort", "-year", "--limit", "5"
            ])
            .0,
            vec!["GET /v1/search?q=miles%20davis&limit=5&sort=-year "]
        );
        assert_eq!(run_args(&["library"]).0, vec!["GET /v1/library "]);
        assert_eq!(
            run_args(&["scan", "/music"]).0,
            vec![r#"POST /v1/library/scan {"folder":"/music"}"#]
        );
        assert_eq!(
            run_args(&["playlist", "import", "mix.m3u8"]).0,
            vec![r#"POST /v1/playlists/import {"path":"mix.m3u8"}"#]
        );
        assert_eq!(
            run_args(&["play", "--album", "Kind of Blue", "--artist", "Miles Davis"]).0,
            vec![r#"POST /v1/play {"album":{"album":"Kind of Blue","albumArtist":"Miles Davis"}}"#]
        );
        assert_eq!(run_args(&["queue", "clear"]).0, vec!["DELETE /v1/queue "]);
        assert_eq!(
            run_args(&["queue", "remove", "2"]).0,
            vec!["DELETE /v1/queue/1 "]
        );
        assert_eq!(
            run_args(&["queue", "move", "1", "3"]).0,
            vec![r#"POST /v1/queue/move {"from":0,"to":2}"#]
        );
        assert_eq!(
            run_args(&["replaygain", "track", "--preamp", "1.5"]).0,
            vec![r#"POST /v1/replaygain {"mode":"track","preamp":1.5}"#]
        );
        assert_eq!(
            run_args(&["playlist", "create", "Hot", "--smart", r#"{"rules":[]}"#]).0,
            vec![r#"POST /v1/playlists {"name":"Hot","rules":{"rules":[]}}"#]
        );
        let (calls, _) = run_args(&["play", "--playlist", "chill"]);
        assert_eq!(
            calls[1], r#"POST /v1/play {"playlist":4}"#,
            "names resolve to ids"
        );
        assert!(run_args(&["--json", "status"]).1.starts_with('{'));
        assert_eq!(
            run_args(&["suno", "status"]).0,
            vec!["GET /v1/suno/status "]
        );
        assert_eq!(
            run_args(&["suno", "hide", "clip-a"]).0,
            vec![r#"POST /v1/suno/hide {"id":"clip-a"}"#]
        );
        assert_eq!(
            run_args(&[
                "fetch-art",
                "--album",
                "Kind of Blue",
                "--artist",
                "Miles Davis"
            ])
            .0,
            vec![r#"POST /v1/art/fetch {"album":"Kind of Blue","albumArtist":"Miles Davis"}"#]
        );
        assert_eq!(
            run_args(&["fetch-art", "--missing", "--retry"]).0,
            vec![r#"POST /v1/art/fetch {"missing":true,"retryNone":true}"#]
        );
        assert_eq!(
            run_args(&["fetch-art", "--cancel"]).0,
            vec!["POST /v1/art/cancel "]
        );
        assert_eq!(run_args(&["fetch-art"]).0, vec!["GET /v1/art "]);
        assert!(run_args(&["--json", "fetch-art"]).1.starts_with('{'));
        let plan_call = &run_args(&["tags", "plan", r#"{"ids":[1],"changes":{"title":"X"}}"#]).0[0];
        assert!(plan_call.starts_with("POST /v1/tags/plan "), "{plan_call}");
        let plan_body: Value =
            serde_json::from_str(plan_call.strip_prefix("POST /v1/tags/plan ").unwrap()).unwrap();
        assert_eq!(plan_body["ids"], json!([1]));
        assert_eq!(plan_body["changes"]["title"], "X");
        let apply_call = &run_args(&["tags", "apply", "abc", "--confirm"]).0[0];
        let apply_body: Value =
            serde_json::from_str(apply_call.strip_prefix("POST /v1/tags/apply ").unwrap()).unwrap();
        assert_eq!(apply_body, json!({"planId": "abc", "confirm": true}));
        assert!(Cli::try_parse_from(["tunecraft", "tags", "apply", "abc"]).is_ok());
        let undo_call = &run_args(&["tags", "undo"]).0[0];
        let undo_body: Value =
            serde_json::from_str(undo_call.strip_prefix("POST /v1/tags/undo ").unwrap()).unwrap();
        assert_eq!(undo_body, json!({"batchId": null}));
        assert_eq!(
            run_args(&["tags", "history"]).0,
            vec!["GET /v1/tags/history?limit=50 "]
        );
    }

    #[test]
    fn organize_commands_map_to_the_api() {
        assert_eq!(
            run_args(&["ingest", "organize", "plan"]).0,
            vec![r#"POST /v1/ingest/organize/plan {}"#]
        );
        assert_eq!(
            run_args(&["ingest", "organize", "plans"]).0,
            vec!["GET /v1/ingest/organize/plans?limit=50 "]
        );
        assert_eq!(
            run_args(&["ingest", "organize", "show", "abc"]).0,
            vec!["GET /v1/ingest/organize/plans/abc "]
        );
        assert!(Cli::try_parse_from(["tunecraft", "ingest", "organize", "apply", "abc"]).is_ok());
        let cli = Cli::try_parse_from(["tunecraft", "ingest", "organize", "apply", "abc"]).unwrap();
        let fake = Fake(RefCell::new(vec![]));
        let mut out = Vec::new();
        assert!(run(&cli, &fake, &mut out).is_err());
        assert_eq!(
            run_args(&["ingest", "organize", "apply", "abc", "--confirm"]).0,
            vec![r#"POST /v1/ingest/organize/plans/abc/apply {"confirm":true}"#]
        );
        assert_eq!(
            run_args(&["ingest", "organize", "undo", "abc"]).0,
            vec![r#"POST /v1/ingest/organize/plans/abc/undo {}"#]
        );
        assert_eq!(
            run_args(&["ingest", "quarantine", "list"]).0,
            vec!["GET /v1/ingest/quarantine "]
        );
        assert_eq!(
            run_args(&["ingest", "fingerprint", "status"]).0,
            vec!["GET /v1/ingest/fingerprint/status "]
        );
        assert_eq!(
            run_args(&["ingest", "fingerprint", "results"]).0,
            vec!["GET /v1/ingest/fingerprint/results "]
        );
        assert_eq!(
            run_args(&["ingest", "fingerprint", "run"]).0,
            vec![r#"POST /v1/ingest/fingerprint/run {"lookup":false}"#]
        );
        assert_eq!(
            run_args(&["ingest", "fingerprint", "review", "list"]).0,
            vec!["GET /v1/ingest/fingerprint/review "]
        );
        assert!(
            Cli::try_parse_from(["tunecraft", "ingest", "fingerprint", "apply", "abc"]).is_ok()
        );
    }

    #[test]
    fn rejects_bad_arguments() {
        assert!(Cli::try_parse_from(["tunecraft", "rate", "current"]).is_err());
        assert!(
            Cli::try_parse_from(["tunecraft", "play", "--album", "X"]).is_err(),
            "album needs artist"
        );
        assert!(Cli::try_parse_from(["tunecraft", "nonsense"]).is_err());
        assert!(
            Cli::try_parse_from(["tunecraft", "fetch-art", "--album", "Blue"]).is_err(),
            "album needs artist"
        );
        assert!(Cli::try_parse_from(["tunecraft", "fetch-art", "--missing", "--cancel"]).is_err());
        assert!(seek_body("abc").is_err());
    }
}
