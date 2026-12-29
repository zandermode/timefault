//! Multi-node clock simulation.
//!
//! A cluster has a reference "true time" timeline (scenario start plus real
//! elapsed time) and any number of nodes, each with its own virtual
//! [`VirtualClock`]. Nodes can carry an initial offset, drift, rate
//! multiplier, be frozen, be jumped and be resynchronised via NTP. Skew is
//! reported relative to true time.
//!
//! The simulation also models a minimal network: `partition` splits the
//! nodes into groups that cannot reach each other, `heal` restores full
//! connectivity, and `send` delivers a message at the destination once its
//! delivery delay elapses (or drops it when the endpoints are partitioned at
//! delivery time). There is no consensus protocol, packet reordering or
//! retransmission: a dropped message is simply lost.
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

/// Delivery state of a simulated message.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MessageStatus {
    /// Still in flight (delivery time has not been reached yet).
    Pending,
    /// Reached the destination node.
    Delivered,
    /// Lost because the endpoints were partitioned at delivery time.
    Dropped,
}

/// Record of one simulated message between two nodes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MessageRecord {
    pub id: u32,
    pub from: String,
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<String>,
    /// True time when the message was sent.
    pub sent_at: DateTime<Utc>,
    /// Sender's wall clock when the message was sent (may be skewed).
    pub sent_wall: DateTime<Utc>,
    /// True time at which delivery is attempted.
    pub due_at: DateTime<Utc>,
    /// True time when the message was delivered, if it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivered_at: Option<DateTime<Utc>>,
    pub status: MessageStatus,
    pub detail: String,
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
    /// Active partition: group index per node (in node order), or `None`
    /// when the network is fully connected.
    partition: Option<Vec<usize>>,
    messages: Vec<MessageRecord>,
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
            partition: None,
            messages: Vec::new(),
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
    /// advances by `real`. Pending messages whose delivery time has been
    /// reached are delivered (or dropped if their endpoints are partitioned).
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
        let truth = self.start + self.elapsed;
        let partition = self.partition.clone();
        let index = &self.index;
        for msg in &mut self.messages {
            if msg.status != MessageStatus::Pending || msg.due_at > truth {
                continue;
            }
            let (Some(from), Some(to)) =
                (index.get(&msg.from).copied(), index.get(&msg.to).copied())
            else {
                msg.status = MessageStatus::Dropped;
                msg.detail = "dropped: unknown endpoint".into();
                continue;
            };
            if connected_in(&partition, from, to) {
                msg.status = MessageStatus::Delivered;
                msg.delivered_at = Some(msg.due_at);
                msg.detail = "delivered".into();
            } else {
                msg.status = MessageStatus::Dropped;
                msg.detail = "dropped: endpoints partitioned at delivery time".into();
            }
        }
        Ok(())
    }

    /// Whether two nodes can currently exchange messages.
    pub fn connected(&self, from: &str, to: &str) -> Result<bool> {
        let a = self.node_index(from)?;
        let b = self.node_index(to)?;
        Ok(connected_in(&self.partition, a, b))
    }

    /// Active partition groups as node ids (empty when the network is whole).
    pub fn partitions(&self) -> Vec<Vec<String>> {
        let Some(groups) = &self.partition else {
            return Vec::new();
        };
        let count = groups.iter().copied().max().map(|m| m + 1).unwrap_or(0);
        let mut out = vec![Vec::new(); count];
        for (node, g) in self.nodes.iter().zip(groups.iter()) {
            out[*g].push(node.id.clone());
        }
        out
    }

    /// All simulated messages in send order.
    pub fn messages(&self) -> &[MessageRecord] {
        &self.messages
    }

    /// Counts of delivered, dropped and still-pending messages.
    pub fn message_counts(&self) -> (u32, u32, u32) {
        let mut delivered = 0u32;
        let mut dropped = 0u32;
        let mut pending = 0u32;
        for msg in &self.messages {
            match msg.status {
                MessageStatus::Delivered => delivered += 1,
                MessageStatus::Dropped => dropped += 1,
                MessageStatus::Pending => pending += 1,
            }
        }
        (delivered, dropped, pending)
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
            ClusterAction::Partition { groups } => {
                if groups.len() < 2 {
                    return Err(TimeFaultError::new(
                        ErrorCode::Validation,
                        "cluster partition requires at least two groups",
                    ));
                }
                let mut assignment = vec![usize::MAX; self.nodes.len()];
                for (gi, group) in groups.iter().enumerate() {
                    for id in group {
                        let idx = self.node_index(id)?;
                        if assignment[idx] != usize::MAX {
                            return Err(TimeFaultError::new(
                                ErrorCode::Validation,
                                format!("node `{id}` appears in more than one partition group"),
                            ));
                        }
                        assignment[idx] = gi;
                    }
                }
                if let Some(pos) = assignment.iter().position(|g| *g == usize::MAX) {
                    return Err(TimeFaultError::new(
                        ErrorCode::Validation,
                        format!(
                            "partition groups must assign every cluster node; `{}` is missing",
                            self.nodes[pos].id
                        ),
                    ));
                }
                self.partition = Some(assignment);
                let all: Vec<String> = self.nodes.iter().map(|n| n.id.clone()).collect();
                let detail = format!(
                    "network partitioned into groups: {}",
                    groups
                        .iter()
                        .map(|g| format!("[{}]", g.join(", ")))
                        .collect::<Vec<_>>()
                        .join(" | ")
                );
                Ok(ClusterEffect {
                    action: "partition".into(),
                    nodes: all,
                    detail,
                })
            }
            ClusterAction::Heal => {
                self.partition = None;
                Ok(ClusterEffect {
                    action: "heal".into(),
                    nodes: self.nodes.iter().map(|n| n.id.clone()).collect(),
                    detail: "network healed: all nodes connected".into(),
                })
            }
            ClusterAction::Send {
                from,
                to,
                delay,
                payload,
            } => {
                let from_idx = self.node_index(from)?;
                let to_idx = self.node_index(to)?;
                let delay = match delay {
                    Some(d) => timefault_scenario::parse_duration(d)?,
                    None => Duration::zero(),
                };
                if delay < Duration::zero() {
                    return Err(TimeFaultError::new(
                        ErrorCode::Validation,
                        "message delay must not be negative",
                    ));
                }
                let id = self.messages.len() as u32 + 1;
                let sent_at = self.true_wall();
                let due_at = sent_at + delay;
                let sent_wall = self.nodes[from_idx].clock.wall_now();
                let connected = connected_in(&self.partition, from_idx, to_idx);
                let mut record = MessageRecord {
                    id,
                    from: from.clone(),
                    to: to.clone(),
                    payload: payload.clone(),
                    sent_at,
                    sent_wall,
                    due_at,
                    delivered_at: None,
                    status: MessageStatus::Pending,
                    detail: String::new(),
                };
                let detail = if delay.is_zero() {
                    if connected {
                        record.status = MessageStatus::Delivered;
                        record.delivered_at = Some(sent_at);
                        record.detail = "delivered".into();
                        format!("message #{id} {from} -> {to} delivered")
                    } else {
                        record.status = MessageStatus::Dropped;
                        record.detail = "dropped: endpoints partitioned at send time".into();
                        format!("message #{id} {from} -> {to} dropped: endpoints partitioned")
                    }
                } else {
                    // Delay is positive: delivery is attempted at `due_at`,
                    // regardless of the current partition state.
                    record.detail = format!("in flight until {}", due_at.to_rfc3339());
                    format!(
                        "message #{id} {from} -> {to} in flight, due at {}",
                        due_at.to_rfc3339()
                    )
                };
                self.messages.push(record);
                Ok(ClusterEffect {
                    action: "send".into(),
                    nodes: vec![from.clone(), to.clone()],
                    detail,
                })
            }
        }
    }
}

