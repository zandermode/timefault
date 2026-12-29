//! Virtual clock engine.
//!
//! TimeFault models two independent time domains:
//!
//! * **Wall clock** — civil time as seen by the program (can be frozen, moved
//!   forward, moved backwards, jumped, drifted or scaled).
//! * **Monotonic clock** — a non-decreasing counter that never goes backwards,
//!   even when wall time is rolled back.
//!
//! All arithmetic is integer nanoseconds so results are deterministic across
//! platforms and repeated runs.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration as StdDuration;

use chrono::{DateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use timefault_core::{ErrorCode, Result, TimeFaultError};

pub const NANOS_PER_SECOND: i64 = 1_000_000_000;

/// Convert a `chrono::Duration` to whole nanoseconds, saturating on overflow.
pub fn chrono_to_nanos(d: chrono::Duration) -> i64 {
    d.num_nanoseconds()
        .unwrap_or(if d < chrono::Duration::zero() {
            i64::MIN
        } else {
            i64::MAX
        })
}

/// Build a UTC datetime from nanoseconds since the Unix epoch.
pub fn datetime_from_nanos(nanos: i64) -> DateTime<Utc> {
    let secs = nanos.div_euclid(NANOS_PER_SECOND);
    let sub = nanos.rem_euclid(NANOS_PER_SECOND) as u32;
    Utc.timestamp_opt(secs, sub)
        .single()
        .unwrap_or(if nanos < 0 {
            DateTime::<Utc>::MIN_UTC
        } else {
            DateTime::<Utc>::MAX_UTC
        })
}

/// Nanoseconds since the Unix epoch for a UTC datetime.
pub fn datetime_to_nanos(dt: DateTime<Utc>) -> i64 {
    dt.timestamp()
        .saturating_mul(NANOS_PER_SECOND)
        .saturating_add(i64::from(dt.timestamp_subsec_nanos()))
}

/// A snapshot of both clock domains at one instant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClockSnapshot {
    pub wall: DateTime<Utc>,
    pub wall_unix_nanos: i64,
    pub monotonic: StdDuration,
    pub monotonic_nanos: u64,
    pub rate: f64,
    pub drift_ppm: i64,
    pub frozen: bool,
    pub seq: u64,
}

/// Kind of clock mutation recorded in the audit log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClockEventKind {
    Advance,
    Rewind,
    Set,
    Jump,
    Freeze,
    Unfreeze,
    Rate,
    Drift,
    Tick,
    AdvanceMonotonic,
    StepTo,
}

/// One clock mutation. Every event carries both domains before and after so a
/// replay can verify the engine reproduced the same trajectory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClockEvent {
    pub seq: u64,
    pub kind: ClockEventKind,
    pub wall_before: DateTime<Utc>,
    pub wall_after: DateTime<Utc>,
    pub monotonic_before_nanos: u64,
    pub monotonic_after_nanos: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl ClockEvent {
    /// True when wall time moved backwards while monotonic time did not.
    pub fn wall_rolled_back(&self) -> bool {
        self.wall_after < self.wall_before
            && self.monotonic_after_nanos >= self.monotonic_before_nanos
    }
}

/// The clock abstraction implemented by virtual and system clocks.
///
/// `advance_wall` models real elapsed time: wall and monotonic advance
/// together. `set_wall`, `rewind_wall` and `jump_wall` model wall-clock-only
/// faults: the monotonic clock is never allowed to move backwards.
pub trait Clock: Send + Sync {
    fn wall_now(&self) -> DateTime<Utc>;
    fn monotonic_now(&self) -> StdDuration;

    /// Advance real time by `d` (wall + monotonic together).
    fn advance_wall(&self, d: chrono::Duration) -> Result<()>;
    /// Set wall time to an absolute instant without touching monotonic time.
    fn set_wall(&self, time: DateTime<Utc>) -> Result<()>;
    /// Advance monotonic time only.
    fn advance_monotonic(&self, d: chrono::Duration) -> Result<()>;

    fn snapshot(&self) -> ClockSnapshot;
}

#[derive(Debug, Clone)]
struct ClockState {
    wall_nanos: i64,
    monotonic_nanos: i64,
    rate: f64,
    drift_ppm: i64,
    frozen: bool,
    seq: u64,
    history: Vec<ClockEvent>,
}

impl ClockState {
    fn snapshot(&self) -> ClockSnapshot {
        ClockSnapshot {
            wall: datetime_from_nanos(self.wall_nanos),
            wall_unix_nanos: self.wall_nanos,
            monotonic: StdDuration::from_nanos(self.monotonic_nanos.max(0) as u64),
            monotonic_nanos: self.monotonic_nanos.max(0) as u64,
            rate: self.rate,
            drift_ppm: self.drift_ppm,
            frozen: self.frozen,
            seq: self.seq,
        }
    }

