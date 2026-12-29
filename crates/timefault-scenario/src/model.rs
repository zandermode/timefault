//! Scenario document model (schema version 1.0).

use std::fmt;

use serde::{Deserialize, Serialize};
use timefault_core::Capability;

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ScenarioDocument {
    pub schema_version: String,
    pub scenario: ScenarioMeta,
    pub environment: Environment,
    #[serde(default)]
    pub clock: ClockConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduler: Option<SchedulerConfig>,
    /// Optional multi-node clock simulation (per-node skew, drift, NTP sync).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cluster: Option<ClusterConfig>,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ScenarioMeta {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub category: Category,
    #[serde(default = "default_scenario_version")]
    pub version: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Capabilities the runtime adapter must support for this scenario to run.
    #[serde(default)]
    pub runtime_requirements: Vec<Capability>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
}

fn default_scenario_version() -> String {
    "1.0.0".to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Calendar,
    Timezone,
    Clock,
    Scheduler,
    Distributed,
    Security,
    System,
}

impl Category {
    pub fn as_str(&self) -> &'static str {
        match self {
            Category::Calendar => "calendar",
            Category::Timezone => "timezone",
            Category::Clock => "clock",
            Category::Scheduler => "scheduler",
            Category::Distributed => "distributed",
            Category::Security => "security",
            Category::System => "system",
        }
    }
}

impl fmt::Display for Category {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Environment {
    /// IANA timezone name, e.g. `America/New_York`.
    pub timezone: String,
    /// Initial wall-clock instant, RFC 3339 with offset.
    pub start: String,
    /// Optional initial monotonic value, e.g. `"1h"`. Defaults to zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monotonic_start: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ClockMode {
    #[default]
    Virtual,
    System,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct ClockConfig {
    #[serde(default)]
    pub wall_clock: ClockMode,
    #[serde(default)]
    pub monotonic_clock: ClockMode,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Step {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Virtual time elapsed since the previous step (or scenario start).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall_clock: Option<WallAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monotonic_clock: Option<MonoAction>,
    /// Optional multi-node cluster action (requires a top-level `cluster`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cluster: Option<ClusterAction>,
    #[serde(default)]
    pub assertions: Vec<Assertion>,
}

/// Multi-node clock simulation configuration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ClusterConfig {
    pub nodes: Vec<NodeSpec>,
}

fn default_rate() -> f64 {
    1.0
}

/// One node of a simulated cluster. Each node has its own virtual wall and
/// monotonic clock; skew is measured against the cluster's true time.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NodeSpec {
    pub id: String,
    /// Initial wall offset relative to true time (signed duration, e.g. `500ms`, `-2s`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<String>,
    /// Persistent drift in parts per million.
    #[serde(default)]
    pub drift_ppm: i64,
    /// Rate multiplier for real elapsed time (1.0 = real time).
    #[serde(default = "default_rate")]
    pub rate: f64,
}

/// Per-node cluster actions.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ClusterAction {
    /// Instantaneous signed wall jump on one node; monotonic is untouched.
    Jump {
        node: String,
        duration: String,
    },
    /// Simulated NTP step: set the node's wall clock (or all nodes when
    /// `node` is omitted) to true time. Monotonic clocks are untouched.
    NtpSync {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<String>,
    },
    /// Change a node's persistent drift.
    Drift {
        node: String,
        drift_ppm: i64,
    },
    /// Change a node's rate multiplier.
    Rate {
        node: String,
        rate: f64,
    },
    /// Freeze a node (its clock stops advancing during real-time advances).
    Freeze {
        node: String,
    },
    Unfreeze {
        node: String,
    },
    /// Split the network into groups. Nodes in the same group can exchange
    /// messages; messages between different groups are dropped. Every
    /// cluster node must appear in exactly one group.
    Partition {
        groups: Vec<Vec<String>>,
    },
    /// Remove any active network partition (all nodes can reach each other).
    Heal,
    /// Send a message from one node to another. The message is delivered at
    /// the destination once `delay` (default zero) of true time elapses, if
    /// the endpoints are connected at that moment; otherwise it is dropped.
    Send {
        #[serde(rename = "from")]
        from: String,
        to: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delay: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        payload: Option<String>,
    },
}

