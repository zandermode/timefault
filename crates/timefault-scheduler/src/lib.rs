//! Scheduler testing: a deterministic virtual timer queue bound explicitly to
//! a clock domain, plus a scheduler simulator that evaluates cron / interval /
//! delayed jobs, retries, timeouts, expiry and deduplication on the virtual
//! timeline.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration as StdDuration;

use chrono::{DateTime, Duration, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use timefault_clock::{
    chrono_to_nanos, datetime_from_nanos, datetime_to_nanos, Clock, VirtualClock,
};
use timefault_core::{ClockDomain, ErrorCode, Result, TimeFaultError};
use timefault_scenario::{
    parse_duration, parse_non_negative_duration, CronExpr, JobSpec, ScheduleSpec, SchedulerConfig,
};

// ---------------------------------------------------------------------------
// Virtual timer queue
// ---------------------------------------------------------------------------

/// Handle to a scheduled virtual timer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TimerId(pub u64);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FiredTimer {
    pub id: TimerId,
    pub label: String,
    pub domain: ClockDomain,
    /// Wall time at which the timer fired.
    pub fired_at: DateTime<Utc>,
    /// Monotonic time at which the timer fired.
    pub fired_monotonic_nanos: u64,
}

#[derive(Debug, Clone)]
struct TimerEntry {
    id: TimerId,
    domain: ClockDomain,
    label: String,
}

/// A deterministic queue of virtual timers.
///
/// Each timer is explicitly bound to either the wall or the monotonic clock
/// domain. Firing a timer advances the clock by the smallest amount needed to
/// reach the earliest pending deadline (real elapsed time moves both domains),
/// which makes firing order fully deterministic: ties break by insertion order.
#[derive(Debug, Default)]
pub struct TimerQueue {
    /// Wall-domain timers keyed by (deadline unix nanos, insertion seq).
    wall: BTreeMap<(i128, u64), TimerEntry>,
    /// Monotonic-domain timers keyed by (deadline monotonic nanos, insertion seq).
    mono: BTreeMap<(i128, u64), TimerEntry>,
    index: std::collections::HashMap<TimerId, (ClockDomain, i128, u64)>,
    next_id: u64,
}

impl TimerQueue {
    pub fn new() -> Self {
        Self::default()
    }

    fn insert(&mut self, domain: ClockDomain, deadline_nanos: i128, label: String) -> TimerId {
        self.next_id += 1;
        let seq = self.next_id;
        let id = TimerId(seq);
        let entry = TimerEntry { id, domain, label };
        match domain {
            ClockDomain::Wall => {
                self.wall.insert((deadline_nanos, seq), entry);
            }
            ClockDomain::Monotonic => {
                self.mono.insert((deadline_nanos, seq), entry);
            }
        }
        self.index.insert(id, (domain, deadline_nanos, seq));
        id
    }

    /// Schedule a timer at an absolute wall-clock deadline.
    pub fn schedule_at_wall(
        &mut self,
        deadline: DateTime<Utc>,
        label: impl Into<String>,
    ) -> TimerId {
        self.insert(
            ClockDomain::Wall,
            datetime_to_nanos(deadline) as i128,
            label.into(),
        )
    }

    /// Schedule a timer to fire after `delay` of wall time.
    pub fn schedule_after_wall(
        &mut self,
        clock: &VirtualClock,
        delay: Duration,
        label: impl Into<String>,
    ) -> TimerId {
        let deadline = datetime_to_nanos(clock.wall_now()) as i128 + chrono_to_nanos(delay) as i128;
        self.insert(ClockDomain::Wall, deadline, label.into())
    }

    /// Schedule a timer at an absolute monotonic deadline (nanoseconds).
    pub fn schedule_at_monotonic(
        &mut self,
        deadline_nanos: u128,
        label: impl Into<String>,
    ) -> TimerId {
        self.insert(ClockDomain::Monotonic, deadline_nanos as i128, label.into())
    }

