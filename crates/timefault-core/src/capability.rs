use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Which clock a timer or action is bound to.
///
/// TimeFault never silently mixes the two domains. A wall-clock jump never
/// fires a monotonic timer and a monotonic advance never moves wall time
/// unless the scenario explicitly asks for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ClockDomain {
    #[default]
    Wall,
    Monotonic,
}

impl fmt::Display for ClockDomain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ClockDomain::Wall => "wall",
            ClockDomain::Monotonic => "monotonic",
        })
    }
}

impl FromStr for ClockDomain {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "wall" | "wall_clock" => Ok(ClockDomain::Wall),
            "monotonic" | "monotonic_clock" => Ok(ClockDomain::Monotonic),
            other => Err(format!("unknown clock domain `{other}`")),
        }
    }
}

/// Capabilities an adapter or runtime can honestly claim.
///
/// A capability describes *behavior that can be controlled or observed*.
/// It is never inferred from "the language has a Date type".
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Wall clock can be frozen / advanced / set by the engine.
    WallClock,
    /// Wall clock can be moved backwards (clock rollback injection).
    WallClockRollback,
    /// Monotonic clock is exposed and can be advanced independently.
    MonotonicClock,
    /// Timers (setTimeout / sleep / alarms) follow the virtual clock.
    Timer,
    /// Async runtime timers follow the virtual clock.
    AsyncTimer,
    /// IANA timezone conversion with real tzdata rules.
    TimezoneDatabase,
    /// Calendar arithmetic (leap years, month ends, ISO weeks).
    Calendar,
    /// Scheduler-level testing (cron, interval, retry, expiry).
    Scheduler,
    /// Clock rate change (acceleration / slowdown / drift).
    ClockRate,
    /// 2038 / timestamp boundary evaluation.
    TimestampBounds,
    /// Deterministic replay of time events.
    DeterministicReplay,
}

impl Capability {
    pub const ALL: &'static [Capability] = &[
        Capability::WallClock,
        Capability::WallClockRollback,
        Capability::MonotonicClock,
        Capability::Timer,
        Capability::AsyncTimer,
        Capability::TimezoneDatabase,
        Capability::Calendar,
        Capability::Scheduler,
        Capability::ClockRate,
        Capability::TimestampBounds,
        Capability::DeterministicReplay,
    ];

    pub const fn as_str(&self) -> &'static str {
        match self {
            Capability::WallClock => "wall_clock",
            Capability::WallClockRollback => "wall_clock_rollback",
            Capability::MonotonicClock => "monotonic_clock",
            Capability::Timer => "timer",
            Capability::AsyncTimer => "async_timer",
            Capability::TimezoneDatabase => "timezone_database",
            Capability::Calendar => "calendar",
            Capability::Scheduler => "scheduler",
            Capability::ClockRate => "clock_rate",
            Capability::TimestampBounds => "timestamp_bounds",
            Capability::DeterministicReplay => "deterministic_replay",
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        s.parse()
    }
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Capability {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Capability::ALL
            .iter()
            .copied()
            .find(|c| c.as_str() == s)
            .ok_or_else(|| format!("unknown capability `{s}`"))
    }
}

/// Honest declaration of what an adapter can do, with evidence notes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapabilityStatus {
    pub supported: bool,
    /// Why the capability is or is not supported (API used, known gaps).
    pub note: String,
}

/// Capability matrix for a runtime adapter.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapabilityMatrix {
    pub adapter: String,
    pub version: String,
    pub capabilities: BTreeMap<Capability, CapabilityStatus>,
    /// Known limitations, always reported and never silently skipped.
    pub limitations: Vec<String>,
}

impl CapabilityMatrix {
    pub fn supports(&self, capability: Capability) -> bool {
        self.capabilities
            .get(&capability)
            .map(|s| s.supported)
            .unwrap_or(false)
    }

    pub fn supported(&self) -> Vec<Capability> {
        self.capabilities
            .iter()
            .filter(|(_, v)| v.supported)
            .map(|(k, _)| *k)
            .collect()
    }

    pub fn missing(&self, required: &[Capability]) -> Vec<Capability> {
        required
            .iter()
            .copied()
            .filter(|c| !self.supports(*c))
            .collect()
    }
}
