//! Run record (result protocol): the single report format shared by every
//! adapter, exporter and replay.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use timefault_clock::ClockEvent;
use timefault_core::Capability;
pub use timefault_distributed::{MessageRecord, MessageStatus, NodeSnapshot};
use timefault_runtime::CommandOutcome;
use timefault_scheduler::{AttemptRecord, SchedulerSummary};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Passed,
    Failed,
    /// A required capability is not supported by the selected adapter.
    Unsupported,
    /// The engine could not complete the run (I/O, process spawn error).
    Error,
}

impl RunStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            RunStatus::Passed => "passed",
            RunStatus::Failed => "failed",
            RunStatus::Unsupported => "unsupported",
            RunStatus::Error => "error",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScenarioRef {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub category: String,
    pub version: String,
    pub tags: Vec<String>,
    pub seed: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvironmentInfo {
    pub timezone: String,
    pub start: String,
    pub monotonic_start_nanos: u64,
    pub tzdata_source: String,
    pub host_os: String,
    pub host_arch: String,
    pub tool_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdapterInfo {
    pub id: String,
    pub version: String,
    pub status: String,
    pub required_capabilities: Vec<Capability>,
    pub supported_capabilities: Vec<Capability>,
    pub missing_capabilities: Vec<Capability>,
    pub limitations: Vec<String>,
    pub command: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventRecord {
    pub seq: u32,
    pub step: Option<String>,
    pub at_wall: DateTime<Utc>,
    pub at_monotonic_nanos: u64,
    /// Event kind: `scenario_start`, `step_advance`, `wall_advance`, `wall_rewind`,
    /// `wall_jump`, `wall_set`, `freeze`, `unfreeze`, `rate`, `drift`, `tick`,
    /// `ntp_offset`, `ntp_sync_delay`, `monotonic_advance`, `cluster`, `assertion`,
    /// `command`, `command_exit`, `scenario_end`.
    pub kind: String,
    pub detail: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssertionResult {
    pub assertion_type: String,
    pub passed: bool,
    pub expected: String,
    pub actual: String,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepResult {
    pub index: usize,
    pub id: String,
    pub description: Option<String>,
    pub after_nanos: i64,
    pub elapsed_nanos: i64,
    pub wall_before: DateTime<Utc>,
    pub wall_after: DateTime<Utc>,
    pub monotonic_before_nanos: u64,
    pub monotonic_after_nanos: u64,
    pub assertions: Vec<AssertionResult>,
    pub passed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchedulerReport {
    pub summaries: BTreeMap<String, SchedulerSummary>,
    pub records: Vec<AttemptRecord>,
    pub duplicate_slots: u32,
}

/// Final state of the multi-node cluster simulation, when the scenario
/// defines a `cluster`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClusterReport {
    pub nodes: Vec<NodeSnapshot>,
    /// Simulated messages in send order.
    #[serde(default)]
    pub messages: Vec<MessageRecord>,
    /// Active partition groups at the end of the run (empty when healed).
    #[serde(default)]
    pub partitions: Vec<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunRecord {
    pub schema_version: String,
    pub run_id: String,
    pub tool_version: String,
    pub status: RunStatus,
    pub scenario: ScenarioRef,
    pub environment: EnvironmentInfo,
    pub adapter: AdapterInfo,
    pub started_at: DateTime<Utc>,
    pub duration_ms: u128,
    pub virtual_duration_nanos: i64,
    pub events: Vec<EventRecord>,
    pub steps: Vec<StepResult>,
    pub clock_history: Vec<ClockEvent>,
    pub scheduler: Option<SchedulerReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cluster: Option<ClusterReport>,
    pub command: Option<CommandOutcome>,
    pub failure_step: Option<String>,
    pub error: Option<String>,
    pub reproduce_command: String,
    pub event_digest: String,
}

impl RunRecord {
    pub fn passed(&self) -> bool {
        self.status == RunStatus::Passed
    }

    pub fn failed_assertions(&self) -> usize {
        self.steps
            .iter()
            .flat_map(|s| s.assertions.iter())
            .filter(|a| !a.passed)
            .count()
    }

    pub fn total_assertions(&self) -> usize {
        self.steps.iter().map(|s| s.assertions.len()).sum()
    }

    /// Deterministic digest of the time event stream (used by replay).
    pub fn compute_event_digest(events: &[EventRecord]) -> String {
        use sha2::{Digest, Sha256};
        let canonical: Vec<serde_json::Value> = events
            .iter()
            .map(|e| {
                serde_json::json!({
                    "seq": e.seq,
                    "step": e.step,
                    "at_wall": e.at_wall.to_rfc3339(),
                    "at_monotonic_nanos": e.at_monotonic_nanos,
                    "kind": e.kind,
                    "detail": e.detail,
                })
            })
            .collect();
        let bytes = serde_json::to_vec(&canonical).unwrap_or_default();
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let out = hasher.finalize();
        out.iter().map(|b| format!("{b:02x}")).collect()
    }
}