    fn push(
        &mut self,
        kind: ClockEventKind,
        wall_before: i64,
        mono_before: i64,
        note: Option<String>,
    ) {
        self.seq += 1;
        self.history.push(ClockEvent {
            seq: self.seq,
            kind,
            wall_before: datetime_from_nanos(wall_before),
            wall_after: datetime_from_nanos(self.wall_nanos),
            monotonic_before_nanos: mono_before.max(0) as u64,
            monotonic_after_nanos: self.monotonic_nanos.max(0) as u64,
            note,
        });
    }

    fn effective_rate(&self) -> f64 {
        let r = self.rate + (self.drift_ppm as f64) / 1_000_000.0;
        if r.is_finite() && r > 0.0 {
            r
        } else {
            0.0
        }
    }
}

/// Thread-safe, deterministic virtual clock with an audit log.
#[derive(Debug, Clone)]
pub struct VirtualClock {
    inner: Arc<Mutex<ClockState>>,
    max_history: usize,
}

impl VirtualClock {
    /// Create a clock frozen at `start` with monotonic time starting at zero.
    pub fn new(start: DateTime<Utc>) -> Self {
        Self::with_monotonic(start, StdDuration::ZERO)
    }

    pub fn with_monotonic(start: DateTime<Utc>, monotonic_start: StdDuration) -> Self {
        let mono = i64::try_from(monotonic_start.as_nanos()).unwrap_or(i64::MAX);
        Self {
            inner: Arc::new(Mutex::new(ClockState {
                wall_nanos: datetime_to_nanos(start),
                monotonic_nanos: mono.max(0),
                rate: 1.0,
                drift_ppm: 0,
                frozen: false,
                seq: 0,
                history: Vec::new(),
            })),
            max_history: 100_000,
        }
    }

