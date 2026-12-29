//! Multi-node clock simulation.
//!
//! A cluster has a reference "true time" timeline (scenario start plus real
//! elapsed time) and any number of nodes, each with its own virtual
//! [`VirtualClock`]. Nodes can carry an initial offset, drift, rate
//! multiplier, be frozen, be jumped and be resynchronised via NTP. Skew is
//! reported relative to true time.
//!
//! All simulation is virtual and deterministic: the host clock is never read
//! or modified.

use std::collections::HashMap;
use std::time::Duration as StdDuration;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use timefault_clock::{Clock, VirtualClock};
use timefault_core::{ErrorCode, Result, TimeFaultError};
use timefault_scenario::{ClusterAction, ClusterConfig};

/// State of one node at a point in time.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NodeSnapshot {
    pub id: String,
    pub wall: DateTime<Utc>,
    pub monotonic_nanos: u64,
    /// Node wall time minus true time (positive = node is ahead).
    pub skew_nanos: i64,
    pub frozen: bool,
    pub rate_ppm: i64,
    pub drift_ppm: i64,
}

/// Result of applying a cluster action to the simulation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClusterEffect {
    pub action: String,
    pub nodes: Vec<String>,
    pub detail: String,
}

struct Node {
    id: String,
    clock: VirtualClock,
}

/// Deterministic multi-node clock simulation.
pub struct ClusterSim {
    start: DateTime<Utc>,
    elapsed: Duration,
    nodes: Vec<Node>,
    index: HashMap<String, usize>,
}

impl ClusterSim {
    pub fn new(start: DateTime<Utc>, config: &ClusterConfig) -> Result<Self> {
        if config.nodes.is_empty() {
            return Err(TimeFaultError::new(
                ErrorCode::Validation,
                "cluster must define at least one node",
            ));
        }
        let mut nodes = Vec::with_capacity(config.nodes.len());
        let mut index = HashMap::new();
        for (i, spec) in config.nodes.iter().enumerate() {
            if index.contains_key(&spec.id) {
                return Err(TimeFaultError::new(
                    ErrorCode::Validation,
                    format!("duplicate cluster node id `{}`", spec.id),
                ));
            }
            let clock = VirtualClock::new(start);
            if let Some(offset) = &spec.offset {
                let delta = timefault_scenario::parse_duration(offset).map_err(|e| {
                    TimeFaultError::new(
                        ErrorCode::Validation,
                        format!("invalid offset for node `{}`: {}", spec.id, e.message),
                    )
                })?;
                clock.jump_wall(delta).map_err(|e| {
                    TimeFaultError::new(
                        ErrorCode::Validation,
                        format!("invalid offset for node `{}`: {}", spec.id, e.message),
                    )
                })?;
            }
            if spec.drift_ppm != 0 {
                clock.set_drift_ppm(spec.drift_ppm).map_err(|e| {
                    TimeFaultError::new(
                        ErrorCode::Validation,
                        format!("invalid drift for node `{}`: {}", spec.id, e.message),
                    )
                })?;
            }
            if (spec.rate - 1.0).abs() > f64::EPSILON {
                clock.set_rate(spec.rate).map_err(|e| {
                    TimeFaultError::new(
                        ErrorCode::Validation,
                        format!("invalid rate for node `{}`: {}", spec.id, e.message),
                    )
                })?;
            }
            index.insert(spec.id.clone(), i);
            nodes.push(Node {
                id: spec.id.clone(),
                clock,
            });
        }
        Ok(Self {
            start,
            elapsed: Duration::zero(),
            nodes,
            index,
        })
    }

    fn node_index(&self, id: &str) -> Result<usize> {
        self.index.get(id).copied().ok_or_else(|| {
            TimeFaultError::new(
                ErrorCode::Validation,
                format!("unknown cluster node `{id}`"),
            )
        })
    }

    /// Reference "true time": scenario start plus real elapsed time.
    pub fn true_wall(&self) -> DateTime<Utc> {
        self.start + self.elapsed
    }

    /// Real time elapsed since the start of the simulation.
    pub fn elapsed(&self) -> Duration {
        self.elapsed
    }

    pub fn node_ids(&self) -> Vec<&str> {
        self.nodes.iter().map(|n| n.id.as_str()).collect()
    }

    /// Advance real time for every node. Each node applies its own rate and
    /// drift (and ignores the advance while frozen), while true time always
    /// advances by `real`.
    pub fn advance_real(&mut self, real: Duration) -> Result<()> {
        if real < Duration::zero() {
            return Err(TimeFaultError::new(
                ErrorCode::Validation,
                "cluster real time advance must not be negative",
            ));
        }
        self.elapsed += real;
        let std = real.to_std().unwrap_or(StdDuration::ZERO);
        for node in &mut self.nodes {
            node.clock
                .tick(std)
                .map_err(|e| TimeFaultError::new(ErrorCode::Internal, e.message))?;
        }
        Ok(())
    }

    pub fn node_wall(&self, id: &str) -> Result<DateTime<Utc>> {
        Ok(self.nodes[self.node_index(id)?].clock.wall_now())
    }