    /// Schedule a timer to fire after `delay` of monotonic time.
    pub fn schedule_after_monotonic(
        &mut self,
        clock: &VirtualClock,
        delay: Duration,
        label: impl Into<String>,
    ) -> TimerId {
        let now = clock.monotonic_now().as_nanos() as i128;
        self.insert(
            ClockDomain::Monotonic,
            now + chrono_to_nanos(delay) as i128,
            label.into(),
        )
    }

    pub fn cancel(&mut self, id: TimerId) -> bool {
        let Some((domain, deadline, seq)) = self.index.remove(&id) else {
            return false;
        };
        let removed = match domain {
            ClockDomain::Wall => self.wall.remove(&(deadline, seq)),
            ClockDomain::Monotonic => self.mono.remove(&(deadline, seq)),
        };
        removed.is_some()
    }

    pub fn pending(&self) -> usize {
        self.wall.len() + self.mono.len()
    }

    /// Pop and fire the earliest timer, advancing the virtual clock to its
    /// deadline. Timers that are already due fire without moving the clock.
    ///
    /// `O(log n)` per firing: each domain is an ordered map keyed by
    /// `(deadline, insertion_seq)`.
    pub fn fire_next(&mut self, clock: &VirtualClock) -> Option<FiredTimer> {
        let now_wall = datetime_to_nanos(clock.wall_now()) as i128;
        let now_mono = clock.monotonic_now().as_nanos() as i128;

        let wall_candidate = self
            .wall
            .first_key_value()
            .map(|(&(deadline, seq), _)| ((deadline - now_wall).max(0), seq));
        let mono_candidate = self
            .mono
            .first_key_value()
            .map(|(&(deadline, seq), _)| ((deadline - now_mono).max(0), seq));

        // Pick the smallest non-negative delta; ties break by insertion order.
        let (domain, best_delta) = match (wall_candidate, mono_candidate) {
            (None, None) => return None,
            (Some((d, _)), None) => (ClockDomain::Wall, d),
            (None, Some((d, _))) => (ClockDomain::Monotonic, d),
            (Some((wd, ws)), Some((md, ms))) => {
                if wd < md || (wd == md && ws <= ms) {
                    (ClockDomain::Wall, wd)
                } else {
                    (ClockDomain::Monotonic, md)
                }
            }
        };

        let entry = match domain {
            ClockDomain::Wall => {
                let (key, entry) = self.wall.pop_first()?;
                self.index.remove(&entry.id);
                let _ = key;
                entry
            }
            ClockDomain::Monotonic => {
                let (_, entry) = self.mono.pop_first()?;
                self.index.remove(&entry.id);
                entry
            }
        };
        if best_delta > 0 {
            let delta = i64::try_from(best_delta).unwrap_or(i64::MAX);
            let _ = clock.advance_wall(Duration::nanoseconds(delta));
        }
        let snap = clock.snapshot();
        Some(FiredTimer {
            id: entry.id,
            label: entry.label,
            domain: entry.domain,
            fired_at: snap.wall,
            fired_monotonic_nanos: snap.monotonic_nanos,
        })
    }

    /// Fire timers until `max_steps` have fired or the queue is empty.
    pub fn run_all(&mut self, clock: &VirtualClock, max_steps: usize) -> Vec<FiredTimer> {
        let mut out = Vec::new();
        while out.len() < max_steps {
            match self.fire_next(clock) {
                Some(t) => out.push(t),
                None => break,
            }
        }
        out
    }
}

/// A shared, thread-safe handle to a virtual clock.
///
/// This is the Rust adapter primitive: application code receives a `VClock`
/// and reads time from it instead of `std::time` / `chrono::Utc::now`. It never
/// touches the host clock.
#[derive(Debug, Clone)]
pub struct VClock {
    clock: Arc<VirtualClock>,
}

impl VClock {
    pub fn new(clock: Arc<VirtualClock>) -> Self {
        Self { clock }
    }

    pub fn inner(&self) -> &Arc<VirtualClock> {
        &self.clock
    }

