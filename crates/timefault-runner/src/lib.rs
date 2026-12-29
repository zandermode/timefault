//! Scenario execution engine.
//!
//! Executes a validated scenario on a deterministic virtual clock, records
//! every time event, evaluates assertions and optionally runs a user-supplied
//! test command inside the virtual-time environment.

pub mod assertions;
pub mod record;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use timefault_clock::{datetime_to_nanos, Clock, ClockSnapshot, VirtualClock};
use timefault_core::{Capability, CapabilityMatrix, CapabilityStatus, ErrorCode, TimeFaultError};
use timefault_distributed::ClusterSim;
use timefault_runtime::{
    detect_adapter_for_command, find_adapter, run_command, AdapterStatus, CommandSpec,
};
use timefault_scenario::{
    parse_duration, parse_non_negative_duration, parse_utc, MonoAction, ScenarioDocument,
    WallAction,
};
use timefault_scheduler::SchedulerSim;
use timefault_timezone::TZDATA_SOURCE;

pub use assertions::evaluate_assertion;
pub use record::*;

/// Options for executing a scenario.
#[derive(Debug, Clone, Default)]
pub struct RunOptions {
    /// User-supplied test command (never taken from the scenario file).
    pub command: Option<CommandSpec>,
    /// Explicit adapter id override (`engine`, `python`, `node`, ...).
    pub adapter: Option<String>,
    /// Command shown in the report to reproduce this run.
    pub reproduce_command: String,
    /// Directory where the adapter protocol file is written.
    pub protocol_dir: Option<PathBuf>,
}

/// Capability matrix of the in-process engine runtime.
pub fn engine_matrix() -> CapabilityMatrix {
    let mut capabilities = BTreeMap::new();
    for c in Capability::ALL {
        capabilities.insert(
            *c,
            CapabilityStatus {
                supported: true,
                note: "in-process virtual clock engine".into(),
            },
        );
    }
    CapabilityMatrix {
        adapter: "engine".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        capabilities,
        limitations: vec![
            "Engine-only runs evaluate scenario assertions in Rust; they do not inject time into a test process. Pass a test command after `--` to inject virtual time into Python or Node.js processes.".into(),
        ],
    }
}

fn make_run_id(started: DateTime<Utc>, scenario_id: &str) -> String {
    let ts = started.format("%Y%m%d-%H%M%S");
    let nanos = started.timestamp_subsec_nanos() % 0xFFFF;
    format!("{scenario_id}-{ts}-{nanos:04x}")
}

struct EventLog {
    events: Vec<EventRecord>,
}

impl EventLog {
    fn new() -> Self {
        Self { events: Vec::new() }
    }

    fn push(
        &mut self,
        step: Option<&str>,
        snap: &ClockSnapshot,
        kind: &str,
        detail: serde_json::Value,
    ) {
        let seq = self.events.len() as u32 + 1;
        self.events.push(EventRecord {
            seq,
            step: step.map(|s| s.to_string()),
            at_wall: snap.wall,
            at_monotonic_nanos: snap.monotonic_nanos,
            kind: kind.to_string(),
            detail,
        });
    }
}