    /// Node wall time minus true time.
    pub fn skew_nanos(&self, id: &str) -> Result<i64> {
        let idx = self.node_index(id)?;
        Ok(diff_nanos(
            self.nodes[idx].clock.wall_now(),
            self.true_wall(),
        ))
    }

    /// Largest absolute skew across all nodes, in nanoseconds.
    pub fn max_abs_skew_nanos(&self) -> i64 {
        let truth = self.true_wall();
        self.nodes
            .iter()
            .map(|n| diff_nanos(n.clock.wall_now(), truth).abs())
            .max()
            .unwrap_or(0)
    }

    pub fn snapshot(&self) -> Vec<NodeSnapshot> {
        let truth = self.true_wall();
        self.nodes
            .iter()
            .map(|n| {
                let snap = n.clock.snapshot();
                NodeSnapshot {
                    id: n.id.clone(),
                    wall: snap.wall,
                    monotonic_nanos: snap.monotonic_nanos,
                    skew_nanos: diff_nanos(snap.wall, truth),
                    frozen: snap.frozen,
                    rate_ppm: (snap.rate * 1_000_000.0).round() as i64,
                    drift_ppm: snap.drift_ppm,
                }
            })
            .collect()
    }

    /// Apply a scenario cluster action.
    pub fn apply(&mut self, action: &ClusterAction) -> Result<ClusterEffect> {
        match action {
            ClusterAction::Jump { node, duration } => {
                let idx = self.node_index(node)?;
                let delta = timefault_scenario::parse_duration(duration)?;
                self.nodes[idx].clock.jump_wall(delta).map_err(|e| {
                    TimeFaultError::new(
                        ErrorCode::Validation,
                        format!("cluster jump: {}", e.message),
                    )
                })?;
                Ok(ClusterEffect {
                    action: "jump".into(),
                    nodes: vec![node.clone()],
                    detail: format!("node {node} wall jumped by {duration}"),
                })
            }
            ClusterAction::NtpSync { node } => {
                let truth = self.true_wall();
                let targets: Vec<usize> = match node {
                    Some(id) => vec![self.node_index(id)?],
                    None => (0..self.nodes.len()).collect(),
                };
                let mut names = Vec::new();
                for i in &targets {
                    // NTP steps the wall clock only; monotonic time is untouched.
                    self.nodes[*i].clock.set_wall(truth).map_err(|e| {
                        TimeFaultError::new(
                            ErrorCode::Internal,
                            format!("cluster ntp_sync: {}", e.message),
                        )
                    })?;
                    names.push(self.nodes[*i].id.clone());
                }
                Ok(ClusterEffect {
                    action: "ntp_sync".into(),
                    nodes: names.clone(),
                    detail: format!("synced {} to true time {truth}", names.join(", ")),
                })
            }
            ClusterAction::Drift { node, drift_ppm } => {
                let idx = self.node_index(node)?;
                self.nodes[idx]
                    .clock
                    .set_drift_ppm(*drift_ppm)
                    .map_err(|e| {
                        TimeFaultError::new(
                            ErrorCode::Validation,
                            format!("cluster drift: {}", e.message),
                        )
                    })?;
                Ok(ClusterEffect {
                    action: "drift".into(),
                    nodes: vec![node.clone()],
                    detail: format!("node {node} drift_ppm={drift_ppm}"),
                })
            }
            ClusterAction::Rate { node, rate } => {
                let idx = self.node_index(node)?;
                self.nodes[idx].clock.set_rate(*rate).map_err(|e| {
                    TimeFaultError::new(
                        ErrorCode::Validation,
                        format!("cluster rate: {}", e.message),
                    )
                })?;
                Ok(ClusterEffect {
                    action: "rate".into(),
                    nodes: vec![node.clone()],
                    detail: format!("node {node} rate={rate}"),
                })
            }
            ClusterAction::Freeze { node } => {
                let idx = self.node_index(node)?;
                self.nodes[idx].clock.freeze();
                Ok(ClusterEffect {
                    action: "freeze".into(),
                    nodes: vec![node.clone()],
                    detail: format!("node {node} frozen"),
                })
            }
            ClusterAction::Unfreeze { node } => {
                let idx = self.node_index(node)?;
                self.nodes[idx].clock.unfreeze();
                Ok(ClusterEffect {
                    action: "unfreeze".into(),
                    nodes: vec![node.clone()],
                    detail: format!("node {node} unfrozen"),
                })
            }
        }
    }
}

fn diff_nanos(a: DateTime<Utc>, b: DateTime<Utc>) -> i64 {
    (a - b)
        .num_nanoseconds()
        .unwrap_or_else(|| if a >= b { i64::MAX } else { i64::MIN })
}

#[cfg(test)]
mod tests {
    use super::*;
    use timefault_scenario::NodeSpec;

    fn config() -> ClusterConfig {
        ClusterConfig {
            nodes: vec![
                NodeSpec {
                    id: "api".into(),
                    offset: None,
                    drift_ppm: 0,
                    rate: 1.0,
                },
                NodeSpec {
                    id: "worker".into(),
                    offset: Some("5s".into()),
                    drift_ppm: 100_000,
                    rate: 1.0,
                },
                NodeSpec {
                    id: "cache".into(),
                    offset: Some("-3s".into()),
                    drift_ppm: 0,
                    rate: 1.0,
                },
            ],
        }
    }