    pub fn wall_now(&self) -> DateTime<Utc> {
        self.clock.wall_now()
    }

    pub fn monotonic_now(&self) -> StdDuration {
        timefault_clock::Clock::monotonic_now(&*self.clock)
    }

    pub fn advance(&self, d: Duration) -> Result<()> {
        self.clock.advance_wall(d)
    }

    pub fn advance_monotonic(&self, d: Duration) -> Result<()> {
        self.clock.advance_monotonic(d)
    }

    pub fn rewind(&self, d: Duration) -> Result<()> {
        self.clock.rewind_wall(d)
    }

    pub fn jump(&self, d: Duration) -> Result<()> {
        self.clock.jump_wall(d)
    }

    pub fn freeze(&self) {
        self.clock.freeze()
    }

    pub fn unfreeze(&self) {
        self.clock.unfreeze()
    }

    pub fn set_rate(&self, rate: f64) -> Result<()> {
        self.clock.set_rate(rate)
    }

    pub fn set_drift_ppm(&self, ppm: i64) -> Result<()> {
        self.clock.set_drift_ppm(ppm)
    }

    pub fn tick(&self, real: StdDuration) -> Result<()> {
        self.clock.tick(real)
    }
}

// ---------------------------------------------------------------------------
// Scheduler simulator
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttemptStatus {
    Succeeded,
    Failed,
    TimedOut,
    Expired,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttemptRecord {
    pub job: String,
    pub slot: String,
    pub attempt: u32,
    pub scheduled_at: DateTime<Utc>,
    pub fired_at: DateTime<Utc>,
    pub status: AttemptStatus,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchedulerSummary {
    pub job: String,
    pub executions: u32,
    pub attempts: u32,
    pub expired: u32,
}

#[derive(Debug, Clone)]
struct Pending {
    job_idx: usize,
    slot_key: String,
    scheduled_wall: DateTime<Utc>,
    due_mono_nanos: i128,
    attempt: u32,
    seq: u64,
}

struct JobState {
    spec: JobSpec,
    cron: Option<CronExpr>,
    tz: Tz,
    /// Next interval/delay deadline in monotonic nanos; None when exhausted.
    next_mono: Option<i128>,
    /// High-water mark for cron evaluation (wall time); never moves backwards.
    cron_cursor: DateTime<Utc>,
}

/// Deterministic scheduler simulation over the virtual timeline.
pub struct SchedulerSim {
    jobs: Vec<JobState>,
    pending: Vec<Pending>,
    handled_slots: BTreeSet<(usize, String)>,
    duplicate_slots: u32,
    records: Vec<AttemptRecord>,
    start_wall: DateTime<Utc>,
    seq: u64,
}

impl SchedulerSim {
    pub fn new(config: &SchedulerConfig, env_tz: Tz, start_wall: DateTime<Utc>) -> Result<Self> {
        let mut jobs = Vec::new();
        for spec in &config.jobs {
            let (cron, tz, next_mono) = match &spec.schedule {
                ScheduleSpec::Cron { expr, timezone } => {
                    let c = CronExpr::parse(expr)
                        .map_err(|e| TimeFaultError::new(ErrorCode::Validation, e))?;
                    let tz: Tz = timezone.parse().map_err(|_| {
                        TimeFaultError::new(
                            ErrorCode::Validation,
                            format!("unknown timezone `{timezone}`"),
                        )
                    })?;
                    (Some(c), tz, None)
                }
                ScheduleSpec::Interval { every } => {
                    let d = parse_duration(every)?;
                    (None, env_tz, Some(chrono_to_nanos(d) as i128))
                }
                ScheduleSpec::Delay { delay } => {
                    let d = parse_non_negative_duration(delay)?;
                    (None, env_tz, Some(chrono_to_nanos(d) as i128))
                }
            };
            jobs.push(JobState {
                spec: spec.clone(),
                cron,
                tz,
                next_mono,
                cron_cursor: start_wall,
            });
        }
        Ok(Self {
            jobs,
            pending: Vec::new(),
            handled_slots: BTreeSet::new(),
            duplicate_slots: 0,
            records: Vec::new(),
            start_wall,
            seq: 0,
        })
    }

    /// Advance the simulation to `(now_wall, now_mono)`, firing every event
    /// that became due. Safe to call with wall time moving backwards: internal
    /// cursors are high-water marks and monotonic time never decreases.
    pub fn advance_to(&mut self, now_wall: DateTime<Utc>, now_mono: StdDuration) {
        let now_mono_nanos = now_mono.as_nanos() as i128;

        // First advance cron high-water cursors and create slots crossed.
        for idx in 0..self.jobs.len() {
            let Some(cron) = self.jobs[idx].cron.clone() else {
                continue;
            };
            let cursor = self.jobs[idx].cron_cursor;
            if now_wall > cursor {
                let occurrences =
                    cron.occurrences_between(self.jobs[idx].tz, cursor, now_wall, 100_000);
                for occ in occurrences {
                    let delta_ns = (now_wall - occ).num_nanoseconds().unwrap_or(0).max(0) as i128;
                    let due = now_mono_nanos - delta_ns;
                    self.seq += 1;
                    self.pending.push(Pending {
                        job_idx: idx,
                        slot_key: format!("cron:{}", occ.timestamp()),
                        scheduled_wall: occ,
                        due_mono_nanos: due.max(0),
                        attempt: 1,
                        seq: self.seq,
                    });
                }
                self.jobs[idx].cron_cursor = now_wall;
            }
        }

        // Create interval / delay slots due on the monotonic timeline.
        for idx in 0..self.jobs.len() {
            let mut guard = 0;
            while let Some(due) = self.jobs[idx].next_mono {
                if due > now_mono_nanos || guard > 100_000 {
                    break;
                }
                guard += 1;
                let slot_key = format!("mono:{due}");
                // Nominal wall time of the slot: scenario start + monotonic offset.
                let scheduled_wall = self.start_wall + Duration::nanoseconds(due as i64);
                self.seq += 1;
                self.pending.push(Pending {
                    job_idx: idx,
                    slot_key,
                    scheduled_wall,
                    due_mono_nanos: due,
                    attempt: 1,
                    seq: self.seq,
                });
                match &self.jobs[idx].spec.schedule {
                    ScheduleSpec::Interval { every } => {
                        let step =
                            chrono_to_nanos(parse_duration(every).unwrap_or_default()) as i128;
                        self.jobs[idx].next_mono = if step > 0 { Some(due + step) } else { None };
                    }
                    _ => self.jobs[idx].next_mono = None,
                }
            }
        }

        // Process pending events in (due_mono, seq) order.
        loop {
            let next_idx = self
                .pending
                .iter()
                .enumerate()
                .filter(|(_, p)| p.due_mono_nanos <= now_mono_nanos)
                .min_by_key(|(_, p)| (p.due_mono_nanos, p.seq))
                .map(|(i, _)| i);
            let Some(i) = next_idx else { break };
            let ev = self.pending.remove(i);
            self.process_event(ev, now_wall, now_mono_nanos);
        }
    }

    fn process_event(&mut self, ev: Pending, now_wall: DateTime<Utc>, now_mono_nanos: i128) {
        let job = self.jobs[ev.job_idx].spec.clone();
        let key = (ev.job_idx, ev.slot_key.clone());
        if ev.attempt == 1 && self.handled_slots.contains(&key) {
            self.duplicate_slots += 1;
            return;
        }
        if ev.attempt == 1 {
            self.handled_slots.insert(key);
        }
        // Actual fire time on the virtual wall timeline.
        let behind = (now_mono_nanos - ev.due_mono_nanos).max(0) as i64;
        let fired_at = datetime_from_nanos(datetime_to_nanos(now_wall).saturating_sub(behind));

        // Expiry check on first attempt.
        if ev.attempt == 1 {
            if let Some(exp) = &job.expire_after {
                let limit = chrono_to_nanos(parse_duration(exp).unwrap_or_default()) as i128;
                let lateness = (fired_at - ev.scheduled_wall)
                    .num_nanoseconds()
                    .unwrap_or(0) as i128;
                if lateness > limit {
                    self.records.push(AttemptRecord {
                        job: job.id.clone(),
                        slot: ev.slot_key.clone(),
                        attempt: ev.attempt,
                        scheduled_at: ev.scheduled_wall,
                        fired_at,
                        status: AttemptStatus::Expired,
                        detail: format!(
                            "late by {} (expire_after {exp})",
                            timefault_scenario::format_nanos(lateness as i64)
                        ),
                    });
                    return;
                }
            }
        }

        let timed_out = match (&job.duration, &job.timeout) {
            (Some(d), Some(t)) => {
                let dn = chrono_to_nanos(parse_duration(d).unwrap_or_default());
                let tn = chrono_to_nanos(parse_duration(t).unwrap_or_default());
                dn > tn
            }
            _ => false,
        };
        let injected_failure = ev.attempt <= job.fail_first;

        if timed_out {
            self.records.push(AttemptRecord {
                job: job.id.clone(),
                slot: ev.slot_key.clone(),
                attempt: ev.attempt,
                scheduled_at: ev.scheduled_wall,
                fired_at,
                status: AttemptStatus::TimedOut,
                detail: "execution exceeded timeout".into(),
            });
            self.schedule_retry(&ev, &job);
        } else if injected_failure {
            self.records.push(AttemptRecord {
                job: job.id.clone(),
                slot: ev.slot_key.clone(),
                attempt: ev.attempt,
                scheduled_at: ev.scheduled_wall,
                fired_at,
                status: AttemptStatus::Failed,
                detail: "injected failure (fail_first)".into(),
            });
            self.schedule_retry(&ev, &job);
        } else {
            self.records.push(AttemptRecord {
                job: job.id.clone(),
                slot: ev.slot_key.clone(),
                attempt: ev.attempt,
                scheduled_at: ev.scheduled_wall,
                fired_at,
                status: AttemptStatus::Succeeded,
                detail: "ok".into(),
            });
        }
    }

    fn schedule_retry(&mut self, ev: &Pending, job: &JobSpec) {
        let retries_done = ev.attempt.saturating_sub(1);
        if retries_done >= job.retries {
            return;
        }
        let delay = job
            .retry_delay
            .as_deref()
            .and_then(|s| parse_duration(s).ok())
            .map(chrono_to_nanos)
            .unwrap_or(0);
        self.seq += 1;
        self.pending.push(Pending {
            job_idx: ev.job_idx,
            slot_key: ev.slot_key.clone(),
            scheduled_wall: ev.scheduled_wall,
            due_mono_nanos: ev.due_mono_nanos + delay as i128,
            attempt: ev.attempt + 1,
            seq: self.seq,
        });
    }

    pub fn executions(&self, job: &str) -> u32 {
        self.records
            .iter()
            .filter(|r| r.job == job && r.status == AttemptStatus::Succeeded)
            .count() as u32
    }

    pub fn attempts(&self, job: &str) -> u32 {
        self.records.iter().filter(|r| r.job == job).count() as u32
    }

    pub fn duplicate_slots(&self) -> u32 {
        self.duplicate_slots
    }

    pub fn records(&self) -> &[AttemptRecord] {
        &self.records
    }

    pub fn summaries(&self) -> BTreeMap<String, SchedulerSummary> {
        let mut map: BTreeMap<String, SchedulerSummary> = BTreeMap::new();
        for job in &self.jobs {
            map.insert(
                job.spec.id.clone(),
                SchedulerSummary {
                    job: job.spec.id.clone(),
                    executions: self.executions(&job.spec.id),
                    attempts: self.attempts(&job.spec.id),
                    expired: self
                        .records
                        .iter()
                        .filter(|r| r.job == job.spec.id && r.status == AttemptStatus::Expired)
                        .count() as u32,
                },
            );
        }
        map
    }

    pub fn start_wall(&self) -> DateTime<Utc> {
        self.start_wall
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn start() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2027, 1, 1, 0, 0, 0).unwrap()
    }

    #[test]
    fn wall_timer_fires_at_deadline() {
        let clock = VirtualClock::new(start());
        let mut q = TimerQueue::new();
        q.schedule_after_wall(&clock, Duration::minutes(5), "five-min");
        let fired = q.fire_next(&clock).unwrap();
        assert_eq!(fired.label, "five-min");
        assert_eq!(fired.fired_at, start() + Duration::minutes(5));
        assert_eq!(fired.fired_monotonic_nanos, 300_000_000_000);
        assert!(q.fire_next(&clock).is_none());
    }

    #[test]
    fn rollback_does_not_fire_wall_timer_early() {
        let clock = VirtualClock::new(start());
        let mut q = TimerQueue::new();
        q.schedule_at_wall(start() + Duration::minutes(10), "at-10m");
        // Roll wall time back one hour: the wall deadline is now 70 minutes away.
        clock.rewind_wall(Duration::hours(1)).unwrap();
        let fired = q.fire_next(&clock).unwrap();
        assert_eq!(fired.fired_at, start() + Duration::minutes(10));
        assert_eq!(fired.fired_monotonic_nanos, 70 * 60 * 1_000_000_000);
    }

    #[test]
    fn monotonic_timer_is_immune_to_wall_jumps() {
        let clock = VirtualClock::new(start());
        let mut q = TimerQueue::new();
        q.schedule_after_monotonic(&clock, Duration::seconds(30), "mono-30s");
        clock.jump_wall(Duration::days(365)).unwrap();
        let fired = q.fire_next(&clock).unwrap();
        assert_eq!(fired.label, "mono-30s");
        assert_eq!(fired.fired_monotonic_nanos, 30_000_000_000);
        // Wall time kept the 365-day jump and then advanced 30 seconds.
        assert_eq!(
            fired.fired_at,
            start() + Duration::days(365) + Duration::seconds(30)
        );
    }

    #[test]
    fn ties_break_by_insertion_order() {
        let clock = VirtualClock::new(start());
        let mut q = TimerQueue::new();
        q.schedule_after_wall(&clock, Duration::minutes(1), "first");
        q.schedule_after_wall(&clock, Duration::minutes(1), "second");
        q.schedule_after_wall(&clock, Duration::minutes(1), "third");
        let fired = q.run_all(&clock, 10);
        let labels: Vec<&str> = fired.iter().map(|f| f.label.as_str()).collect();
        assert_eq!(labels, vec!["first", "second", "third"]);
    }

    #[test]
    fn cross_domain_ordering_is_deterministic() {
        let clock = VirtualClock::new(start());
        let mut q = TimerQueue::new();
        q.schedule_after_monotonic(&clock, Duration::minutes(5), "mono-5m");
        q.schedule_after_wall(&clock, Duration::minutes(2), "wall-2m");
        q.schedule_after_monotonic(&clock, Duration::minutes(1), "mono-1m");
        let fired = q.run_all(&clock, 10);
        let labels: Vec<&str> = fired.iter().map(|f| f.label.as_str()).collect();
        assert_eq!(labels, vec!["mono-1m", "wall-2m", "mono-5m"]);
    }

    #[test]
    fn cancel_removes_timer() {
        let clock = VirtualClock::new(start());
        let mut q = TimerQueue::new();
        let id = q.schedule_after_wall(&clock, Duration::minutes(1), "cancel-me");
        assert!(q.cancel(id));
        assert!(!q.cancel(id));
        assert!(q.fire_next(&clock).is_none());
        assert_eq!(clock.monotonic_now(), StdDuration::ZERO);
    }

    #[test]
    fn already_due_timers_fire_without_moving_clock() {
        let clock = VirtualClock::new(start());
        let mut q = TimerQueue::new();
        q.schedule_at_wall(start() - Duration::minutes(1), "past-due");
        let fired = q.fire_next(&clock).unwrap();
        assert_eq!(fired.fired_at, start());
        assert_eq!(fired.fired_monotonic_nanos, 0);
    }

    #[test]
    fn run_all_respects_step_cap() {
        let clock = VirtualClock::new(start());
        let mut q = TimerQueue::new();
        for i in 0..10 {
            q.schedule_after_monotonic(&clock, Duration::seconds(i + 1), format!("t{i}"));
        }
        let fired = q.run_all(&clock, 3);
        assert_eq!(fired.len(), 3);
        assert_eq!(q.pending(), 7);
    }

    #[test]
    fn scheduler_sim_is_deterministic() {
        let yaml = include_str!("../../../scenarios/scheduler/scheduler-retry.yaml");
        let doc: timefault_scenario::ScenarioDocument =
            timefault_scenario::parse_scenario(yaml).unwrap();
        let cfg = doc.scheduler.clone().unwrap();
        let tz: Tz = "America/New_York".parse().unwrap();
        let start = Utc.with_ymd_and_hms(2027, 3, 14, 6, 0, 0).unwrap();
        let run = || {
            let mut sim = SchedulerSim::new(&cfg, tz, start).unwrap();
            sim.advance_to(
                Utc.with_ymd_and_hms(2027, 3, 14, 7, 2, 0).unwrap(),
                StdDuration::from_secs(62 * 60),
            );
            sim.advance_to(
                Utc.with_ymd_and_hms(2027, 3, 15, 6, 0, 0).unwrap(),
                StdDuration::from_secs(25 * 3600),
            );
            (
                sim.executions("sync"),
                sim.attempts("sync"),
                sim.executions("nightly"),
                sim.duplicate_slots(),
            )
        };
        let a = run();
        let b = run();
        assert_eq!(a, b);
        assert_eq!(a, (1, 3, 1, 0));
    }

    #[test]
    fn expired_job_is_skipped() {
        let cfg = SchedulerConfig {
            enabled: true,
            jobs: vec![JobSpec {
                id: "late".into(),
                description: None,
                schedule: ScheduleSpec::Delay { delay: "1m".into() },
                retries: 0,
                retry_delay: None,
                fail_first: 0,
                expire_after: Some("10s".into()),
                duration: None,
                timeout: None,
            }],
        };
        let mut sim = SchedulerSim::new(&cfg, Tz::UTC, start()).unwrap();
        // Wall time is behind the monotonic slot: the job fires 60s late and expires.
        sim.advance_to(start() + Duration::seconds(120), StdDuration::from_secs(60));
        // Note: scheduled wall = start + 60s, fired_at = start + 120s => late by 60s > 10s.
        assert_eq!(sim.executions("late"), 0);
        assert_eq!(sim.records().len(), 1);
        assert_eq!(sim.records()[0].status, AttemptStatus::Expired);
    }

    #[test]
    fn timeout_attempt_is_retried() {
        let cfg = SchedulerConfig {
            enabled: true,
            jobs: vec![JobSpec {
                id: "slow".into(),
                description: None,
                schedule: ScheduleSpec::Delay { delay: "0s".into() },
                retries: 1,
                retry_delay: Some("5s".into()),
                fail_first: 0,
                expire_after: None,
                duration: Some("30s".into()),
                timeout: Some("10s".into()),
            }],
        };
        let mut_sim = SchedulerSim::new(&cfg, Tz::UTC, start());
        let mut sim = mut_sim.unwrap();
        sim.advance_to(start() + Duration::seconds(10), StdDuration::from_secs(10));
        assert_eq!(sim.attempts("slow"), 2);
        assert_eq!(sim.executions("slow"), 0);
        assert_eq!(sim.records()[0].status, AttemptStatus::TimedOut);
    }
}