    fn lock(&self) -> MutexGuard<'_, ClockState> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn check_monotonic(current: i64, delta: i64) -> Result<i64> {
        let next = current
            .checked_add(delta)
            .ok_or_else(|| TimeFaultError::new(ErrorCode::Internal, "monotonic clock overflow"))?;
        if next < 0 {
            return Err(TimeFaultError::new(
                ErrorCode::Validation,
                "monotonic clock cannot move backwards",
            ));
        }
        Ok(next)
    }

    /// Advance wall and monotonic together by `d` (real elapsed time).
    pub fn advance_wall(&self, d: chrono::Duration) -> Result<()> {
        let delta = chrono_to_nanos(d);
        if delta < 0 {
            return Err(TimeFaultError::new(
                ErrorCode::Validation,
                "advance duration must not be negative; use rewind_wall",
            ));
        }
        let mut s = self.lock();
        let (wb, mb) = (s.wall_nanos, s.monotonic_nanos);
        let wall = wb
            .checked_add(delta)
            .ok_or_else(|| TimeFaultError::new(ErrorCode::Validation, "wall clock overflow"))?;
        let mono = Self::check_monotonic(mb, delta)?;
        s.wall_nanos = wall;
        s.monotonic_nanos = mono;
        s.push(ClockEventKind::Advance, wb, mb, None);
        Ok(())
    }

    /// Move wall time backwards by `d`. Monotonic time is untouched.
    pub fn rewind_wall(&self, d: chrono::Duration) -> Result<()> {
        let delta = chrono_to_nanos(d);
        if delta < 0 {
            return Err(TimeFaultError::new(
                ErrorCode::Validation,
                "rewind duration must not be negative",
            ));
        }
        let mut s = self.lock();
        let (wb, mb) = (s.wall_nanos, s.monotonic_nanos);
        s.wall_nanos = wb
            .checked_sub(delta)
            .ok_or_else(|| TimeFaultError::new(ErrorCode::Validation, "wall clock underflow"))?;
        s.push(ClockEventKind::Rewind, wb, mb, None);
        Ok(())
    }

    /// Set wall time to an absolute instant. Monotonic time is untouched, so
    /// the monotonic clock never goes backwards even if `time` is in the past.
    pub fn set_wall(&self, time: DateTime<Utc>) -> Result<()> {
        let mut s = self.lock();
        let (wb, mb) = (s.wall_nanos, s.monotonic_nanos);
        s.wall_nanos = datetime_to_nanos(time);
        s.push(ClockEventKind::Set, wb, mb, None);
        Ok(())
    }

    /// Jump wall time by a signed delta in one instantaneous step.
    /// Positive deltas are forward jumps, negative deltas are backward jumps.
    pub fn jump_wall(&self, delta: chrono::Duration) -> Result<()> {
        let mut s = self.lock();
        let (wb, mb) = (s.wall_nanos, s.monotonic_nanos);
        s.wall_nanos = wb.checked_add(chrono_to_nanos(delta)).ok_or_else(|| {
            TimeFaultError::new(ErrorCode::Validation, "wall clock overflow on jump")
        })?;
        s.push(ClockEventKind::Jump, wb, mb, None);
        Ok(())
    }

    /// Advance monotonic time only.
    pub fn advance_monotonic(&self, d: chrono::Duration) -> Result<()> {
        let delta = chrono_to_nanos(d);
        if delta < 0 {
            return Err(TimeFaultError::new(
                ErrorCode::Validation,
                "monotonic advance must not be negative",
            ));
        }
        let mut s = self.lock();
        let (wb, mb) = (s.wall_nanos, s.monotonic_nanos);
        s.monotonic_nanos = Self::check_monotonic(mb, delta)?;
        s.push(ClockEventKind::AdvanceMonotonic, wb, mb, None);
        Ok(())
    }

    pub fn freeze(&self) {
        let mut s = self.lock();
        let (wb, mb) = (s.wall_nanos, s.monotonic_nanos);
        s.frozen = true;
        s.push(ClockEventKind::Freeze, wb, mb, None);
    }

    pub fn unfreeze(&self) {
        let mut s = self.lock();
        let (wb, mb) = (s.wall_nanos, s.monotonic_nanos);
        s.frozen = false;
        s.push(ClockEventKind::Unfreeze, wb, mb, None);
        // A monotonic clock that was frozen must not jump backwards; nothing to do.
    }

    pub fn is_frozen(&self) -> bool {
        self.lock().frozen
    }

    /// Set the wall-clock rate multiplier (1.0 = real time, 60.0 = 60x).
    pub fn set_rate(&self, rate: f64) -> Result<()> {
        if !rate.is_finite() || rate < 0.0 {
            return Err(TimeFaultError::new(
                ErrorCode::Validation,
                "clock rate must be a finite non-negative number",
            ));
        }
        let mut s = self.lock();
        let (wb, mb) = (s.wall_nanos, s.monotonic_nanos);
        s.rate = rate;
        s.push(ClockEventKind::Rate, wb, mb, Some(format!("rate={rate}")));
        Ok(())
    }

    /// Set a persistent drift in parts per million (1_000_000 ppm = 100%).
    /// Positive drift makes the clock run fast, negative slow.
    pub fn set_drift_ppm(&self, ppm: i64) -> Result<()> {
        if !(-999_999..=1_000_000).contains(&ppm) {
            return Err(TimeFaultError::new(
                ErrorCode::Validation,
                "drift must be within -999999..=1000000 ppm",
            ));
        }
        let mut s = self.lock();
        let (wb, mb) = (s.wall_nanos, s.monotonic_nanos);
        s.drift_ppm = ppm;
        s.push(
            ClockEventKind::Drift,
            wb,
            mb,
            Some(format!("drift_ppm={ppm}")),
        );
        Ok(())
    }

    pub fn rate(&self) -> f64 {
        self.lock().rate
    }

    pub fn drift_ppm(&self) -> i64 {
        self.lock().drift_ppm
    }

    /// Let `real` time elapse on the host while the clock is virtual.
    ///
    /// If the clock is frozen nothing moves. Otherwise both domains advance by
    /// `real * (rate + drift)`, rounded to the nearest nanosecond.
    pub fn tick(&self, real: StdDuration) -> Result<()> {
        let mut s = self.lock();
        let (wb, mb) = (s.wall_nanos, s.monotonic_nanos);
        if s.frozen {
            return Ok(());
        }
        let scaled = (real.as_nanos() as f64 * s.effective_rate()).round();
        let delta = if scaled >= i64::MAX as f64 {
            i64::MAX
        } else if scaled <= 0.0 {
            0
        } else {
            scaled as i64
        };
        let wall = wb.checked_add(delta).ok_or_else(|| {
            TimeFaultError::new(ErrorCode::Validation, "wall clock overflow on tick")
        })?;
        let mono = Self::check_monotonic(mb, delta)?;
        s.wall_nanos = wall;
        s.monotonic_nanos = mono;
        s.push(
            ClockEventKind::Tick,
            wb,
            mb,
            Some(format!("real_ns={}", real.as_nanos())),
        );
        Ok(())
    }

    /// Move wall time to `target`, recording a `step_to` event. Used by the
    /// scenario runner to reach the next step's `after` offset. Wall and
    /// monotonic both advance by the delta when `target` is in the future; if
    /// the target is in the past the monotonic clock stays put.
    pub fn step_wall_to(&self, target: DateTime<Utc>) -> Result<()> {
        let mut s = self.lock();
        let (wb, mb) = (s.wall_nanos, s.monotonic_nanos);
        let target_n = datetime_to_nanos(target);
        let delta = target_n.saturating_sub(wb);
        if delta >= 0 {
            s.monotonic_nanos = Self::check_monotonic(mb, delta)?;
        }
        s.wall_nanos = target_n;
        s.push(ClockEventKind::StepTo, wb, mb, None);
        Ok(())
    }

    pub fn history(&self) -> Vec<ClockEvent> {
        self.lock().history.clone()
    }

    pub fn clear_history(&self) {
        self.lock().history.clear();
    }

    pub fn snapshot(&self) -> ClockSnapshot {
        self.lock().snapshot()
    }

    fn record_external(&self, kind: ClockEventKind, note: Option<String>) {
        let mut s = self.lock();
        let (wb, mb) = (s.wall_nanos, s.monotonic_nanos);
        if s.history.len() >= self.max_history {
            // Bound memory: drop the oldest event, keep seq monotonic.
            let excess = s.history.len() + 1 - self.max_history;
            s.history.drain(0..excess);
        }
        s.push(kind, wb, mb, note);
    }
}

