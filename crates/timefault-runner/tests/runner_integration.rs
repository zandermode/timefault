use std::time::Duration;

use timefault_core::Capability;
use timefault_runner::{execute_scenario, RunOptions, RunStatus};
use timefault_runtime::CommandSpec;
use timefault_scenario::{builtin_scenarios, load_scenario};

fn engine_opts() -> RunOptions {
    RunOptions {
        command: None,
        adapter: Some("engine".into()),
        reproduce_command: "timefault run --scenario <builtin>".into(),
        protocol_dir: None,
    }
}

#[test]
fn every_builtin_scenario_passes_engine_only() {
    for b in builtin_scenarios() {
        let doc = load_scenario(b.yaml).unwrap_or_else(|e| panic!("{}: {e}", b.id));
        let rec =
            execute_scenario(&doc, &engine_opts()).unwrap_or_else(|e| panic!("{}: {e}", b.id));
        assert_eq!(
            rec.status,
            RunStatus::Passed,
            "scenario {} failed: {:?}",
            b.id,
            rec.steps
                .iter()
                .filter(|s| !s.passed)
                .flat_map(|s| s.assertions.clone())
                .filter(|a| !a.passed)
                .collect::<Vec<_>>()
        );
        assert!(rec.failed_assertions() == 0);
        assert!(
            rec.total_assertions() > 0,
            "scenario {} has no assertions",
            b.id
        );
        assert!(!rec.events.is_empty());
        assert_eq!(rec.event_digest.len(), 64);
    }
}

#[test]
fn repeated_runs_are_deterministic() {
    for b in builtin_scenarios() {
        let doc = load_scenario(b.yaml).unwrap();
        let first = execute_scenario(&doc, &engine_opts()).unwrap();
        for _ in 0..2 {
            let next = execute_scenario(&doc, &engine_opts()).unwrap();
            assert_eq!(
                first.event_digest, next.event_digest,
                "digest differs for {}",
                b.id
            );
            assert_eq!(first.events.len(), next.events.len());
            assert_eq!(first.steps.len(), next.steps.len());
            for (a, b2) in first.events.iter().zip(next.events.iter()) {
                assert_eq!(a.kind, b2.kind);
                assert_eq!(a.at_wall, b2.at_wall);
                assert_eq!(a.at_monotonic_nanos, b2.at_monotonic_nanos);
                assert_eq!(a.detail, b2.detail);
            }
            assert_eq!(first.clock_history.len(), next.clock_history.len());
        }
    }
}

#[test]
fn unsupported_capability_is_reported_not_skipped() {
    // The Python adapter does not claim `scheduler`; a scheduler scenario run
    // through it must fail explicitly as unsupported.
    let doc = load_scenario(include_str!(
        "../../../scenarios/scheduler/scheduler-retry.yaml"
    ))
    .unwrap();
    let opts = RunOptions {
        command: None,
        adapter: Some("python".into()),
        reproduce_command: String::new(),
        protocol_dir: None,
    };
    let rec = execute_scenario(&doc, &opts).unwrap();
    assert_eq!(rec.status, RunStatus::Unsupported);
    assert!(rec
        .adapter
        .missing_capabilities
        .contains(&Capability::Scheduler));
    assert!(rec.error.unwrap().contains("scheduler"));
    assert!(rec.steps.is_empty());
}

#[test]
fn adapter_without_required_capability_is_unsupported() {
    // Java supports wall clocks and timers but not the engine-level scheduler
    // capability; a scheduler scenario run through it must be reported as
    // unsupported rather than silently skipped.
    let doc = load_scenario(include_str!(
        "../../../scenarios/scheduler/scheduler-retry.yaml"
    ))
    .unwrap();
    let opts = RunOptions {
        command: None,
        adapter: Some("java".into()),
        reproduce_command: String::new(),
        protocol_dir: None,
    };
    let rec = execute_scenario(&doc, &opts).unwrap();
    assert_eq!(rec.status, RunStatus::Unsupported);
    assert!(rec
        .adapter
        .missing_capabilities
        .contains(&Capability::Scheduler));

    // A calendar scenario only needs capabilities Java implements.
    let cal = load_scenario(include_str!("../../../scenarios/calendar/leap-year.yaml")).unwrap();
    let rec = execute_scenario(&cal, &opts).unwrap();
    assert_eq!(rec.status, RunStatus::Passed);
}