/// Execute a validated scenario.
pub fn execute_scenario(
    doc: &ScenarioDocument,
    opts: &RunOptions,
) -> Result<RunRecord, TimeFaultError> {
    let started = Utc::now();
    let wall_clock_start = Instant::now();
    doc.validate()?;

    let env_tz = timefault_timezone::parse_timezone(&doc.environment.timezone)?;
    let start_wall = parse_utc(&doc.environment.start)?;
    let mono_start = match &doc.environment.monotonic_start {
        Some(s) => parse_non_negative_duration(s)?,
        None => chrono::Duration::zero(),
    };
    let seed = doc.scenario.seed.unwrap_or(0);
    let run_id = make_run_id(started, &doc.scenario.id);

    // --- adapter / capability resolution ---
    let adapter_id: String = if let Some(id) = &opts.adapter {
        id.clone()
    } else if let Some(cmd) = &opts.command {
        detect_adapter_for_command(&cmd.program).unwrap_or_else(|| "engine".to_string())
    } else {
        "engine".to_string()
    };

    let (adapter_info, missing) = resolve_adapter(&adapter_id, doc, opts, &run_id)?;

    let scenario_ref = ScenarioRef {
        id: doc.scenario.id.clone(),
        name: doc.scenario.name.clone(),
        description: doc.scenario.description.clone(),
        category: doc.scenario.category.as_str().to_string(),
        version: doc.scenario.version.clone(),
        tags: doc.scenario.tags.clone(),
        seed,
    };
    let environment = EnvironmentInfo {
        timezone: doc.environment.timezone.clone(),
        start: doc.environment.start.clone(),
        monotonic_start_nanos: mono_start.num_nanoseconds().unwrap_or(0).max(0) as u64,
        tzdata_source: TZDATA_SOURCE.to_string(),
        host_os: std::env::consts::OS.to_string(),
        host_arch: std::env::consts::ARCH.to_string(),
        tool_version: timefault_core::VERSION.to_string(),
    };

    if !missing.is_empty() {
        let list = missing
            .iter()
            .map(|c| c.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        return Ok(RunRecord {
            schema_version: timefault_core::SCHEMA_VERSION.to_string(),
            run_id,
            tool_version: timefault_core::VERSION.to_string(),
            status: RunStatus::Unsupported,
            scenario: scenario_ref,
            environment,
            adapter: adapter_info,
            started_at: started,
            duration_ms: wall_clock_start.elapsed().as_millis(),
            virtual_duration_nanos: 0,
            events: Vec::new(),
            steps: Vec::new(),
            clock_history: Vec::new(),
            scheduler: None,
            cluster: None,
            command: None,
            failure_step: None,
            error: Some(format!(
                "adapter `{adapter_id}` does not support required capabilities: {list}"
            )),
            reproduce_command: opts.reproduce_command.clone(),
            event_digest: RunRecord::compute_event_digest(&[]),
        });
    }

    // --- clock + scheduler setup ---
    let clock = VirtualClock::with_monotonic(
        start_wall,
        std::time::Duration::from_nanos(mono_start.num_nanoseconds().unwrap_or(0).max(0) as u64),
    );
    let mut sim = if doc.scheduler_enabled() {
        let cfg = doc.scheduler.as_ref().unwrap();
        Some(SchedulerSim::new(cfg, env_tz, start_wall)?)
    } else {
        None
    };

    let mut cluster = match &doc.cluster {
        Some(cfg) => Some(ClusterSim::new(start_wall, cfg)?),
        None => None,
    };

    let mut log = EventLog::new();
    let initial = clock.snapshot();
    log.push(
        None,
        &initial,
        "scenario_start",
        serde_json::json!({
            "scenario_id": doc.scenario.id,
            "timezone": doc.environment.timezone,
            "wall": initial.wall.to_rfc3339(),
            "monotonic_nanos": initial.monotonic_nanos,
            "seed": seed,
            "adapter": adapter_id,
        }),
    );

    let mut steps = Vec::new();
    let mut elapsed_nanos: i64 = 0;
    let mut failure_step: Option<String> = None;

    for (i, step) in doc.steps.iter().enumerate() {
        let step_id = step.id.clone().unwrap_or_else(|| format!("step-{}", i + 1));
        let after = match &step.after {
            Some(s) => parse_non_negative_duration(s)?,
            None => chrono::Duration::zero(),
        };
        let wall_before = clock.wall_now();
        let mono_before = clock.monotonic_now();

        if after > chrono::Duration::zero() {
            clock.advance_wall(after)?;
            if let Some(c) = cluster.as_mut() {
                c.advance_real(after)?;
            }
            elapsed_nanos += after.num_nanoseconds().unwrap_or(0);
            let snap = clock.snapshot();
            log.push(
                Some(&step_id),
                &snap,
                "step_advance",
                serde_json::json!({
                    "after": step.after,
                    "elapsed_nanos": elapsed_nanos,
                }),
            );
            if let Some(s) = sim.as_mut() {
                s.advance_to(snap.wall, snap.monotonic);
            }
        }

        // Wall-clock actions
        if let Some(action) = &step.wall_clock {
            apply_wall_action(action, &clock, &mut sim, &mut log, &step_id)?;
        }
        // Monotonic actions
        if let Some(action) = &step.monotonic_clock {
            apply_mono_action(action, &clock, &mut sim, &mut log, &step_id)?;
        }
        // Cluster actions (multi-node clock simulation)
        if let Some(action) = &step.cluster {
            let snap = clock.snapshot();
            match cluster.as_mut() {
                Some(c) => {
                    let effect = c.apply(action)?;
                    log.push(
                        Some(&step_id),
                        &snap,
                        "cluster",
                        serde_json::json!({
                            "action": effect.action,
                            "nodes": effect.nodes,
                            "detail": effect.detail,
                        }),
                    );
                }
                None => {
                    return Err(TimeFaultError::new(
                        ErrorCode::Validation,
                        "cluster action requires a top-level `cluster` definition",
                    ));
                }
            }
        }

        let snap = clock.snapshot();
        let history = clock.history();
        let mut results = Vec::new();
        for assertion in &step.assertions {
            let r = assertions::evaluate_assertion(
                assertion,
                &snap,
                &history,
                env_tz,
                sim.as_ref(),
                cluster.as_ref(),
            );
            log.push(
                Some(&step_id),
                &snap,
                "assertion",
                serde_json::json!({
                    "type": r.assertion_type,
                    "passed": r.passed,
                    "expected": r.expected,
                    "actual": r.actual,
                }),
            );
            results.push(r);
        }
        let passed = results.iter().all(|r| r.passed);
        if !passed && failure_step.is_none() {
            failure_step = Some(step_id.clone());
        }
        steps.push(StepResult {
            index: i,
            id: step_id,
            description: step.description.clone(),
            after_nanos: after.num_nanoseconds().unwrap_or(0),
            elapsed_nanos,
            wall_before,
            wall_after: snap.wall,
            monotonic_before_nanos: mono_before.as_nanos() as u64,
            monotonic_after_nanos: snap.monotonic_nanos,
            assertions: results,
            passed,
        });
    }

    let final_snap = clock.snapshot();
    log.push(
        None,
        &final_snap,
        "scenario_end",
        serde_json::json!({
            "wall": final_snap.wall.to_rfc3339(),
            "monotonic_nanos": final_snap.monotonic_nanos,
            "elapsed_nanos": elapsed_nanos,
        }),
    );

    // --- optional user test command ---
    let mut command_outcome = None;
    let mut status = if failure_step.is_some() {
        RunStatus::Failed
    } else {
        RunStatus::Passed
    };
    let mut error: Option<String> = None;

    if let Some(cmd) = &opts.command {
        let protocol_file = write_protocol_file(
            opts.protocol_dir.as_ref(),
            &run_id,
            doc,
            &final_snap,
            &log.events,
            seed,
            &adapter_id,
        );
        let mut env: Vec<(String, String)> = vec![
            ("TIMEFAULT_RUN_ID".into(), run_id.clone()),
            ("TIMEFAULT_SCENARIO_ID".into(), doc.scenario.id.clone()),
            (
                "TIMEFAULT_TIMEZONE".into(),
                doc.environment.timezone.clone(),
            ),
            ("TIMEFAULT_WALL_TIME".into(), final_snap.wall.to_rfc3339()),
            ("TIMEFAULT_START_WALL_TIME".into(), start_wall.to_rfc3339()),
            (
                "TIMEFAULT_MONOTONIC_NS".into(),
                final_snap.monotonic_nanos.to_string(),
            ),
            ("TIMEFAULT_SEED".into(), seed.to_string()),
            ("TIMEFAULT_ADAPTER".into(), adapter_id.clone()),
        ];
        if let Some(p) = &protocol_file {
            env.push((
                "TIMEFAULT_PROTOCOL_FILE".into(),
                p.to_string_lossy().into_owned(),
            ));
        }
        let mut effective = cmd.clone();
        effective.env.extend(env);
        log.push(
            None,
            &final_snap,
            "command",
            serde_json::json!({
                "program": effective.program,
                "args": effective.args,
                "timeout_ms": effective.timeout.as_millis(),
            }),
        );
        match run_command(&effective) {
            Ok(outcome) => {
                log.push(
                    None,
                    &final_snap,
                    "command_exit",
                    serde_json::json!({
                        "exit_code": outcome.exit_code,
                        "timed_out": outcome.timed_out,
                        "duration_ms": outcome.duration_ms,
                    }),
                );
                if outcome.timed_out {
                    status = RunStatus::Failed;
                    if error.is_none() {
                        error = Some(format!(
                            "test command timed out after {} ms",
                            effective.timeout.as_millis()
                        ));
                    }
                } else if outcome.exit_code != Some(0) {
                    status = RunStatus::Failed;
                    if error.is_none() {
                        error = Some(format!(
                            "test command exited with code {}",
                            outcome
                                .exit_code
                                .map(|c| c.to_string())
                                .unwrap_or_else(|| "unknown".into())
                        ));
                    }
                }
                command_outcome = Some(outcome);
            }
            Err(e) => {
                status = RunStatus::Error;
                error = Some(e.message);
            }
        }
    }

    let scheduler_report = sim.as_ref().map(|s| SchedulerReport {
        summaries: s.summaries(),
        records: s.records().to_vec(),
        duplicate_slots: s.duplicate_slots(),
    });
    let cluster_report = cluster.as_ref().map(|c| ClusterReport {
        nodes: c.snapshot(),
        messages: c.messages().to_vec(),
        partitions: c.partitions(),
    });

    let digest = RunRecord::compute_event_digest(&log.events);
    let duration_ms = wall_clock_start.elapsed().as_millis();

    Ok(RunRecord {
        schema_version: timefault_core::SCHEMA_VERSION.to_string(),
        run_id,
        tool_version: timefault_core::VERSION.to_string(),
        status,
        scenario: scenario_ref,
        environment,
        adapter: adapter_info,
        started_at: started,
        duration_ms,
        virtual_duration_nanos: elapsed_nanos,
        events: log.events,
        steps,
        clock_history: clock.history(),
        scheduler: scheduler_report,
        cluster: cluster_report,
        command: command_outcome,
        failure_step,
        error,
        reproduce_command: opts.reproduce_command.clone(),
        event_digest: digest,
    })
}

fn resolve_adapter(
    adapter_id: &str,
    doc: &ScenarioDocument,
    opts: &RunOptions,
    _run_id: &str,
) -> Result<(AdapterInfo, Vec<Capability>), TimeFaultError> {
    let required = doc.scenario.runtime_requirements.clone();
    let cmd_str = opts.command.as_ref().map(|c| {
        if c.args.is_empty() {
            c.program.clone()
        } else {
            format!("{} {}", c.program, c.args.join(" "))
        }
    });

    if adapter_id == "engine" {
        let matrix = engine_matrix();
        let missing = matrix.missing(&required);
        return Ok((
            AdapterInfo {
                id: "engine".into(),
                version: matrix.version.clone(),
                status: "implemented".into(),
                required_capabilities: required,
                supported_capabilities: matrix.supported(),
                missing_capabilities: missing.clone(),
                limitations: matrix.limitations.clone(),
                command: cmd_str,
            },
            missing,
        ));
    }

    let Some(desc) = find_adapter(adapter_id) else {
        return Err(TimeFaultError::new(
            ErrorCode::Validation,
            format!("unknown adapter `{adapter_id}`; run `timefault adapters list`"),
        ));
    };
    let missing = desc.matrix.missing(&required);
    let status = match desc.status {
        AdapterStatus::Implemented => "implemented",
        AdapterStatus::Partial => "partial",
        AdapterStatus::Planned => "planned",
    };
    let mut limitations = desc.matrix.limitations.clone();
    if desc.status == AdapterStatus::Planned {
        limitations.insert(
            0,
            "adapter package is planned and not implemented yet".into(),
        );
        let mut all_missing = missing.clone();
        for c in &required {
            if !all_missing.contains(c) {
                all_missing.push(*c);
            }
        }
        return Ok((
            AdapterInfo {
                id: desc.id,
                version: desc.version,
                status: status.into(),
                required_capabilities: required,
                supported_capabilities: desc.matrix.supported(),
                missing_capabilities: all_missing.clone(),
                limitations,
                command: cmd_str,
            },
            all_missing,
        ));
    }
    Ok((
        AdapterInfo {
            id: desc.id,
            version: desc.version,
            status: status.into(),
            required_capabilities: required,
            supported_capabilities: desc.matrix.supported(),
            missing_capabilities: missing.clone(),
            limitations,
            command: cmd_str,
        },
        missing,
    ))
}

fn apply_wall_action(
    action: &WallAction,
    clock: &VirtualClock,
    sim: &mut Option<SchedulerSim>,
    log: &mut EventLog,
    step_id: &str,
) -> Result<(), TimeFaultError> {
    let before = clock.snapshot();
    let mut advance_sim = true;
    let (kind, detail): (&str, serde_json::Value) = match action {
        WallAction::Advance { duration } => {
            let d = parse_non_negative_duration(duration)?;
            clock.advance_wall(d)?;
            (
                "wall_advance",
                serde_json::json!({ "duration": duration, "nanos": d.num_nanoseconds() }),
            )
        }
        WallAction::Rewind { duration } => {
            let d = parse_non_negative_duration(duration)?;
            clock.rewind_wall(d)?;
            (
                "wall_rewind",
                serde_json::json!({ "duration": duration, "nanos": d.num_nanoseconds() }),
            )
        }
        WallAction::Jump { duration } => {
            let d = parse_duration(duration)?;
            clock.jump_wall(d)?;
            advance_sim = d > chrono::Duration::zero();
            (
                "wall_jump",
                serde_json::json!({ "duration": duration, "nanos": d.num_nanoseconds() }),
            )
        }
        WallAction::Set { to } => {
            let t = parse_utc(to)?;
            clock.set_wall(t)?;
            advance_sim = t > before.wall;
            ("wall_set", serde_json::json!({ "to": to }))
        }
        WallAction::Freeze => {
            clock.freeze();
            advance_sim = false;
            ("freeze", serde_json::json!({}))
        }
        WallAction::Unfreeze => {
            clock.unfreeze();
            advance_sim = false;
            ("unfreeze", serde_json::json!({}))
        }
        WallAction::Rate { rate } => {
            clock.set_rate(*rate)?;
            advance_sim = false;
            ("rate", serde_json::json!({ "rate": rate }))
        }
        WallAction::Drift { drift_ppm } => {
            clock.set_drift_ppm(*drift_ppm)?;
            advance_sim = false;
            ("drift", serde_json::json!({ "drift_ppm": drift_ppm }))
        }
        WallAction::Tick { real } => {
            let d = parse_non_negative_duration(real)?;
            clock.tick(std::time::Duration::from_nanos(
                d.num_nanoseconds().unwrap_or(0).max(0) as u64,
            ))?;
            ("tick", serde_json::json!({ "real": real }))
        }
        WallAction::NtpOffset { offset } => {
            let d = parse_duration(offset)?;
            clock.jump_wall(d)?;
            advance_sim = d > chrono::Duration::zero();
            (
                "ntp_offset",
                serde_json::json!({ "offset": offset, "virtual_only": true }),
            )
        }
        WallAction::SyncDelay { duration } => {
            let d = parse_non_negative_duration(duration)?;
            clock.advance_monotonic(d)?;
            advance_sim = false;
            (
                "ntp_sync_delay",
                serde_json::json!({ "duration": duration, "virtual_only": true }),
            )
        }
    };
    let after = clock.snapshot();
    log.push(
        Some(step_id),
        &after,
        kind,
        serde_json::json!({
            "action": detail,
            "wall_before": before.wall.to_rfc3339(),
            "wall_after": after.wall.to_rfc3339(),
            "monotonic_before_nanos": before.monotonic_nanos,
            "monotonic_after_nanos": after.monotonic_nanos,
        }),
    );
    if advance_sim {
        if let Some(s) = sim.as_mut() {
            s.advance_to(after.wall, after.monotonic);
        }
    }
    Ok(())
}

fn apply_mono_action(
    action: &MonoAction,
    clock: &VirtualClock,
    sim: &mut Option<SchedulerSim>,
    log: &mut EventLog,
    step_id: &str,
) -> Result<(), TimeFaultError> {
    let before = clock.snapshot();
    let (kind, detail) = match action {
        MonoAction::Advance { duration } => {
            let d = parse_non_negative_duration(duration)?;
            clock.advance_monotonic(d)?;
            (
                "monotonic_advance",
                serde_json::json!({ "duration": duration, "nanos": d.num_nanoseconds() }),
            )
        }
        MonoAction::Freeze => {
            clock.freeze();
            ("monotonic_freeze", serde_json::json!({}))
        }
        MonoAction::Unfreeze => {
            clock.unfreeze();
            ("monotonic_unfreeze", serde_json::json!({}))
        }
    };
    let after = clock.snapshot();
    log.push(
        Some(step_id),
        &after,
        kind,
        serde_json::json!({
            "action": detail,
            "wall_before": before.wall.to_rfc3339(),
            "wall_after": after.wall.to_rfc3339(),
            "monotonic_before_nanos": before.monotonic_nanos,
            "monotonic_after_nanos": after.monotonic_nanos,
        }),
    );
    if let Some(s) = sim.as_mut() {
        s.advance_to(after.wall, after.monotonic);
    }
    Ok(())
}

fn write_protocol_file(
    dir: Option<&PathBuf>,
    run_id: &str,
    doc: &ScenarioDocument,
    final_snap: &ClockSnapshot,
    events: &[EventRecord],
    seed: u64,
    adapter: &str,
) -> Option<PathBuf> {
    let dir = dir?;
    if std::fs::create_dir_all(dir).is_err() {
        return None;
    }
    let path = dir.join(format!("{run_id}.json"));
    let body = serde_json::json!({
        "schema_version": timefault_core::SCHEMA_VERSION,
        "run_id": run_id,
        "scenario_id": doc.scenario.id,
        "timezone": doc.environment.timezone,
        "seed": seed,
        "adapter": adapter,
        "final_wall": final_snap.wall.to_rfc3339(),
        "final_wall_unix_nanos": final_snap.wall_unix_nanos,
        "final_monotonic_nanos": final_snap.monotonic_nanos,
        "events": events,
    });
    std::fs::write(&path, serde_json::to_vec_pretty(&body).unwrap_or_default()).ok()?;
    Some(path)
}

/// Helper used by tests and adapters: convert a `DateTime<Utc>` to nanos.
pub fn wall_to_nanos(dt: DateTime<Utc>) -> i64 {
    datetime_to_nanos(dt)
}

/// Parse a timezone name, re-exported for convenience.
pub fn parse_tz(name: &str) -> Result<Tz, TimeFaultError> {
    timefault_timezone::parse_timezone(name)
}