impl Clock for VirtualClock {
    fn wall_now(&self) -> DateTime<Utc> {
        datetime_from_nanos(self.lock().wall_nanos)
    }

    fn monotonic_now(&self) -> StdDuration {
        StdDuration::from_nanos(self.lock().monotonic_nanos.max(0) as u64)
    }

    fn advance_wall(&self, d: chrono::Duration) -> Result<()> {
        VirtualClock::advance_wall(self, d)
    }

    fn set_wall(&self, time: DateTime<Utc>) -> Result<()> {
        VirtualClock::set_wall(self, time)
    }

    fn advance_monotonic(&self, d: chrono::Duration) -> Result<()> {
        VirtualClock::advance_monotonic(self, d)
    }

    fn snapshot(&self) -> ClockSnapshot {
        self.lock().snapshot()
    }
}

/// Read-only clock backed by the host operating system.
///
/// It exists for comparison and diagnostics only: TimeFault never mutates the
/// host clock, so every mutating method returns `UnsupportedCapability`.
#[derive(Debug, Clone, Default)]
pub struct SystemClock {
    origin: Option<std::time::Instant>,
}

impl SystemClock {
    pub fn new() -> Self {
        Self {
            origin: Some(std::time::Instant::now()),
        }
    }

    fn unsupported() -> TimeFaultError {
        TimeFaultError::unsupported(
            "SystemClock is read-only: TimeFault never modifies the host operating system clock",
        )
    }
}

impl Clock for SystemClock {
    fn wall_now(&self) -> DateTime<Utc> {
        Utc::now()
    }

    fn monotonic_now(&self) -> StdDuration {
        self.origin.map(|o| o.elapsed()).unwrap_or_default()
    }

    fn advance_wall(&self, _d: chrono::Duration) -> Result<()> {
        Err(Self::unsupported())
    }

    fn set_wall(&self, _time: DateTime<Utc>) -> Result<()> {
        Err(Self::unsupported())
    }

    fn advance_monotonic(&self, _d: chrono::Duration) -> Result<()> {
        Err(Self::unsupported())
    }

    fn snapshot(&self) -> ClockSnapshot {
        let wall = self.wall_now();
        let mono = self.monotonic_now();
        ClockSnapshot {
            wall,
            wall_unix_nanos: datetime_to_nanos(wall),
            monotonic: mono,
            monotonic_nanos: mono.as_nanos() as u64,
            rate: 1.0,
            drift_ppm: 0,
            frozen: false,
            seq: 0,
        }
    }
}

