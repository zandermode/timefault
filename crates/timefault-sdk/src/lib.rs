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

/// Bridge between TimeFault's virtual clock and Tokio's paused clock
/// (`tokio::time::pause` / `tokio::time::advance`, enabled by Tokio's
/// `test-util` feature).
///
/// The bridge maps TimeFault's **monotonic** domain onto Tokio time:
/// advancing real time moves both; a wall-clock rollback moves only
/// TimeFault's wall clock and never rewinds Tokio time. Global `std::time`
/// and `chrono::Utc::now` remain untouched — tasks must use `tokio::time`
/// (`sleep`, `timeout`, `interval`) to observe the bridge.
#[cfg(feature = "tokio")]
pub mod tokio_bridge {
    use std::time::Duration as StdDuration;

    use crate::{Duration, Result, VClock};

    /// Drives Tokio's paused clock from a [`VClock`].
    pub struct TokioBridge {
        clock: VClock,
        synced_mono: StdDuration,
    }

    impl TokioBridge {
        /// Attach the bridge to a runtime whose time is already paused
        /// (`#[tokio::test(start_paused = true)]` or an earlier
        /// `tokio::time::pause()`). Must be called from within a Tokio runtime
        /// context. Use [`Self::new_paused`] to pause time as well.
        pub fn new(clock: VClock) -> Self {
            let synced_mono = clock.monotonic_now();
            Self { clock, synced_mono }
        }

        /// Pause Tokio time (`tokio::time::pause()`) and attach the bridge.
        ///
        /// Panics if Tokio time is already paused (Tokio's own behaviour); use
        /// [`Self::new`] in that case.
        pub fn new_paused(clock: VClock) -> Self {
            tokio::time::pause();
            Self::new(clock)
        }

        pub fn clock(&self) -> &VClock {
            &self.clock
        }

        /// Current Tokio paused instant.
        pub fn tokio_now(&self) -> tokio::time::Instant {
            tokio::time::Instant::now()
        }

        /// Advance real time: wall + monotonic + Tokio clock move together.
        pub async fn advance(&mut self, by: Duration) -> Result<()> {
            self.clock.advance(by)?;
            self.sync().await;
            Ok(())
        }

        /// Advance the virtual monotonic clock only (wall untouched) and move
        /// Tokio time by the same amount.
        pub async fn advance_monotonic(&mut self, by: Duration) -> Result<()> {
            self.clock.advance_monotonic(by)?;
            self.sync().await;
            Ok(())
        }

        /// Roll wall time back. Tokio time (monotonic) is untouched.
        pub fn rewind_wall(&mut self, by: Duration) -> Result<()> {
            self.clock.rewind(by)
        }

        /// Instantaneous wall jump. Tokio time is untouched.
        pub fn jump_wall(&mut self, by: Duration) -> Result<()> {
            self.clock.jump(by)
        }

        pub fn freeze(&self) {
            self.clock.freeze();
        }

        pub fn unfreeze(&self) {
            self.clock.unfreeze();
        }

        /// Move Tokio's paused clock forward to match the VClock monotonic
        /// value (never backwards). Call after mutating the clock directly
        /// through [`Self::clock`].
        pub async fn sync(&mut self) {
            let target = self.clock.monotonic_now();
            if target > self.synced_mono {
                let delta = target - self.synced_mono;
                self.synced_mono = target;
                tokio::time::advance(delta).await;
            }
        }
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

#[cfg(all(test, feature = "tokio"))]
mod tokio_tests {
    use super::tokio_bridge::TokioBridge;
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    #[tokio::test(start_paused = true)]
    async fn tokio_sleep_and_timeout_follow_virtual_advance() {
        let clock = install_at("2027-01-01T00:00:00Z").unwrap();
        let mut bridge = TokioBridge::new(clock);
        let base = bridge.tokio_now();

        let done = Arc::new(AtomicBool::new(false));
        let flag = done.clone();
        let handle = tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
            flag.store(true, Ordering::SeqCst);
        });

        tokio::task::yield_now().await;

        // Timeout of 10 virtual minutes must expire before the 1h sleep.
        // Tokio's paused runtime auto-advances to the next timer while parked.
        let timed_out = tokio::time::timeout(std::time::Duration::from_secs(600), async {
            tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
        })
        .await
        .is_err();
        assert!(timed_out, "10m virtual timeout should fire");
        assert!(!done.load(Ordering::SeqCst));
        assert_eq!(
            bridge.tokio_now().duration_since(base),
            std::time::Duration::from_secs(600)
        );

        // Drive the remaining 50 virtual minutes through the bridge.
        bridge.advance(Duration::minutes(50)).await.unwrap();
        handle.await.unwrap();
        assert!(done.load(Ordering::SeqCst), "1h sleep should complete");
        assert_eq!(
            bridge.tokio_now().duration_since(base),
            std::time::Duration::from_secs(3600)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn tokio_interval_ticks_with_virtual_time() {
        let clock = install_at("2027-01-01T00:00:00Z").unwrap();
        let mut bridge = TokioBridge::new(clock);
        let ticks = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let counter = ticks.clone();
        let handle = tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
            for _ in 0..3 {
                interval.tick().await;
                counter.fetch_add(1, Ordering::SeqCst);
            }
        });
        tokio::task::yield_now().await;
        assert_eq!(ticks.load(Ordering::SeqCst), 1, "first tick is immediate");
        bridge.advance(Duration::minutes(1)).await.unwrap();
        tokio::task::yield_now().await;
        bridge.advance(Duration::minutes(1)).await.unwrap();
        handle.await.unwrap();
        assert_eq!(ticks.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn new_paused_pauses_tokio_time() {
        let clock = install_at("2027-01-01T00:00:00Z").unwrap();
        let mut bridge = TokioBridge::new_paused(clock);
        let base = bridge.tokio_now();
        let done = Arc::new(AtomicBool::new(false));
        let flag = done.clone();
        let handle = tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            flag.store(true, Ordering::SeqCst);
        });
        tokio::task::yield_now().await;
        assert!(!done.load(Ordering::SeqCst));
        bridge.advance(Duration::seconds(30)).await.unwrap();
        handle.await.unwrap();
        assert!(done.load(Ordering::SeqCst));
        let elapsed = bridge.tokio_now().duration_since(base);
        assert!(
            elapsed >= std::time::Duration::from_secs(30)
                && elapsed < std::time::Duration::from_secs(31),
            "unexpected tokio elapsed: {elapsed:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn wall_rollback_does_not_rewind_tokio_time() {
        let clock = install_at("2027-01-01T00:00:00Z").unwrap();
        let mut bridge = TokioBridge::new(clock);
        let base = bridge.tokio_now();
        bridge.advance(Duration::hours(1)).await.unwrap();
        let after_advance = bridge.tokio_now().duration_since(base);
        assert_eq!(after_advance, std::time::Duration::from_secs(3600));

        bridge.rewind_wall(Duration::hours(2)).unwrap();
        assert_eq!(
            bridge.clock().wall_now().to_rfc3339(),
            "2026-12-31T23:00:00+00:00"
        );
        assert_eq!(
            bridge.tokio_now().duration_since(base),
            std::time::Duration::from_secs(3600),
            "tokio monotonic time must not move backwards on wall rollback"
        );
    }
}
