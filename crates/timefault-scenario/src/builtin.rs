//! The built-in scenario library, embedded at compile time.
//!
//! Every scenario here is also present as a YAML file under `scenarios/` so it
//! can be edited, copied with `timefault init`, and validated independently.

use crate::model::Category;

#[derive(Debug, Clone, Copy)]
pub struct BuiltinScenario {
    pub id: &'static str,
    pub category: Category,
    pub yaml: &'static str,
}

macro_rules! scenario {
    ($id:literal, $cat:ident, $path:literal) => {
        BuiltinScenario {
            id: $id,
            category: Category::$cat,
            yaml: include_str!(concat!("../../../scenarios/", $path)),
        }
    };
}

const BUILTINS: &[BuiltinScenario] = &[
    // Calendar
    scenario!("leap-year", Calendar, "calendar/leap-year.yaml"),
    scenario!("non-leap-year", Calendar, "calendar/non-leap-year.yaml"),
    scenario!("february-29", Calendar, "calendar/february-29.yaml"),
    scenario!("month-end", Calendar, "calendar/month-end.yaml"),
    scenario!("year-end", Calendar, "calendar/year-end.yaml"),
    scenario!("quarter-end", Calendar, "calendar/quarter-end.yaml"),
    // Timezone
    scenario!(
        "dst-spring-forward",
        Timezone,
        "timezone/dst-spring-forward.yaml"
    ),
    scenario!("dst-fall-back", Timezone, "timezone/dst-fall-back.yaml"),
    scenario!(
        "ambiguous-local-time",
        Timezone,
        "timezone/ambiguous-local-time.yaml"
    ),
    scenario!(
        "nonexistent-local-time",
        Timezone,
        "timezone/nonexistent-local-time.yaml"
    ),
    scenario!(
        "cross-timezone-date",
        Timezone,
        "timezone/cross-timezone-date.yaml"
    ),
    scenario!(
        "timezone-offset-change",
        Timezone,
        "timezone/timezone-offset-change.yaml"
    ),
    // Clock
    scenario!("clock-freeze", Clock, "clock/clock-freeze.yaml"),
    scenario!("clock-forward", Clock, "clock/clock-forward.yaml"),
    scenario!("clock-backward", Clock, "clock/clock-backward.yaml"),
    scenario!("clock-drift", Clock, "clock/clock-drift.yaml"),
    scenario!("clock-skew", Clock, "clock/clock-skew.yaml"),
    // System / security / scheduler
    scenario!(
        "unix-2038-boundary",
        System,
        "system/unix-2038-boundary.yaml"
    ),
    scenario!(
        "token-expiration",
        Security,
        "security/token-expiration.yaml"
    ),
    scenario!(
        "scheduler-retry",
        Scheduler,
        "scheduler/scheduler-retry.yaml"
    ),
    // Distributed
    scenario!(
        "clock-skew-cluster",
        Distributed,
        "distributed/clock-skew-cluster.yaml"
    ),
    scenario!(
        "ntp-resync-after-jump",
        Distributed,
        "distributed/ntp-resync-after-jump.yaml"
    ),
    scenario!(
        "partition-message-loss",
        Distributed,
        "distributed/partition-message-loss.yaml"
    ),
];

pub fn builtin_scenarios() -> &'static [BuiltinScenario] {
    BUILTINS
}

pub fn find_builtin(id: &str) -> Option<&'static BuiltinScenario> {
    BUILTINS.iter().find(|s| s.id == id)
}
