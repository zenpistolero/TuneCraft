//! A small rate limiter: every caller reserves the next free time slot, so requests from any
//! number of threads stay at least "gap" apart. MusicBrainz asks for at most one request per
//! second for the whole program, and answers 503 when that is exceeded.

use std::sync::Mutex;
use std::time::{Duration, Instant};

pub struct RateLimiter {
    gap: Duration,
    next: Mutex<Instant>,
}

impl RateLimiter {
    pub fn new(gap: Duration) -> Self {
        Self {
            gap,
            next: Mutex::new(Instant::now()),
        }
    }

    /// Takes the next slot and returns how long the caller has to wait, counted from "now".
    pub fn reserve(&self, now: Instant) -> Duration {
        let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
        let start = (*next).max(now);
        *next = start + self.gap;
        start - now
    }

    /// Blocks until this caller's slot comes up.
    pub fn wait(&self) {
        let delay = self.reserve(Instant::now());
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
    }

    /// Pushes every later slot to at least "until" (a server asked us to back off).
    pub fn hold_until(&self, until: Instant) {
        let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
        *next = (*next).max(until);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_are_one_gap_apart_even_for_simultaneous_callers() {
        let l = RateLimiter::new(Duration::from_secs(1));
        let t0 = Instant::now() + Duration::from_secs(10);
        // Three callers arrive at the same instant: they are told to wait 0, 1 and 2 seconds.
        assert_eq!(l.reserve(t0), Duration::ZERO);
        assert_eq!(l.reserve(t0), Duration::from_secs(1));
        assert_eq!(l.reserve(t0), Duration::from_secs(2));
        // A caller that comes late finds the line empty again.
        assert_eq!(l.reserve(t0 + Duration::from_secs(60)), Duration::ZERO);
        // A call half a gap after the previous one waits for the other half.
        let half = t0 + Duration::from_millis(60_500);
        assert_eq!(l.reserve(half), Duration::from_millis(500));
    }

    #[test]
    fn hold_until_delays_later_callers_and_never_shortens() {
        let l = RateLimiter::new(Duration::from_secs(1));
        let t0 = Instant::now() + Duration::from_secs(10);
        l.hold_until(t0 + Duration::from_secs(8));
        assert_eq!(l.reserve(t0), Duration::from_secs(8));
        l.hold_until(t0); // earlier than the next slot: ignored
        assert_eq!(l.reserve(t0), Duration::from_secs(9));
    }

    #[test]
    fn many_threads_never_get_the_same_slot() {
        let l = std::sync::Arc::new(RateLimiter::new(Duration::from_millis(100)));
        let now = Instant::now();
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let l = l.clone();
                std::thread::spawn(move || l.reserve(now))
            })
            .collect();
        let mut waits: Vec<Duration> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        waits.sort();
        for (i, w) in waits.iter().enumerate() {
            assert_eq!(*w, Duration::from_millis(100 * i as u64));
        }
    }
}
