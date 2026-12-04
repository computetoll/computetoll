//! Clocks and time helpers. Wall-clock (UTC) timestamps are used for audit
//! records and expiries; the clock is injectable so tests are deterministic.
//! Time arithmetic saturates instead of panicking.

pub use jiff::{SignedDuration, Timestamp};
use std::sync::Mutex;
use std::time::Duration;

pub trait Clock: Send + Sync {
    fn now(&self) -> Timestamp;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }
}

/// A clock that only moves when told to. For tests and simulations.
#[derive(Debug)]
pub struct ManualClock(Mutex<Timestamp>);

impl ManualClock {
    pub fn new(start: Timestamp) -> Self {
        ManualClock(Mutex::new(start))
    }
    pub fn set(&self, t: Timestamp) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = t;
    }
    pub fn advance(&self, d: Duration) {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *g = add(*g, d);
    }
}

impl Clock for ManualClock {
    fn now(&self) -> Timestamp {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// `t + d`, saturating at the maximum timestamp.
pub fn add(t: Timestamp, d: Duration) -> Timestamp {
    t.saturating_add(d).unwrap_or(Timestamp::MAX)
}

/// `t - d`, saturating at the minimum timestamp.
pub fn sub(t: Timestamp, d: Duration) -> Timestamp {
    t.saturating_sub(d).unwrap_or(Timestamp::MIN)
}

/// Non-negative time from `earlier` to `later` (zero if `later` is earlier).
pub fn elapsed(earlier: Timestamp, later: Timestamp) -> Duration {
    Duration::try_from(later.duration_since(earlier)).unwrap_or(Duration::ZERO)
}

/// Parse an RFC 3339 / ISO 8601 timestamp. Test and fixture helper.
pub fn ts(s: &str) -> Timestamp {
    s.parse().unwrap_or(Timestamp::UNIX_EPOCH)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arithmetic_saturates() {
        let t = ts("2026-12-02T12:00:00Z");
        assert_eq!(add(t, Duration::from_secs(60)), ts("2026-12-02T12:01:00Z"));
        assert_eq!(elapsed(add(t, Duration::from_secs(60)), t), Duration::ZERO);
        assert_eq!(
            elapsed(t, add(t, Duration::from_secs(90))),
            Duration::from_secs(90)
        );
        assert_eq!(add(Timestamp::MAX, Duration::from_secs(1)), Timestamp::MAX);
    }

    #[test]
    fn manual_clock_advances() {
        let c = ManualClock::new(ts("2026-12-02T12:00:00Z"));
        c.advance(Duration::from_secs(1800));
        assert_eq!(c.now(), ts("2026-12-02T12:30:00Z"));
    }
}
