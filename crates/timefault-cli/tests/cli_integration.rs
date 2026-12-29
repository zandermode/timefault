use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let path =
            std::env::temp_dir().join(format!("timefault-it-{}-{}-{}", std::process::id(), tag, n));
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_timefault")
}

fn run_in(dir: &Path, args: &[&str]) -> Output {
    Command::new(bin())
        .args(args)
        .current_dir(dir)
        .env_remove("TIMEFAULT_HOME")
        .output()
        .expect("failed to run timefault")
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[test]
fn version_flag_works() {
    let o = Command::new(bin()).arg("--version").output().unwrap();
    assert!(o.status.success());
    assert!(stdout(&o).contains("timefault"));
}

#[test]
fn init_creates_scenarios_and_does_not_overwrite() {
    let dir = TempDir::new("init");
    let o = run_in(&dir.path, &["init"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let leap = dir.path.join("scenarios/calendar/leap-year.yaml");
    assert!(leap.is_file());
    assert!(dir.path.join("timefault.yaml").is_file());
    // Count yaml files written.
    let mut count = 0;
    for cat in [
        "calendar",
        "timezone",
        "clock",
        "scheduler",
        "security",
        "system",
    ] {
        let p = dir.path.join("scenarios").join(cat);
        if p.is_dir() {
            count += std::fs::read_dir(&p).unwrap().count();
        }
    }
    assert!(count >= 20, "expected >= 20 scenarios, got {count}");
    // Modify a file and re-run init: it must not be overwritten.
    std::fs::write(&leap, "# user edit\n").unwrap();
    let o2 = run_in(&dir.path, &["init"]);
    assert!(o2.status.success());
    assert_eq!(std::fs::read_to_string(&leap).unwrap(), "# user edit\n");
    // --force overwrites.
    let o3 = run_in(&dir.path, &["init", "--force"]);
    assert!(o3.status.success());
    assert_ne!(std::fs::read_to_string(&leap).unwrap(), "# user edit\n");
}

#[test]
fn scenarios_list_and_show() {
    let dir = TempDir::new("list");
    run_in(&dir.path, &["init"]);
    let o = run_in(&dir.path, &["scenarios", "list"]);
    assert!(o.status.success());
    let out = stdout(&o);
    assert!(out.contains("leap-year"));
    assert!(out.contains("dst-spring-forward"));
    assert!(out.contains("unix-2038-boundary"));
    let o = run_in(&dir.path, &["scenarios", "list", "--category", "clock"]);
    let out = stdout(&o);
    assert!(out.contains("clock-freeze"));
    assert!(!out.contains("leap-year"));
    let o = run_in(&dir.path, &["scenarios", "list", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert!(v.as_array().unwrap().len() >= 20);
    let o = run_in(&dir.path, &["scenarios", "show", "leap-year"]);
    assert!(o.status.success());
    assert!(stdout(&o).contains("scenario:"));
    let o = run_in(&dir.path, &["scenarios", "show", "does-not-exist"]);
    assert_eq!(o.status.code(), Some(2));
}

#[test]
fn validate_reports_valid_and_invalid() {
    let dir = TempDir::new("validate");
    run_in(&dir.path, &["init"]);
    let o = run_in(
        &dir.path,
        &[
            "validate",
            "scenarios/calendar/leap-year.yaml",
            "scenarios/timezone/dst-spring-forward.yaml",
        ],
    );
    assert!(o.status.success(), "{}", stdout(&o));
    assert!(stdout(&o).contains("is valid"));

    let bad = dir.path.join("bad.yaml");
    std::fs::write(
        &bad,
        r#"schema_version: "1.0"
scenario:
  id: Bad ID!
  name: ""
  category: timezone
environment:
  timezone: Mars/Phobos
  start: "not-a-date"
steps:
  - after: "-1m"
    assertions:
      - type: timezone_offset
        expected: "+9"
"#,
    )
    .unwrap();
    let o = run_in(&dir.path, &["validate", "bad.yaml"]);
    assert_eq!(o.status.code(), Some(2));
    let out = stdout(&o);
    assert!(out.contains("TF-E1002"));
    assert!(out.contains("/environment/timezone"));
    let o = run_in(&dir.path, &["validate", "bad.yaml", "--json"]);
    assert_eq!(o.status.code(), Some(2));
    let v: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(v[0]["valid"], false);
    assert!(v[0]["errors"].as_array().unwrap().len() >= 4);
}

#[test]
fn run_report_replay_flow() {
    let dir = TempDir::new("flow");
    run_in(&dir.path, &["init"]);
    let o = run_in(
        &dir.path,
        &["run", "--scenario", "scenarios/calendar/leap-year.yaml"],
    );
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));
    assert!(stdout(&o).contains("PASS"));

    // Run record is stored and `latest` resolves.
    let o = run_in(&dir.path, &["report", "latest", "--format", "json"]);
    assert!(o.status.success());
    let v: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(v["status"], "passed");
    assert_eq!(v["scenario"]["id"], "leap-year");
    let run_id = v["run_id"].as_str().unwrap().to_string();

    let o = run_in(
        &dir.path,
        &[
            "report",
            &run_id,
            "--format",
            "html",
            "--output",
            "report.html",
        ],
    );
    assert!(o.status.success(), "{}", stderr(&o));
    let html = std::fs::read_to_string(dir.path.join("report.html")).unwrap();
    assert!(html.contains("<!doctype html>"));
    assert!(html.contains("Leap Year February"));
    assert!(html.contains("Time Events"));

    let o = run_in(&dir.path, &["report", "latest", "--format", "junit"]);
    assert!(o.status.success());
    let xml = stdout(&o);
    assert!(xml.starts_with("<?xml"));
    assert!(xml.contains("<testsuite"));
    assert!(xml.contains("leap-year::leap-day"));

    let o = run_in(&dir.path, &["report", "latest", "--format", "markdown"]);
    assert!(o.status.success());
    assert!(stdout(&o).contains("# TimeFault Report"));

    // Replay: deterministic match.
    let o = run_in(&dir.path, &["replay", &run_id]);
    assert!(o.status.success(), "{}", stdout(&o));
    assert!(stdout(&o).contains("MATCH"));

    let o = run_in(&dir.path, &["replay", &run_id, "--step", "2", "--json"]);
    assert!(o.status.success());
    let v: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(v["event_stream_match"], true);
    let window = v["window"].as_array().unwrap();
    assert_eq!(window.len(), 1);
    assert_eq!(window[0]["seq"], 2);

    let o = run_in(&dir.path, &["replay", &run_id, "--from", "2", "--to", "4"]);
    assert!(o.status.success());
    let out = stdout(&o);
    assert!(out.contains("#2"));
    assert!(out.contains("#4"));
    assert!(!out.contains("#5 "));

    // Runs listing
    let o = run_in(&dir.path, &["runs"]);
    assert!(o.status.success());
    assert!(stdout(&o).contains(&run_id));
}

#[test]
fn failing_scenario_exit_code_and_junit_failure() {
    let dir = TempDir::new("fail");
    let scenario = dir.path.join("failing.yaml");
    std::fs::write(
        &scenario,
        r#"schema_version: "1.0"
scenario:
  id: failing-case
  name: Failing Case
  category: clock
  timeout: "20s"
environment:
  timezone: UTC
  start: "2027-01-01T00:00:00Z"
steps:
  - id: wrong-expectation
    assertions:
      - type: utc_time
        expected: "2030-01-01T00:00:00Z"
"#,
    )
    .unwrap();
    let o = run_in(&dir.path, &["run", "--scenario", "failing.yaml"]);
    assert_eq!(o.status.code(), Some(1), "{}", stdout(&o));
    assert!(stdout(&o).contains("FAIL"));
    let o = run_in(&dir.path, &["report", "latest", "--format", "junit"]);
    let xml = stdout(&o);
    assert!(xml.contains("<failure"));
    assert!(xml.contains("utc_time"));
    let o = run_in(&dir.path, &["report", "latest", "--format", "json"]);
    let v: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(v["failure_step"], "wrong-expectation");
}

#[test]
fn run_with_python_command_and_timeout() {
    let dir = TempDir::new("cmd");
    run_in(&dir.path, &["init"]);
    let o = run_in(
        &dir.path,
        &[
            "run",
            "--scenario",
            "scenarios/security/token-expiration.yaml",
            "--",
            "python",
            "-c",
            "import os; print('VIRTUAL_WALL=' + os.environ['TIMEFAULT_WALL_TIME'])",
        ],
    );
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));
    let out = stdout(&o);
    assert!(
        out.contains("VIRTUAL_WALL=2027-01-01T00:30:00+00:00"),
        "{out}"
    );
    assert!(out.contains("adapter  : python"));

    let o = run_in(
        &dir.path,
        &[
            "run",
            "--scenario",
            "scenarios/calendar/leap-year.yaml",
            "--timeout",
            "400ms",
            "--",
            "python",
            "-c",
            "import time; time.sleep(20)",
        ],
    );
    assert_eq!(o.status.code(), Some(1), "{}", stdout(&o));
    assert!(stdout(&o).contains("TIMED OUT"));
}

#[test]
fn unsupported_capability_exit_code() {
    let dir = TempDir::new("unsupported");
    run_in(&dir.path, &["init"]);
    let o = run_in(&dir.path, &["run", "--scenario", "x"]);
    assert_eq!(o.status.code(), Some(2), "unknown flag must be usage error");

    let o = run_in(
        &dir.path,
        &[
            "run",
            "--scenario",
            "scenarios/scheduler/scheduler-retry.yaml",
            "--adapter",
            "python",
        ],
    );
    assert_eq!(o.status.code(), Some(3), "{}", stdout(&o));
    assert!(stdout(&o).contains("UNSUPPORTED"));
    assert!(stdout(&o).contains("scheduler"));
}

#[test]
fn adapters_and_capabilities_commands() {
    let dir = TempDir::new("adapters");
    let o = run_in(&dir.path, &["adapters", "list"]);
    assert!(o.status.success());
    let out = stdout(&o);
    assert!(out.contains("python"));
    assert!(out.contains("node"));
    assert!(out.contains("java"));
    assert!(out.contains("go"));
    assert!(out.contains("dotnet"));
    assert!(out.contains("implemented"));

    let o = run_in(&dir.path, &["adapters", "inspect", "python", "--json"]);
    assert!(o.status.success());
    let v: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(v["id"], "python");
    assert_eq!(v["matrix"]["capabilities"]["wall_clock"]["supported"], true);
    assert_eq!(
        v["matrix"]["capabilities"]["async_timer"]["supported"],
        true
    );
    assert_eq!(v["matrix"]["capabilities"]["scheduler"]["supported"], false);

    let o = run_in(&dir.path, &["adapters", "inspect", "dotnet", "--json"]);
    assert!(o.status.success());
    let v: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(
        v["matrix"]["capabilities"]["async_timer"]["supported"],
        true
    );
    assert_eq!(
        v["matrix"]["capabilities"]["wall_clock_rollback"]["supported"],
        true
    );

    let o = run_in(&dir.path, &["adapters", "inspect", "nope"]);
    assert_eq!(o.status.code(), Some(2));

    let o = run_in(&dir.path, &["capabilities"]);
    assert!(o.status.success());
    let out = stdout(&o);
    assert!(out.contains("CAPABILITY"));
    assert!(out.contains("engine"));
    assert!(out.contains("monotonic_clock"));

    let o = run_in(&dir.path, &["capabilities", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert!(v["engine"].is_object());
    assert!(v["python"].is_object());
}

#[test]
fn run_builtin_id_without_local_files() {
    let dir = TempDir::new("builtin");
    let o = run_in(
        &dir.path,
        &["run", "--scenario", "unix-2038-boundary", "--no-store"],
    );
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));
    assert!(stdout(&o).contains("PASS"));
    // No store written with --no-store.
    assert!(!dir.path.join(".timefault").exists());
}

#[test]
fn dashboard_exports_static_html_for_recorded_runs() {
    let dir = TempDir::new("dashboard");
    // No runs yet: still writes a valid page with an empty run list.
    let out_empty = dir.path.join("out").join("empty.html");
    let o = run_in(
        &dir.path,
        &["dashboard", "--output", out_empty.to_str().unwrap()],
    );
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let empty = std::fs::read_to_string(&out_empty).unwrap();
    assert!(empty.contains("<title>TimeFault Dashboard</title>"));
    assert!(empty.contains("\"runs\":0") || empty.contains(">0</b>"));

    // Record a passing distributed run and a failing run, then export.
    let o = run_in(&dir.path, &["run", "--scenario", "clock-skew-cluster"]);
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));
    let o = run_in(
        &dir.path,
        &["run", "--scenario", "clock-skew-cluster", "--json"],
    );
    assert_eq!(o.status.code(), Some(0), "{}", stdout(&o));

    let out = dir.path.join("out").join("index.html");
    let o = run_in(
        &dir.path,
        &["dashboard", "--json", "--output", out.to_str().unwrap()],
    );
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let v: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(v["runs"], 2);
    assert_eq!(v["store_backend"], "sqlite");

    let html = std::fs::read_to_string(&out).unwrap();
    assert!(html.contains("TimeFault Dashboard"));
    assert!(html.contains("clock-skew-cluster"));
    assert!(html.contains("Cluster"));
    // Self-contained: no external scripts or stylesheets.
    assert!(!html.contains("http://"));
    assert!(!html.contains("https://"));
    assert!(!html.contains("<script src"));
    assert!(!html.contains("<link "));
    // Embedded JSON stays parseable and keeps the cluster report.
    let start =
        html.find("type=\"application/json\">").unwrap() + "type=\"application/json\">".len();
    let end = html[start..].find("</script>").unwrap() + start;
    let records: serde_json::Value = serde_json::from_str(&html[start..end]).unwrap();
    assert_eq!(records.as_array().unwrap().len(), 2);
    assert!(records[0]["cluster"]["nodes"].is_array());

    // Limit is honoured.
    let out1 = dir.path.join("out").join("one.html");
    let o = run_in(
        &dir.path,
        &[
            "dashboard",
            "--json",
            "--limit",
            "1",
            "--output",
            out1.to_str().unwrap(),
        ],
    );
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let v: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(v["runs"], 1);
}