    fn start() -> DateTime<Utc> {
        timefault_scenario::parse_utc("2027-01-01T00:00:00Z").unwrap()
    }

    #[test]
    fn initial_offsets_produce_skew_against_true_time() {
        let sim = ClusterSim::new(start(), &config()).unwrap();
        assert_eq!(sim.skew_nanos("api").unwrap(), 0);
        assert_eq!(sim.skew_nanos("worker").unwrap(), 5_000_000_000);
        assert_eq!(sim.skew_nanos("cache").unwrap(), -3_000_000_000);
        assert_eq!(sim.max_abs_skew_nanos(), 5_000_000_000);
        assert_eq!(sim.true_wall(), start());
    }

    #[test]
    fn drift_and_rate_change_skew_over_real_time() {
        let mut sim = ClusterSim::new(start(), &config()).unwrap();
        // 10% fast drift on worker for 1000s of real time adds 100s.
        sim.advance_real(Duration::seconds(1000)).unwrap();
        assert_eq!(sim.skew_nanos("api").unwrap(), 0);
        assert_eq!(sim.skew_nanos("worker").unwrap(), 105_000_000_000);
        assert_eq!(sim.skew_nanos("cache").unwrap(), -3_000_000_000);
        assert_eq!(sim.true_wall().to_rfc3339(), "2027-01-01T00:16:40+00:00");
    }

    #[test]
    fn ntp_sync_steps_wall_only_and_keeps_monotonic() {
        let mut sim = ClusterSim::new(start(), &config()).unwrap();
        sim.advance_real(Duration::seconds(60)).unwrap();
        let mono_before = sim.nodes[1].clock.monotonic_now();
        sim.apply(&ClusterAction::NtpSync {
            node: Some("worker".into()),
        })
        .unwrap();
        assert_eq!(sim.skew_nanos("worker").unwrap(), 0);
        assert_eq!(sim.nodes[1].clock.monotonic_now(), mono_before);
        // cache is still skewed until synced
        assert_ne!(sim.skew_nanos("cache").unwrap(), 0);

        sim.apply(&ClusterAction::NtpSync { node: None }).unwrap();
        assert_eq!(sim.max_abs_skew_nanos(), 0);
    }

    #[test]
    fn jump_freeze_and_unfreeze() {
        let mut sim = ClusterSim::new(start(), &config()).unwrap();
        sim.apply(&ClusterAction::Jump {
            node: "api".into(),
            duration: "-500ms".into(),
        })
        .unwrap();
        assert_eq!(sim.skew_nanos("api").unwrap(), -500_000_000);

        sim.apply(&ClusterAction::Freeze {
            node: "cache".into(),
        })
        .unwrap();
        sim.advance_real(Duration::seconds(100)).unwrap();
        // cache frozen: wall does not advance while true time does → skew -103s
        assert_eq!(sim.skew_nanos("cache").unwrap(), -103_000_000_000);
        sim.apply(&ClusterAction::Unfreeze {
            node: "cache".into(),
        })
        .unwrap();
        sim.advance_real(Duration::seconds(100)).unwrap();
        assert_eq!(sim.skew_nanos("cache").unwrap(), -103_000_000_000);
        assert_eq!(sim.skew_nanos("api").unwrap(), -500_000_000);
    }

    #[test]
    fn drift_action_changes_node_clock() {
        let mut sim = ClusterSim::new(start(), &config()).unwrap();
        sim.apply(&ClusterAction::Drift {
            node: "api".into(),
            drift_ppm: 50_000,
        })
        .unwrap();
        sim.advance_real(Duration::seconds(1000)).unwrap();
        assert_eq!(sim.skew_nanos("api").unwrap(), 50_000_000_000);
    }

    #[test]
    fn unknown_node_and_duplicates_are_rejected() {
        let mut sim = ClusterSim::new(start(), &config()).unwrap();
        let err = sim
            .apply(&ClusterAction::Jump {
                node: "nope".into(),
                duration: "1s".into(),
            })
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::Validation);

        let dup = ClusterConfig {
            nodes: vec![
                NodeSpec {
                    id: "a".into(),
                    offset: None,
                    drift_ppm: 0,
                    rate: 1.0,
                },
                NodeSpec {
                    id: "a".into(),
                    offset: None,
                    drift_ppm: 0,
                    rate: 1.0,
                },
            ],
        };
        assert!(ClusterSim::new(start(), &dup).is_err());
    }

    #[test]
    fn snapshots_are_deterministic() {
        let mut a = ClusterSim::new(start(), &config()).unwrap();
        let mut b = ClusterSim::new(start(), &config()).unwrap();
        a.advance_real(Duration::seconds(42)).unwrap();
        b.advance_real(Duration::seconds(42)).unwrap();
        assert_eq!(a.snapshot(), b.snapshot());
    }
}