#[test]
fn python_command_receives_virtual_time_environment() {
    let doc = load_scenario(include_str!(
        "../../../scenarios/security/token-expiration.yaml"
    ))
    .unwrap();
    let opts = RunOptions {
        command: Some(CommandSpec {
            program: "python".into(),
            args: vec![
                "-c".into(),
                "import os; print(os.environ['TIMEFAULT_WALL_TIME']); print(os.environ['TIMEFAULT_TIMEZONE']); print(os.environ['TIMEFAULT_SCENARIO_ID'])".into(),
            ],
            timeout: Duration::from_secs(20),
            env: vec![],
            cwd: None,
        }),
        adapter: None,
        reproduce_command: String::new(),
        protocol_dir: None,
    };
    let rec = execute_scenario(&doc, &opts).unwrap();
    assert_eq!(rec.status, RunStatus::Passed, "{:?}", rec.error);
    assert_eq!(rec.adapter.id, "python");
    let cmd = rec.command.unwrap();
    assert_eq!(cmd.exit_code, Some(0));
    // Final wall of token-expiration is 2027-01-01T00:30:00Z after the rollback.
    assert!(
        cmd.stdout.contains("2027-01-01T00:30:00+00:00"),
        "stdout: {}",
        cmd.stdout
    );
    assert!(cmd.stdout.contains("UTC"));
    assert!(cmd.stdout.contains("token-expiration"));
}

#[test]
fn command_failure_propagates_exit_code() {
    let doc = load_scenario(include_str!("../../../scenarios/calendar/leap-year.yaml")).unwrap();
    let opts = RunOptions {
        command: Some(CommandSpec {
            program: "python".into(),
            args: vec!["-c".into(), "import sys; sys.exit(3)".into()],
            timeout: Duration::from_secs(20),
            env: vec![],
            cwd: None,
        }),
        adapter: None,
        reproduce_command: String::new(),
        protocol_dir: None,
    };
    let rec = execute_scenario(&doc, &opts).unwrap();
    assert_eq!(rec.status, RunStatus::Failed);
    assert_eq!(rec.command.unwrap().exit_code, Some(3));
    assert!(rec.error.unwrap().contains("code 3"));
}

#[test]
fn command_timeout_is_enforced() {
    let doc = load_scenario(include_str!("../../../scenarios/calendar/leap-year.yaml")).unwrap();
    let opts = RunOptions {
        command: Some(CommandSpec {
            program: "python".into(),
            args: vec!["-c".into(), "import time; time.sleep(30)".into()],
            timeout: Duration::from_millis(400),
            env: vec![],
            cwd: None,
        }),
        adapter: None,
        reproduce_command: String::new(),
        protocol_dir: None,
    };
    let started = std::time::Instant::now();
    let rec = execute_scenario(&doc, &opts).unwrap();
    assert_eq_timeout(&rec);
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "timeout took too long"
    );
}

fn assert_eq_timeout(rec: &timefault_runner::RunRecord) {
    assert_eq!(rec.status, RunStatus::Failed);
    let cmd = rec.command.as_ref().unwrap();
    assert!(cmd.timed_out);
    assert!(rec.error.as_deref().unwrap_or("").contains("timed out"));
}

#[test]
fn ambient_timefault_env_is_isolated() {
    std::env::set_var("TIMEFAULT_LEAK_TEST", "should-not-leak");
    let doc = load_scenario(include_str!("../../../scenarios/calendar/leap-year.yaml")).unwrap();
    let opts = RunOptions {
        command: Some(CommandSpec {
            program: "python".into(),
            args: vec![
                "-c".into(),
                "import os; print('LEAK' if 'TIMEFAULT_LEAK_TEST' in os.environ else 'CLEAN'); print(os.environ.get('TIMEFAULT_CHILD'))".into(),
            ],
            timeout: Duration::from_secs(20),
            env: vec![],
            cwd: None,
        }),
        adapter: None,
        reproduce_command: String::new(),
        protocol_dir: None,
    };
    let rec = execute_scenario(&doc, &opts).unwrap();
    let out = rec.command.unwrap().stdout;
    assert!(
        out.contains("CLEAN"),
        "ambient TIMEFAULT_* leaked into child: {out}"
    );
    assert!(out.contains('1'));
    std::env::remove_var("TIMEFAULT_LEAK_TEST");
}
