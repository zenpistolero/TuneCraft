//! Play and skip counting, kept apart from the player and the UI so any front end (or the future
//! local API) gets the same rules.
//!
//! A play counts once the listener has heard 50% of the track or 4 minutes of it, whichever comes
//! first. Only time actually played counts: seeking ahead does not earn credit. A skip is the user
//! moving on (next, or starting something else) before that point. Letting a track end on its own
//! never counts as a skip.

/// Longest listening time ever needed to count a play, in seconds.
pub const MAX_COUNT_SECS: f64 = 240.0;
/// Position jumps larger than this between two observations are seeks, not listening.
const MAX_STEP_SECS: f64 = 3.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatEvent {
    Played(String),
    Skipped(String),
}

/// What the player reports right now.
#[derive(Debug, Clone, Copy)]
pub struct Playing<'a> {
    /// Position in the queue (tells repeats of the same file apart).
    pub index: usize,
    pub path: &'a str,
    /// False while paused.
    pub playing: bool,
    pub position: f64,
    pub duration: Option<f64>,
}

/// Listening time needed before a play counts.
pub fn play_threshold(duration: Option<f64>) -> f64 {
    match duration {
        Some(d) if d > 0.0 => (d * 0.5).min(MAX_COUNT_SECS),
        _ => MAX_COUNT_SECS,
    }
}

struct Current {
    index: usize,
    path: String,
    listened: f64,
    last_position: f64,
    duration: Option<f64>,
    counted: bool,
}

/// Watches the stream of player observations and says when a play or skip happened.
#[derive(Default)]
pub struct PlayTracker {
    current: Option<Current>,
}

impl PlayTracker {
    /// Feeds one observation (call every few hundred milliseconds). "Nothing is playing" is None.
    pub fn observe(&mut self, now: Option<Playing<'_>>) -> Vec<StatEvent> {
        let Some(p) = now else {
            self.current = None;
            return Vec::new();
        };
        let same = self
            .current
            .as_ref()
            .is_some_and(|c| c.index == p.index && c.path == p.path);
        if !same {
            self.current = Some(Current {
                index: p.index,
                path: p.path.to_string(),
                listened: 0.0,
                last_position: p.position,
                duration: p.duration,
                counted: false,
            });
        }
        let cur = self.current.as_mut().expect("set above");
        let step = p.position - cur.last_position;
        if same && p.playing && step > 0.0 && step <= MAX_STEP_SECS {
            cur.listened += step;
        }
        cur.last_position = p.position;
        cur.duration = p.duration.or(cur.duration);
        if !cur.counted && cur.listened >= play_threshold(cur.duration) {
            cur.counted = true;
            return vec![StatEvent::Played(cur.path.clone())];
        }
        Vec::new()
    }

    /// The user is leaving the current track (next, or starting another list). Gives a skip when
    /// it had not reached the play threshold yet.
    pub fn user_skip(&mut self) -> Option<StatEvent> {
        let cur = self.current.take()?;
        (!cur.counted).then_some(StatEvent::Skipped(cur.path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plays "secs" of track "path" in 0.25 s ticks from position "from"; collects the events.
    fn listen(
        t: &mut PlayTracker,
        index: usize,
        path: &str,
        dur: f64,
        from: f64,
        secs: f64,
    ) -> Vec<StatEvent> {
        let mut events = Vec::new();
        let ticks = (secs / 0.25).round() as usize;
        for i in 0..=ticks {
            events.extend(t.observe(Some(Playing {
                index,
                path,
                playing: true,
                position: from + i as f64 * 0.25,
                duration: Some(dur),
            })));
        }
        events
    }

    #[test]
    fn threshold_is_half_the_track_or_four_minutes() {
        assert_eq!(play_threshold(Some(100.0)), 50.0);
        assert_eq!(play_threshold(Some(1200.0)), 240.0);
        assert_eq!(play_threshold(Some(480.0)), 240.0);
        assert_eq!(play_threshold(None), 240.0);
    }

    #[test]
    fn a_play_counts_once_at_half_the_track() {
        let mut t = PlayTracker::default();
        let before = listen(&mut t, 0, "a", 100.0, 0.0, 49.0);
        assert!(before.is_empty(), "49% is not enough");
        let after = listen(&mut t, 0, "a", 100.0, 49.0, 10.0);
        assert_eq!(
            after,
            [StatEvent::Played("a".into())],
            "counted exactly once"
        );
        assert_eq!(t.user_skip(), None, "no skip after the play counted");
    }

    #[test]
    fn long_tracks_count_at_four_minutes() {
        let mut t = PlayTracker::default();
        let events = listen(&mut t, 0, "long", 1200.0, 0.0, 250.0);
        assert_eq!(events, [StatEvent::Played("long".into())]);
    }

    #[test]
    fn skipping_early_counts_a_skip_but_not_a_play() {
        let mut t = PlayTracker::default();
        assert!(listen(&mut t, 0, "a", 100.0, 0.0, 20.0).is_empty());
        assert_eq!(t.user_skip(), Some(StatEvent::Skipped("a".into())));
        assert_eq!(t.user_skip(), None, "a skip is counted once");
    }

    #[test]
    fn seeking_ahead_earns_no_credit_and_pause_does_not_count() {
        let mut t = PlayTracker::default();
        listen(&mut t, 0, "a", 100.0, 0.0, 5.0);
        // Jump to 90 s, then play a little.
        let events = listen(&mut t, 0, "a", 100.0, 90.0, 5.0);
        assert!(events.is_empty(), "a seek is not listening");
        // Paused: the position does not move and nothing accumulates.
        for _ in 0..100 {
            t.observe(Some(Playing {
                index: 0,
                path: "a",
                playing: false,
                position: 95.0,
                duration: Some(100.0),
            }));
        }
        assert_eq!(t.user_skip(), Some(StatEvent::Skipped("a".into())));
    }

    #[test]
    fn natural_track_change_is_not_a_skip_and_the_next_track_starts_fresh() {
        let mut t = PlayTracker::default();
        let first = listen(&mut t, 0, "a", 10.0, 0.0, 10.0);
        assert_eq!(first, [StatEvent::Played("a".into())]);
        // The gapless engine moves on to the next track by itself.
        let second = listen(&mut t, 1, "b", 10.0, 0.0, 3.0);
        assert!(second.is_empty());
        assert_eq!(t.user_skip(), Some(StatEvent::Skipped("b".into())));
    }

    #[test]
    fn stopping_is_not_a_skip() {
        let mut t = PlayTracker::default();
        listen(&mut t, 0, "a", 100.0, 0.0, 5.0);
        assert!(t.observe(None).is_empty());
        assert_eq!(t.user_skip(), None);
    }
}