/// Wall-clock fault injection actions.
///
/// All actions are virtual: they mutate the process-level virtual clock only
/// and never touch the host operating system clock or NTP configuration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum WallAction {
    /// Advance wall and monotonic together (real elapsed time).
    Advance {
        duration: String,
    },
    /// Move wall time backwards; monotonic is untouched.
    Rewind {
        duration: String,
    },
    /// Instantaneous signed jump of wall time; monotonic is untouched.
    Jump {
        duration: String,
    },
    /// Set wall time to an absolute RFC 3339 instant; monotonic is untouched.
    Set {
        to: String,
    },
    /// Stop time from progressing on `tick`/real-time elapse.
    Freeze,
    Unfreeze,
    /// Scale the rate of time (1.0 = real time).
    Rate {
        rate: f64,
    },
    /// Persistent drift in parts per million.
    Drift {
        drift_ppm: i64,
    },
    /// Let `real` host time elapse; scaled by rate + drift, skipped if frozen.
    Tick {
        real: String,
    },
    /// Simulated NTP offset correction: an instantaneous wall jump.
    NtpOffset {
        offset: String,
    },
    /// Simulated NTP synchronization delay: monotonic advances, wall does not.
    SyncDelay {
        duration: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum MonoAction {
    Advance { duration: String },
    Freeze,
    Unfreeze,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResolutionKind {
    Unique,
    Ambiguous,
    Nonexistent,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Assertion {
    /// The local wall time at the current instant exists in the timezone.
    LocalTimeValid {
        #[serde(default)]
        timezone: Option<String>,
        #[serde(default)]
        local: Option<String>,
    },
    /// Local wall time (in the environment timezone) equals `expected`.
    LocalTime { expected: String },
    /// Local wall time in `timezone` equals `expected`.
    LocalTimeIs { timezone: String, expected: String },
    /// UTC offset of the environment (or given) timezone at the current instant.
    TimezoneOffset {
        expected: String,
        #[serde(default)]
        timezone: Option<String>,
    },
    /// Current wall time as UTC equals `expected` (RFC 3339).
    UtcTime { expected: String },
    /// Current Unix timestamp in seconds.
    UnixTimestamp { expected: i64 },
    /// Current wall time is representable as a 32-bit signed Unix timestamp.
    #[serde(rename = "unix_timestamp_fits_32_bit_signed")]
    UnixTimestampFits32BitSigned,
    /// Current wall time overflows a 32-bit signed Unix timestamp.
    #[serde(rename = "unix_timestamp_overflows_32_bit_signed")]
    UnixTimestampOverflows32BitSigned,
    /// Weekday name of the current local date (e.g. `Monday`).
    Weekday { expected: String },
    /// Leap-year status of the current local year.
    IsLeapYear { expected: bool },
    /// Number of days in the current local month.
    DaysInMonth { expected: u32 },
    /// Resolution kind of a local datetime in a timezone.
    LocalResolution {
        local: String,
        expected: ResolutionKind,
        #[serde(default)]
        timezone: Option<String>,
    },
    /// The monotonic clock never decreased across the recorded history.
    MonotonicNonDecreasing,
    /// Current monotonic clock equals `expected`.
    MonotonicEquals { expected: String },
    /// Current monotonic clock is at least `expected`.
    MonotonicAtLeast { expected: String },
    /// Current wall time is strictly before `expected`.
    WallBefore { expected: String },
    /// Current wall time is strictly after `expected`.
    WallAfter { expected: String },
    /// Freeze state of the virtual clock.
    ClockFrozen { expected: bool },
    /// Current wall-clock rate multiplier.
    RateEquals { expected: f64 },
    /// Current drift in ppm.
    DriftEquals { drift_ppm: i64 },
    /// Number of successful executions of a simulated scheduler job.
    SchedulerExecutions { job: String, expected: u32 },
    /// Number of attempts (including failures) of a simulated job.
    SchedulerAttempts { job: String, expected: u32 },
    /// No scheduled slot executed more than once (e.g. after a rollback).
    SchedulerNoDuplicates {
        #[serde(default)]
        job: Option<String>,
    },
    /// Upper bound on executions of a job.
    SchedulerMaxExecutions { job: String, max: u32 },
    /// Wall time of a cluster node equals `expected` (RFC 3339).
    NodeWall { node: String, expected: String },
    /// Absolute skew of a cluster node (node wall minus true time) is at most `max`.
    NodeSkewAtMost { node: String, max: String },
    /// Signed skew of a cluster node is at least `min` (e.g. `-2s`).
    NodeSkewAtLeast { node: String, min: String },
    /// Absolute skew of every cluster node is at most `max`.
    ClusterMaxSkewAtMost { max: String },
    /// Number of cluster messages delivered so far.
    MessagesDelivered { expected: u32 },
    /// Number of cluster messages dropped (blocked by a partition).
    MessagesDropped { expected: u32 },
    /// Number of cluster messages still in flight (not yet due).
    MessagesPending { expected: u32 },
}

/// Simulated scheduler configuration (evaluated deterministically on the
/// virtual timeline; no real threads or OS timers are involved).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SchedulerConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub jobs: Vec<JobSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct JobSpec {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub schedule: ScheduleSpec,
    /// How many retries after a failed attempt (total attempts = 1 + retries).
    #[serde(default)]
    pub retries: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_delay: Option<String>,
    /// Deterministic failure injection: the first N attempts fail.
    #[serde(default)]
    pub fail_first: u32,
    /// Jobs older than this at fire time are skipped as expired.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expire_after: Option<String>,
    /// Simulated execution time; an attempt exceeding `timeout` is a timeout failure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ScheduleSpec {
    /// 5-field cron expression evaluated in `timezone` (defaults to environment).
    Cron {
        expr: String,
        #[serde(default = "default_timezone")]
        timezone: String,
    },
    /// Fixed interval in the monotonic domain starting at scenario start.
    Interval { every: String },
    /// One-shot delayed job, `delay` after scenario start (monotonic domain).
    Delay { delay: String },
}

fn default_timezone() -> String {
    "UTC".to_string()
}
