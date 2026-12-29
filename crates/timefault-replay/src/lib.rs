//! Deterministic replay.
//!
//! Replay re-executes the recorded scenario on a fresh virtual clock using the
//! recorded seed and compares the resulting time-event stream digest with the
//! original run. It replays **time events** deterministically; it does not
//! capture network, filesystem, randomness or other external inputs, so it
//! must not be advertised as full application-level deterministic replay.

use serde::{Deserialize, Serialize};
use timefault_core::{ErrorCode, Result, TimeFaultError};
use timefault_report::RunStore;
use timefault_runner::{execute_scenario, EventRecord, RunOptions};
use timefault_scenario::load_scenario;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplayOutcome {
    pub run_id: String,
    pub scenario_id: String,
    pub original_digest: String,
    pub replayed_digest: String,
    pub event_stream_match: bool,
    pub original_status: String,
    pub replayed_status: String,
    pub original_events: usize,
    pub replayed_events: usize,
    /// First differing event index, when the streams diverge.
    pub first_mismatch: Option<usize>,
    /// Events in the requested window (seq range).
    pub window: Vec<EventRecord>,
    /// Human-readable note about the scope of replay.
    pub scope_note: String,
}

/// Load the scenario source stored next to a run.
pub fn load_run_scenario(store: &RunStore, run_id: &str) -> Result<String> {
    let path = store.runs_dir().join(format!("{run_id}.scenario.yaml"));
    std::fs::read_to_string(&path).map_err(|_| {
        TimeFaultError::new(
            ErrorCode::NotFound,
            format!(
                "scenario source for run `{run_id}` was not saved at {}; replay needs the original scenario file",
                path.display()
            ),
        )
    })
}

/// Save the scenario source next to a run record so it can be replayed later.
pub fn save_run_scenario(store: &RunStore, run_id: &str, scenario_source: &str) -> Result<()> {
    std::fs::create_dir_all(store.runs_dir())
        .map_err(|e| TimeFaultError::io(format!("cannot create runs dir: {e}")))?;
    let path = store.runs_dir().join(format!("{run_id}.scenario.yaml"));
    std::fs::write(&path, scenario_source)
        .map_err(|e| TimeFaultError::io(format!("cannot save scenario source: {e}")))
}

/// Replay a recorded run and return the comparison plus an event window.
///
/// `from` and `to` are inclusive 1-based event sequence numbers; `step` is a
/// convenience for showing a single event.
pub fn replay_run(
    store: &RunStore,
    id_or_latest: &str,
    from: Option<u32>,
    to: Option<u32>,
    step: Option<u32>,
) -> Result<ReplayOutcome> {
    let original = store.load(id_or_latest)?;
    let scenario_source = load_run_scenario(store, &original.run_id)?;
    let doc = load_scenario(&scenario_source)?;

    // Replay without the external command: only time events and assertions.
    let opts = RunOptions {
        command: None,
        adapter: Some("engine".into()),
        reproduce_command: format!("timefault replay {}", original.run_id),
        protocol_dir: None,
    };
    let replayed = execute_scenario(&doc, &opts)?;

    let (event_stream_match, first_mismatch) = compare_events(&original.events, &replayed.events);
    let digest_match = original.event_digest == replayed.event_digest;
    // Digests are computed over the same canonical stream, so they must agree
    // with the element-wise comparison.
    let event_stream_match = event_stream_match && digest_match;

    let lo = step.or(from).unwrap_or(1);
    let hi = step.or(to).unwrap_or(u32::MAX);
    let window: Vec<EventRecord> = original
        .events
        .iter()
        .filter(|e| e.seq >= lo && e.seq <= hi)
        .cloned()
        .collect();

    Ok(ReplayOutcome {
        run_id: original.run_id.clone(),
        scenario_id: original.scenario.id.clone(),
        original_digest: original.event_digest.clone(),
        replayed_digest: replayed.event_digest.clone(),
        event_stream_match,
        original_status: original.status.as_str().to_string(),
        replayed_status: replayed.status.as_str().to_string(),
        original_events: original.events.len(),
        replayed_events: replayed.events.len(),
        first_mismatch,
        window,
        scope_note: "Replay reproduces the scenario's virtual time events deterministically (clock trajectory, assertions, scheduler simulation). External inputs of a test process — network, filesystem, randomness — are not captured and are not replayed.".into(),
    })
}

fn compare_events(a: &[EventRecord], b: &[EventRecord]) -> (bool, Option<usize>) {
    let n = a.len().min(b.len());
    for i in 0..n {
        let same = a[i].seq == b[i].seq
            && a[i].step == b[i].step
            && a[i].kind == b[i].kind
            && a[i].at_wall == b[i].at_wall
            && a[i].at_monotonic_nanos == b[i].at_monotonic_nanos
            && a[i].detail == b[i].detail;
        if !same {
            return (false, Some(i));
        }
    }
    if a.len() != b.len() {
        (false, Some(n))
    } else {
        (true, None)
    }
}

/// Verify that re-running the same scenario yields an identical event stream.
/// Used by the CLI `replay --verify` and by tests.
pub fn verify_determinism(scenario_source: &str, runs: usize) -> Result<bool> {
    let doc = load_scenario(scenario_source)?;
    let opts = RunOptions {
        command: None,
        adapter: Some("engine".into()),
        reproduce_command: String::new(),
        protocol_dir: None,
    };
    let first = execute_scenario(&doc, &opts)?;
    for _ in 1..runs {
        let next = execute_scenario(&doc, &opts)?;
        if next.event_digest != first.event_digest {
            return Ok(false);
        }
    }
    Ok(true)
}
