//! Compare two recorded runs.
//!
//! The comparison is purely over recorded data: run status, scenario
//! identity, event stream (digest plus element-wise diff), assertions, clock
//! history and the final cluster state (node skew, messages, partitions). It
//! does not re-execute anything, so it works on runs produced by different
//! adapters, on different machines or at different times.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use timefault_runner::{AssertionResult, ClusterReport, EventRecord, RunRecord, StepResult};

/// One side of a comparison.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompareSide {
    pub run_id: String,
    pub scenario_id: String,
    pub status: String,
    pub adapter: String,
    pub event_digest: String,
    pub events: usize,
    pub assertions_total: usize,
    pub assertions_failed: usize,
    pub virtual_duration_nanos: i64,
}

impl CompareSide {
    fn from_record(rec: &RunRecord) -> Self {
        Self {
            run_id: rec.run_id.clone(),
            scenario_id: rec.scenario.id.clone(),
            status: rec.status.as_str().to_string(),
            adapter: rec.adapter.id.clone(),
            event_digest: rec.event_digest.clone(),
            events: rec.events.len(),
            assertions_total: rec.total_assertions(),
            assertions_failed: rec.failed_assertions(),
            virtual_duration_nanos: rec.virtual_duration_nanos,
        }
    }
}

/// One differing (or missing) event in the two streams.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventDifference {
    pub seq: u32,
    pub step: Option<String>,
    pub kind: String,
    /// `only_in_a`, `only_in_b` or `changed`.
    pub change: String,
    /// Field-level differences, e.g. `at_wall: 2027-… -> 2027-…`.
    pub differences: Vec<String>,
    pub a: Option<EventRecord>,
    pub b: Option<EventRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventDiff {
    pub a_events: usize,
    pub b_events: usize,
    pub digest_match: bool,
    /// Number of events that are identical in both streams.
    pub same: usize,
    pub differences: Vec<EventDifference>,
}

/// One differing (or missing) assertion, keyed by step id and position.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssertionDifference {
    pub step: String,
    pub index: usize,
    pub assertion_type: String,
    /// `only_in_a`, `only_in_b`, `changed` or `same`.
    pub change: String,
    pub differences: Vec<String>,
    pub a: Option<AssertionResult>,
    pub b: Option<AssertionResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssertionDiff {
    pub a_total: usize,
    pub b_total: usize,
    pub same: usize,
    /// Assertions that changed between the runs (passed, expected, actual or
    /// message differ), appeared or disappeared.
    pub differences: Vec<AssertionDifference>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClockDiff {
    pub a_events: usize,
    pub b_events: usize,
    pub match_all: bool,
    /// Index of the first differing clock event, when they diverge.
    pub first_mismatch: Option<usize>,
}

/// Message counts of one side of a cluster report.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MessageCounts {
    pub delivered: u32,
    pub dropped: u32,
    pub pending: u32,
    pub total: u32,
}