fn connected_in(partition: &Option<Vec<usize>>, a: usize, b: usize) -> bool {
    match partition {
        None => true,
        Some(groups) => groups.get(a).copied() == groups.get(b).copied(),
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
    fn partition_drops_messages_between_groups_until_healed() {
        let mut sim = ClusterSim::new(start(), &config()).unwrap();
        sim.apply(&ClusterAction::Partition {
            groups: vec![vec!["api".into(), "cache".into()], vec!["worker".into()]],
        })
        .unwrap();
        assert!(sim.connected("api", "cache").unwrap());
        assert!(!sim.connected("api", "worker").unwrap());
        assert_eq!(
            sim.partitions(),
            vec![
                vec!["api".to_string(), "cache".to_string()],
                vec!["worker".to_string()],
            ]
        );

        let send = |from: &str, to: &str| ClusterAction::Send {
            from: from.into(),
            to: to.into(),
            delay: None,
            payload: None,
        };
        sim.apply(&send("api", "cache")).unwrap();
        sim.apply(&send("api", "worker")).unwrap();
        sim.apply(&send("worker", "api")).unwrap();
        assert_eq!(sim.message_counts(), (1, 2, 0));
        assert_eq!(sim.messages()[1].status, MessageStatus::Dropped);
        assert_eq!(sim.messages()[0].status, MessageStatus::Delivered);

        sim.apply(&ClusterAction::Heal).unwrap();
        assert!(sim.partitions().is_empty());
        assert!(sim.connected("api", "worker").unwrap());
        sim.apply(&send("api", "worker")).unwrap();
        assert_eq!(sim.message_counts(), (2, 2, 0));
    }

    #[test]
    fn delayed_message_is_delivered_on_advance_or_dropped_when_partitioned() {
        let mut sim = ClusterSim::new(start(), &config()).unwrap();
        sim.apply(&ClusterAction::Send {
            from: "api".into(),
            to: "worker".into(),
            delay: Some("10s".into()),
            payload: Some("hello".into()),
        })
        .unwrap();
        assert_eq!(sim.message_counts(), (0, 0, 1));
        sim.advance_real(Duration::seconds(5)).unwrap();
        assert_eq!(sim.message_counts(), (0, 0, 1));
        sim.advance_real(Duration::seconds(5)).unwrap();
        assert_eq!(sim.message_counts(), (1, 0, 0));
        let first = &sim.messages()[0];
        assert_eq!(first.status, MessageStatus::Delivered);
        assert_eq!(first.delivered_at, Some(start() + Duration::seconds(10)));
        assert_eq!(first.payload.as_deref(), Some("hello"));

        sim.apply(&ClusterAction::Partition {
            groups: vec![vec!["api".into()], vec!["worker".into(), "cache".into()]],
        })
        .unwrap();
        sim.apply(&ClusterAction::Send {
            from: "worker".into(),
            to: "api".into(),
            delay: Some("5s".into()),
            payload: None,
        })
        .unwrap();
        assert_eq!(sim.message_counts(), (1, 0, 1));
        sim.advance_real(Duration::seconds(5)).unwrap();
        assert_eq!(sim.message_counts(), (1, 1, 0));
        assert_eq!(sim.messages()[1].status, MessageStatus::Dropped);
        assert_eq!(sim.messages()[1].delivered_at, None);
    }

    #[test]
    fn message_records_sender_wall_clock() {
        let mut sim = ClusterSim::new(start(), &config()).unwrap();
        sim.advance_real(Duration::seconds(2)).unwrap();
        // worker carries a +5s offset and 10% drift, so after 2s of real
        // time its wall clock is 5s + 2.2s after start.
        sim.apply(&ClusterAction::Send {
            from: "worker".into(),
            to: "api".into(),
            delay: None,
            payload: None,
        })
        .unwrap();
        let msg = &sim.messages()[0];
        assert_eq!(msg.sent_at, start() + Duration::seconds(2));
        assert_eq!(msg.sent_wall, start() + Duration::milliseconds(7200));
        assert_eq!(msg.id, 1);
    }

    #[test]
    fn partition_requires_all_nodes_once() {
        let mut sim = ClusterSim::new(start(), &config()).unwrap();
        let missing = sim
            .apply(&ClusterAction::Partition {
                groups: vec![vec!["api".into()], vec!["worker".into()]],
            })
            .unwrap_err();
        assert_eq!(missing.code, ErrorCode::Validation);
        let duplicate = sim
            .apply(&ClusterAction::Partition {
                groups: vec![
                    vec!["api".into(), "cache".into()],
                    vec!["api".into(), "worker".into()],
                ],
            })
            .unwrap_err();
        assert_eq!(duplicate.code, ErrorCode::Validation);
        assert!(sim.partitions().is_empty());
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
