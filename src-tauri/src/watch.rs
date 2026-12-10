//! Folder watching: notices when files in the library folder are added, changed or removed and
//! asks for an incremental rescan once things have been quiet for a moment.
//!
//! The watcher only reports "something changed"; the existing incremental scan (modified time and
//! size) works out what. User data is keyed by path and never deleted with the file index, so it
//! survives removes and re-adds. Needs the notify crate (CC0-1.0 licensed).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::library::EXTENSIONS;

/// Collects change notifications and says when it is time to rescan: after a quiet period with no
/// new changes, or after a maximum wait so a long copy still gets scanned now and then.
pub struct Debouncer {
    quiet: Duration,
    max_wait: Duration,
    first: Option<Instant>,
    last: Option<Instant>,
}

impl Debouncer {
    pub fn new(quiet: Duration, max_wait: Duration) -> Self {
        Self {
            quiet,
            max_wait,
            first: None,
            last: None,
        }
    }

    /// A change was seen at "now".
    pub fn note(&mut self, now: Instant) {
        self.first.get_or_insert(now);
        self.last = Some(now);
    }

    pub fn pending(&self) -> bool {
        self.last.is_some()
    }

    /// True when a scan should run now.
    pub fn due(&self, now: Instant) -> bool {
        match (self.first, self.last) {
            (Some(first), Some(last)) => {
                now.duration_since(last) >= self.quiet || now.duration_since(first) >= self.max_wait
            }
            _ => false,
        }
    }

    pub fn clear(&mut self) {
        self.first = None;
        self.last = None;
    }
}

/// True when an event can change the library: a music file, or a folder (no extension) that was
/// created, renamed or removed. Artwork, temp files and plain reads are ignored.
pub fn is_relevant(event: &Event) -> bool {
    if matches!(event.kind, EventKind::Access(_)) {
        return false;
    }
    event.paths.iter().any(|p| is_music_or_folder(p))
}

fn is_music_or_folder(path: &Path) -> bool {
    match path.extension().and_then(|e| e.to_str()) {
        Some(e) => EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()),
        None => true,
    }
}

/// Keeps watching until dropped.
pub struct LibraryWatcher {
    _watcher: RecommendedWatcher,
}

impl LibraryWatcher {
    /// Watches the folders (recursively). After "quiet" without further changes, "rescan" is
    /// called on a background thread. It returns false when it could not run (for example a scan
    /// was already in progress), and is tried again shortly.
    pub fn start(
        roots: &[PathBuf],
        quiet: Duration,
        rescan: impl Fn() -> bool + Send + 'static,
    ) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(tx).map_err(|e| e.to_string())?;
        for root in roots {
            watcher
                .watch(root, RecursiveMode::Recursive)
                .map_err(|e| format!("{}: {e}", root.display()))?;
        }
        thread::Builder::new()
            .name("tunecraft-watch".into())
            .spawn(move || {
                let mut debouncer = Debouncer::new(quiet, Duration::from_secs(30));
                loop {
                    match rx.recv_timeout(Duration::from_millis(200)) {
                        Ok(Ok(event)) => {
                            if is_relevant(&event) {
                                debouncer.note(Instant::now());
                            }
                        }
                        // The watcher lost events (for example its buffer overflowed): rescan.
                        Ok(Err(_)) => debouncer.note(Instant::now()),
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                    let now = Instant::now();
                    if debouncer.due(now) {
                        debouncer.clear();
                        if !rescan() {
                            debouncer.note(Instant::now());
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { _watcher: watcher })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{AccessKind, CreateKind, ModifyKind, RemoveKind};

    fn ev(kind: EventKind, path: &str) -> Event {
        Event::new(kind).add_path(PathBuf::from(path))
    }

    #[test]
    fn debouncer_waits_for_quiet_and_for_the_maximum() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut d = Debouncer::new(s(2), s(30));
        assert!(!d.due(t0), "nothing pending yet");
        d.note(t0);
        assert!(d.pending());
        assert!(!d.due(t0 + s(1)));
        d.note(t0 + s(1));
        assert!(!d.due(t0 + s(2)), "a new change restarts the quiet period");
        assert!(d.due(t0 + s(3)));
        d.clear();
        assert!(!d.pending() && !d.due(t0 + s(100)));

        // A steady stream of changes still gets scanned after the maximum wait.
        let mut d = Debouncer::new(s(2), s(30));
        for i in 0..40 {
            d.note(t0 + s(i));
        }
        assert!(d.due(t0 + s(39)), "30 s have passed since the first change");
    }

    #[test]
    fn only_music_files_and_folders_matter() {
        let create = EventKind::Create(CreateKind::File);
        assert!(is_relevant(&ev(create, "/music/a/song.MP3")));
        assert!(is_relevant(&ev(
            EventKind::Remove(RemoveKind::File),
            "/music/a/song.flac"
        )));
        assert!(is_relevant(&ev(
            EventKind::Modify(ModifyKind::Any),
            "/music/a/new album"
        )));
        assert!(!is_relevant(&ev(create, "/music/a/cover.jpg")));
        assert!(!is_relevant(&ev(create, "/music/a/notes.txt")));
        assert!(!is_relevant(&ev(
            EventKind::Access(AccessKind::Any),
            "/music/a/song.mp3"
        )));
    }
}