impl MessageCounts {
    fn from_cluster(c: &ClusterReport) -> Self {
        let mut delivered = 0;
        let mut dropped = 0;
        let mut pending = 0;
        for m in &c.messages {
            match m.status {
                timefault_runner::MessageStatus::Delivered => delivered += 1,
                timefault_runner::MessageStatus::Dropped => dropped += 1,
                timefault_runner::MessageStatus::Pending => pending += 1,
            }
        }
        Self {
            delivered,
            dropped,
            pending,
            total: c.messages.len() as u32,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NodeDiff {
    pub node: String,
    pub a_wall: Option<DateTime<Utc>>,
    pub b_wall: Option<DateTime<Utc>>,
    pub a_skew_nanos: Option<i64>,
    pub b_skew_nanos: Option<i64>,
    /// `b.skew - a.skew` when the node exists in both runs.
    pub skew_delta_nanos: Option<i64>,
    pub a_frozen: Option<bool>,
    pub b_frozen: Option<bool>,
}

impl NodeDiff {
    fn changed(&self) -> bool {
        self.a_wall != self.b_wall
            || self.a_skew_nanos != self.b_skew_nanos
            || self.a_frozen != self.b_frozen
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClusterDiff {
    pub nodes: Vec<NodeDiff>,
    pub a_messages: MessageCounts,
    pub b_messages: MessageCounts,
    pub messages_changed: bool,
    pub a_partitions: Vec<Vec<String>>,
    pub b_partitions: Vec<Vec<String>>,
}

impl ClusterDiff {
    fn identical(&self) -> bool {
        self.nodes.iter().all(|n| !n.changed())
            && !self.messages_changed
            && self.a_partitions == self.b_partitions
    }
}

/// Full comparison of two runs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunComparison {
    pub a: CompareSide,
    pub b: CompareSide,
    pub same_scenario: bool,
    pub status_changed: bool,
    pub events: EventDiff,
    pub assertions: AssertionDiff,
    pub clock: ClockDiff,
    pub cluster: Option<ClusterDiff>,
    /// True when status, scenario, event stream, assertions, clock history
    /// and cluster state are all identical.
    pub identical: bool,
    /// One-line human summary.
    pub summary: String,
}

/// Compare two run records.
pub fn compare_records(a: &RunRecord, b: &RunRecord) -> RunComparison {
    let side_a = CompareSide::from_record(a);
    let side_b = CompareSide::from_record(b);
    let same_scenario = a.scenario.id == b.scenario.id;
    let status_changed = a.status != b.status;

    let events = diff_events(&a.events, &b.events, a.event_digest == b.event_digest);
    let assertions = diff_assertions(&a.steps, &b.steps);
    let clock = diff_clock(a, b);

    let cluster = match (&a.cluster, &b.cluster) {
        (None, None) => None,
        (Some(ca), Some(cb)) => Some(diff_cluster(ca, cb)),
        (Some(ca), None) => Some(diff_cluster(ca, &empty_cluster())),
        (None, Some(cb)) => Some(diff_cluster(&empty_cluster(), cb)),
    };

    let cluster_same = cluster.as_ref().map(|c| c.identical()).unwrap_or(true);
    let identical = !status_changed
        && same_scenario
        && events.digest_match
        && events.differences.is_empty()
        && assertions.differences.is_empty()
        && clock.match_all
        && cluster_same;

    let summary = if identical {
        format!(
            "identical: {} event(s), {} assertion(s), clock history and cluster state match",
            events.a_events, assertions.a_total
        )
    } else {
        let mut parts = Vec::new();
        if !same_scenario {
            parts.push(format!(
                "scenario differs ({} vs {})",
                a.scenario.id, b.scenario.id
            ));
        }
        if status_changed {
            parts.push(format!("status {} -> {}", side_a.status, side_b.status));
        }
        if !events.digest_match {
            parts.push(format!(
                "event digest differs ({} event difference(s))",
                events.differences.len()
            ));
        }
        if !assertions.differences.is_empty() {
            parts.push(format!(
                "{} assertion difference(s)",
                assertions.differences.len()
            ));
        }
        if !clock.match_all {
            parts.push(format!(
                "clock history differs ({} vs {} events)",
                clock.a_events, clock.b_events
            ));
        }
        if !cluster_same {
            parts.push("cluster state differs".to_string());
        }
        parts.join("; ")
    };

    RunComparison {
        a: side_a,
        b: side_b,
        same_scenario,
        status_changed,
        events,
        assertions,
        clock,
        cluster,
        identical,
        summary,
    }
}

fn empty_cluster() -> ClusterReport {
    ClusterReport {
        nodes: Vec::new(),
        messages: Vec::new(),
        partitions: Vec::new(),
    }
}

fn diff_events(a: &[EventRecord], b: &[EventRecord], digest_match: bool) -> EventDiff {
    let mut differences = Vec::new();
    let mut same = 0usize;
    let max = a.len().max(b.len());
    for i in 0..max {
        match (a.get(i), b.get(i)) {
            (Some(ea), Some(eb)) => {
                let mut fields = Vec::new();
                if ea.seq != eb.seq {
                    fields.push(format!("seq: {} -> {}", ea.seq, eb.seq));
                }
                if ea.step != eb.step {
                    fields.push(format!("step: {:?} -> {:?}", ea.step, eb.step));
                }
                if ea.kind != eb.kind {
                    fields.push(format!("kind: {} -> {}", ea.kind, eb.kind));
                }
                if ea.at_wall != eb.at_wall {
                    fields.push(format!(
                        "at_wall: {} -> {}",
                        ea.at_wall.to_rfc3339(),
                        eb.at_wall.to_rfc3339()
                    ));
                }
                if ea.at_monotonic_nanos != eb.at_monotonic_nanos {
                    fields.push(format!(
                        "at_monotonic_nanos: {} -> {}",
                        ea.at_monotonic_nanos, eb.at_monotonic_nanos
                    ));
                }
                if ea.detail != eb.detail {
                    fields.push(format!("detail: {} -> {}", ea.detail, eb.detail));
                }
                if fields.is_empty() {
                    same += 1;
                } else {
                    differences.push(EventDifference {
                        seq: ea.seq,
                        step: ea.step.clone(),
                        kind: ea.kind.clone(),
                        change: "changed".into(),
                        differences: fields,
                        a: Some(ea.clone()),
                        b: Some(eb.clone()),
                    });
                }
            }
            (Some(ea), None) => differences.push(EventDifference {
                seq: ea.seq,
                step: ea.step.clone(),
                kind: ea.kind.clone(),
                change: "only_in_a".into(),
                differences: vec!["missing in b".into()],
                a: Some(ea.clone()),
                b: None,
            }),
            (None, Some(eb)) => differences.push(EventDifference {
                seq: eb.seq,
                step: eb.step.clone(),
                kind: eb.kind.clone(),
                change: "only_in_b".into(),
                differences: vec!["missing in a".into()],
                a: None,
                b: Some(eb.clone()),
            }),
            (None, None) => unreachable!(),
        }
    }
    EventDiff {
        a_events: a.len(),
        b_events: b.len(),
        digest_match,
        same,
        differences,
    }
}

fn diff_assertions(a: &[StepResult], b: &[StepResult]) -> AssertionDiff {
    // Flatten by step id, keeping assertion order within a step.
    let mut keys: Vec<(String, usize)> = Vec::new();
    let mut map_a: std::collections::BTreeMap<(String, usize), &AssertionResult> =
        std::collections::BTreeMap::new();
    let mut map_b: std::collections::BTreeMap<(String, usize), &AssertionResult> =
        std::collections::BTreeMap::new();
    for (i, step) in a.iter().enumerate() {
        let id = format!("{}#{}", step.id, i);
        for (j, asrt) in step.assertions.iter().enumerate() {
            let key = (id.clone(), j);
            keys.push(key.clone());
            map_a.insert(key, asrt);
        }
    }
    for (i, step) in b.iter().enumerate() {
        let id = format!("{}#{}", step.id, i);
        for (j, asrt) in step.assertions.iter().enumerate() {
            let key = (id.clone(), j);
            if !keys.contains(&key) {
                keys.push(key.clone());
            }
            map_b.insert(key, asrt);
        }
    }

    let mut differences = Vec::new();
    let mut same = 0usize;
    for key in keys {
        let ea = map_a.get(&key).copied();
        let eb = map_b.get(&key).copied();
        let (step, index) = key;
        match (ea, eb) {
            (Some(x), Some(y)) => {
                let mut fields = Vec::new();
                if x.passed != y.passed {
                    fields.push(format!("passed: {} -> {}", x.passed, y.passed));
                }
                if x.expected != y.expected {
                    fields.push(format!("expected: {} -> {}", x.expected, y.expected));
                }
                if x.actual != y.actual {
                    fields.push(format!("actual: {} -> {}", x.actual, y.actual));
                }
                if x.message != y.message {
                    fields.push(format!("message: {:?} -> {:?}", x.message, y.message));
                }
                if fields.is_empty() {
                    same += 1;
                } else {
                    differences.push(AssertionDifference {
                        step,
                        index,
                        assertion_type: x.assertion_type.clone(),
                        change: "changed".into(),
                        differences: fields,
                        a: Some(x.clone()),
                        b: Some(y.clone()),
                    });
                }
            }
            (Some(x), None) => differences.push(AssertionDifference {
                step,
                index,
                assertion_type: x.assertion_type.clone(),
                change: "only_in_a".into(),
                differences: vec!["missing in b".into()],
                a: Some(x.clone()),
                b: None,
            }),
            (None, Some(y)) => differences.push(AssertionDifference {
                step,
                index,
                assertion_type: y.assertion_type.clone(),
                change: "only_in_b".into(),
                differences: vec!["missing in a".into()],
                a: None,
                b: Some(y.clone()),
            }),
            (None, None) => unreachable!(),
        }
    }
    AssertionDiff {
        a_total: a.iter().map(|s| s.assertions.len()).sum(),
        b_total: b.iter().map(|s| s.assertions.len()).sum(),
        same,
        differences,
    }
}

fn diff_clock(a: &RunRecord, b: &RunRecord) -> ClockDiff {
    let max = a.clock_history.len().max(b.clock_history.len());
    let mut first_mismatch = None;
    for i in 0..max {
        let ea = a.clock_history.get(i);
        let eb = b.clock_history.get(i);
        let equal = match (ea, eb) {
            (Some(x), Some(y)) => serde_json::to_value(x).ok() == serde_json::to_value(y).ok(),
            _ => false,
        };
        if !equal {
            first_mismatch = Some(i);
            break;
        }
    }
    ClockDiff {
        a_events: a.clock_history.len(),
        b_events: b.clock_history.len(),
        match_all: first_mismatch.is_none(),
        first_mismatch,
    }
}

fn diff_cluster(a: &ClusterReport, b: &ClusterReport) -> ClusterDiff {
    let mut nodes = Vec::new();
    let mut ids: Vec<&str> = Vec::new();
    for n in &a.nodes {
        ids.push(n.id.as_str());
    }
    for n in &b.nodes {
        if !ids.contains(&n.id.as_str()) {
            ids.push(n.id.as_str());
        }
    }
    for id in ids {
        let na = a.nodes.iter().find(|n| n.id == id);
        let nb = b.nodes.iter().find(|n| n.id == id);
        nodes.push(NodeDiff {
            node: id.to_string(),
            a_wall: na.map(|n| n.wall),
            b_wall: nb.map(|n| n.wall),
            a_skew_nanos: na.map(|n| n.skew_nanos),
            b_skew_nanos: nb.map(|n| n.skew_nanos),
            skew_delta_nanos: match (na, nb) {
                (Some(x), Some(y)) => Some(y.skew_nanos - x.skew_nanos),
                _ => None,
            },
            a_frozen: na.map(|n| n.frozen),
            b_frozen: nb.map(|n| n.frozen),
        });
    }
    let messages_changed = a.messages != b.messages;
    ClusterDiff {
        nodes,
        a_messages: MessageCounts::from_cluster(a),
        b_messages: MessageCounts::from_cluster(b),
        messages_changed,
        a_partitions: a.partitions.clone(),
        b_partitions: b.partitions.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use timefault_runner::execute_scenario;
    use timefault_scenario::parse_scenario;

    fn run(yaml: &str) -> RunRecord {
        let doc = parse_scenario(yaml).unwrap();
        let opts = timefault_runner::RunOptions {
            adapter: Some("engine".into()),
            reproduce_command: "timefault run".into(),
            ..Default::default()
        };
        execute_scenario(&doc, &opts).unwrap()
    }

    const BASE: &str = r#"
schema_version: "1.0"
scenario:
  id: compare-demo
  name: Compare demo
  category: clock
environment:
  timezone: UTC
  start: "2027-01-01T00:00:00Z"
steps:
  - id: first
    wall_clock:
      action: advance
      duration: 10s
    assertions:
      - type: utc_time
        expected: "2027-01-01T00:00:10Z"
  - id: second
    after: 5s
    assertions:
      - type: utc_time
        expected: "2027-01-01T00:00:15Z"
"#;

    #[test]
    fn identical_runs_compare_equal() {
        let a = run(BASE);
        let b = run(BASE);
        let cmp = compare_records(&a, &b);
        assert!(cmp.identical, "{}", cmp.summary);
        assert!(cmp.events.digest_match);
        assert!(cmp.events.differences.is_empty());
        assert!(cmp.assertions.differences.is_empty());
        assert_eq!(cmp.assertions.same, 2);
        assert!(cmp.clock.match_all);
        assert!(cmp.cluster.is_none());
        assert!(!cmp.status_changed);
        assert!(cmp.same_scenario);
    }

    #[test]
    fn changed_expectation_is_reported() {
        let a = run(BASE);
        let changed = BASE.replace("2027-01-01T00:00:15Z", "2027-01-01T00:00:16Z");
        let b = run(&changed);
        let cmp = compare_records(&a, &b);
        assert!(!cmp.identical);
        assert_eq!(cmp.a.status, "passed");
        assert_eq!(cmp.b.status, "failed");
        assert!(cmp.status_changed);
        // Assertion results are part of the event stream, so the digest
        // differs too, and the differing event is the assertion event.
        assert!(!cmp.events.digest_match);
        assert!(cmp
            .events
            .differences
            .iter()
            .any(|d| d.kind == "assertion" && d.change == "changed"));
        assert_eq!(cmp.assertions.differences.len(), 1);
        let d = &cmp.assertions.differences[0];
        assert_eq!(d.step, "second#1");
        assert_eq!(d.index, 0);
        assert_eq!(d.change, "changed");
        assert!(d.differences.iter().any(|s| s.starts_with("passed:")));
        assert!(cmp.summary.contains("status passed -> failed"));
    }

    #[test]
    fn changed_timeline_is_reported_in_events_and_clock() {
        let a = run(BASE);
        let changed = BASE.replace("duration: 10s", "duration: 12s");
        let b = run(&changed);
        let cmp = compare_records(&a, &b);
        assert!(!cmp.identical);
        assert!(!cmp.events.digest_match);
        assert!(!cmp.events.differences.is_empty());
        assert!(cmp
            .events
            .differences
            .iter()
            .any(|d| d.kind == "wall_advance" && d.change == "changed"));
        assert!(!cmp.clock.match_all);
        assert!(cmp.clock.first_mismatch.is_some());
    }

    #[test]
    fn cluster_messages_and_skew_are_compared() {
        let yaml = r#"
schema_version: "1.0"
scenario:
  id: compare-cluster
  name: Compare cluster
  category: distributed
environment:
  timezone: UTC
  start: "2027-01-01T00:00:00Z"
cluster:
  nodes:
    - id: api
    - id: worker
      offset: 2s
steps:
  - id: send
    cluster:
      action: send
      from: api
      to: worker
    assertions:
      - type: messages_delivered
        expected: 1
"#;
        let a = run(yaml);
        let b = run(yaml);
        let cmp = compare_records(&a, &b);
        assert!(cmp.identical, "{}", cmp.summary);
        let cluster = cmp.cluster.as_ref().unwrap();
        assert_eq!(cluster.a_messages.delivered, 1);
        assert_eq!(cluster.b_messages.total, 1);
        assert!(!cluster.messages_changed);
        assert_eq!(cluster.nodes.len(), 2);
        let worker = cluster.nodes.iter().find(|n| n.node == "worker").unwrap();
        assert_eq!(worker.skew_delta_nanos, Some(0));
        assert!(!worker.changed());
    }
}
