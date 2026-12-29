//! TimeFault Rust SDK.
//!
//! Rust has no safe process-wide way to intercept `std::time` / `chrono::Utc::now`,
//! so the Rust adapter uses **dependency injection**: application code takes a
//! [`VClock`] and a [`TimerQueue`] instead of calling the OS clock directly.
//!
//! ```no_run
//! use timefault_sdk::{install_at, Duration};
//!
//! let clock = install_at("2027-03-14T01:55:00-05:00").unwrap();
//! let before = clock.wall_now();
//! clock.advance(Duration::minutes(5)).unwrap();
//! assert!(clock.wall_now() > before);
//! ```

use std::sync::Arc;

pub use chrono::{DateTime, Duration, Utc};
pub use timefault_clock::{
    datetime_from_nanos, datetime_to_nanos, Clock, ClockEvent, ClockEventKind, ClockSnapshot,
    SystemClock, VirtualClock,
};
pub use timefault_core::{Capability, ClockDomain, ErrorCode, Result, TimeFaultError};
pub use timefault_scheduler::{FiredTimer, SchedulerSim, TimerId, TimerQueue, VClock};
pub use timefault_timezone as timezone;

/// Install a virtual clock starting at an RFC 3339 instant.
pub fn install_at(rfc3339: &str) -> Result<VClock> {
    let start = timefault_timezone::parse_instant(rfc3339)?;
    Ok(VClock::new(Arc::new(VirtualClock::new(start))))
}

/// Install a virtual clock from an already constructed `VirtualClock`.
pub fn install_clock(clock: Arc<VirtualClock>) -> VClock {
    VClock::new(clock)
}

/// A convenience bundle: a virtual clock plus a timer queue.
pub struct VirtualRuntime {
    pub clock: VClock,
    pub timers: TimerQueue,
}

impl VirtualRuntime {
    pub fn new(start: DateTime<Utc>) -> Self {
        Self {
            clock: VClock::new(Arc::new(VirtualClock::new(start))),
            timers: TimerQueue::new(),
        }
    }

    pub fn from_rfc3339(s: &str) -> Result<Self> {
        Ok(Self::new(timefault_timezone::parse_instant(s)?))
    }

    /// Run the earliest pending timer, advancing the virtual clock to it.
    pub fn run_next_timer(&mut self) -> Option<FiredTimer> {
        self.timers.fire_next(self.clock.inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn injected_clock_drives_application_logic() {
        let clock = install_at("2027-03-14T01:55:00-05:00").unwrap();
        // Token expires one hour after issue.
        let issued = clock.wall_now();
        let expires_at = issued + Duration::hours(1);
        assert!(clock.wall_now() < expires_at);
        clock.advance(Duration::minutes(30)).unwrap();
        assert!(clock.wall_now() < expires_at);
        // Wall rollback must not resurrect a monotonic-based deadline.
        let mono_deadline = clock.monotonic_now() + std::time::Duration::from_secs(31 * 60);
        clock.advance(Duration::minutes(32)).unwrap();
        assert!(clock.monotonic_now() >= mono_deadline);
        clock.rewind(Duration::hours(2)).unwrap();
        assert!(clock.wall_now() < issued, "wall clock moved backwards");
        assert!(
            clock.monotonic_now() >= mono_deadline,
            "monotonic deadline must stay expired after a wall rollback"
        );
    }

    #[test]
    fn virtual_timers_fire_in_order() {
        let mut rt = VirtualRuntime::from_rfc3339("2027-01-01T00:00:00Z").unwrap();
        rt.timers
            .schedule_after_monotonic(rt.clock.inner(), Duration::minutes(5), "mono-5m");
        rt.timers
            .schedule_after_wall(rt.clock.inner(), Duration::minutes(2), "wall-2m");
        let t1 = rt.run_next_timer().unwrap();
        let t2 = rt.run_next_timer().unwrap();
        assert_eq!(t1.label, "wall-2m");
        assert_eq!(t2.label, "mono-5m");
        assert_eq_secs(rt.clock.monotonic_now(), 300);
    }

    fn assert_eq_secs(d: std::time::Duration, secs: u64) {
        assert_eq!(d, std::time::Duration::from_secs(secs));
    }
}