/// Helper used by the scheduler: record an externally generated clock event
/// (such as a timer firing) in the audit log without mutating time.
pub fn record_note(clock: &VirtualClock, note: impl Into<String>) {
    clock.record_external(ClockEventKind::Tick, Some(note.into()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn t(y: i32, mo: u32, d: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, mo, d, 0, 0, 0).unwrap()
    }

    #[test]
    fn freeze_keeps_time_constant() {
        let c = VirtualClock::new(t(2027, 1, 1));
        c.freeze();
        c.tick(StdDuration::from_secs(60)).unwrap();
        assert_eq!(c.wall_now(), t(2027, 1, 1));
        assert_eq!(c.monotonic_now(), StdDuration::ZERO);
    }

    #[test]
    fn advance_moves_both_domains() {
        let c = VirtualClock::new(t(2027, 1, 1));
        c.advance_wall(chrono::Duration::minutes(5)).unwrap();
        assert_eq!(c.wall_now(), t(2027, 1, 1) + chrono::Duration::minutes(5));
        assert_eq!(c.monotonic_now(), StdDuration::from_secs(300));
    }

    #[test]
    fn rollback_never_moves_monotonic_backwards() {
        let c = VirtualClock::new(t(2027, 1, 1));
        c.advance_wall(chrono::Duration::hours(1)).unwrap();
        let mono_before = c.monotonic_now();
        c.rewind_wall(chrono::Duration::hours(2)).unwrap();
        assert!(c.wall_now() < t(2027, 1, 1));
        assert_eq_mono(mono_before, c.monotonic_now());
        let hist = c.history();
        assert!(hist.last().unwrap().wall_rolled_back());
    }

    fn assert_eq_mono(a: StdDuration, b: StdDuration) {
        assert_eq!(a, b);
    }

    #[test]
    fn set_wall_to_past_keeps_monotonic() {
        let c = VirtualClock::new(t(2030, 1, 1));
        c.advance_wall(chrono::Duration::seconds(10)).unwrap();
        let mono = c.monotonic_now();
        c.set_wall(t(2020, 1, 1)).unwrap();
        assert_eq!(c.wall_now(), t(2020, 1, 1));
        assert_eq!(c.monotonic_now(), mono);
    }

    #[test]
    fn monotonic_cannot_go_backwards() {
        let c = VirtualClock::new(t(2027, 1, 1));
        let err = c
            .advance_monotonic(chrono::Duration::seconds(-1))
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::Validation);
    }

    #[test]
    fn drift_slows_clock() {
        let c = VirtualClock::new(t(2027, 1, 1));
        c.set_drift_ppm(-100_000).unwrap(); // 10% slow
        c.tick(StdDuration::from_secs(10)).unwrap();
        assert_eq!(c.monotonic_now(), StdDuration::from_secs(9));
        assert_eq!(c.wall_now(), t(2027, 1, 1) + chrono::Duration::seconds(9));
    }

    #[test]
    fn acceleration_rate() {
        let c = VirtualClock::new(t(2027, 1, 1));
        c.set_rate(60.0).unwrap();
        c.tick(StdDuration::from_secs(1)).unwrap();
        assert_eq!(c.monotonic_now(), StdDuration::from_secs(60));
    }

    #[test]
    fn jump_forward_and_back() {
        let c = VirtualClock::new(t(2027, 1, 1));
        c.jump_wall(chrono::Duration::days(365)).unwrap();
        assert_eq!(c.wall_now(), t(2028, 1, 1));
        assert_eq!(c.monotonic_now(), StdDuration::ZERO);
        c.jump_wall(chrono::Duration::days(-730)).unwrap();
        assert_eq!(c.wall_now(), t(2026, 1, 1));
        assert_eq!(c.monotonic_now(), StdDuration::ZERO);
    }

    #[test]
    fn concurrent_access_is_consistent() {
        let c = VirtualClock::new(t(2027, 1, 1));
        let mut handles = Vec::new();
        for _ in 0..8 {
            let c = c.clone();
            handles.push(std::thread::spawn(move || {
                for _ in 0..1000 {
                    c.advance_wall(chrono::Duration::milliseconds(1)).unwrap();
                    let _ = c.wall_now();
                    let _ = c.monotonic_now();
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(c.monotonic_now(), StdDuration::from_secs(8));
        assert_eq!(c.wall_now(), t(2027, 1, 1) + chrono::Duration::seconds(8));
        assert_eq!(c.history().len(), 8000);
    }

    #[test]
    fn system_clock_is_read_only() {
        let c = SystemClock::new();
        let err = c.advance_wall(chrono::Duration::seconds(1)).unwrap_err();
        assert_eq!(err.code, ErrorCode::UnsupportedCapability);
    }

    #[test]
    fn negative_timestamps_round_trip() {
        let dt = Utc.with_ymd_and_hms(1969, 12, 31, 23, 59, 59).unwrap();
        let n = datetime_to_nanos(dt);
        assert_eq!(n, -1_000_000_000);
        assert_eq!(datetime_from_nanos(n), dt);
    }
}
