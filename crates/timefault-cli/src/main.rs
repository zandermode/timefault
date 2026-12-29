use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::{Args, Parser, Subcommand};
use timefault_core::{Capability, ErrorCode, Result, TimeFaultError};
use timefault_replay::{compare_records, replay_run};
use timefault_report::{render, render_dashboard, ReportFormat, RunStore};
use timefault_runner::{engine_matrix, execute_scenario, RunOptions, RunRecord, RunStatus};
use timefault_runtime::{all_adapters, find_adapter, AdapterStatus, CommandSpec};
use timefault_scenario::{
    builtin_scenarios, find_builtin, load_scenario, parse_duration, parse_non_negative_duration,
    parse_scenario, ScenarioDocument,
};

const DEFAULT_TIMEOUT: &str = "60s";

#[derive(Parser, Debug)]
#[command(
    name = "timefault",
    version,
    about = "TimeFault — Temporal Chaos Testing Infrastructure",
    long_about = "Break Time Before Time Breaks Your Software.\n\nTimeFault runs temporal fault-injection scenarios on a process-level virtual clock, evaluates timezone / calendar / scheduler assertions, and reports results in a single cross-language format. It never modifies the host system clock."
)]
struct Cli {
    /// Emit machine-readable JSON where supported.
    #[arg(long, global = true)]
    json: bool,

    /// Show detailed output (command stdout/stderr, extra context).
    #[arg(long, short, global = true)]
    verbose: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Create a TimeFault project in the current directory (scenarios/ + config).
    Init(InitArgs),
    /// Browse and inspect temporal scenarios.
    Scenarios {
        #[command(subcommand)]
        command: ScenariosCmd,
    },
    /// Validate scenario YAML/JSON files against the TimeFault schema.
    Validate(ValidateArgs),
    /// Run a scenario, optionally inside a user-supplied test command.
    Run(RunArgs),
    /// Render a report for a recorded run.
    Report(ReportArgs),
    /// Deterministically replay the time events of a recorded run.
    Replay(ReplayArgs),
    /// List runtime adapters and their capability matrices.
    Adapters {
        #[command(subcommand)]
        command: AdaptersCmd,
    },
    /// Show the capability matrix across the engine and adapters.
    Capabilities(CapabilitiesArgs),
    /// List recorded runs in the local store.
    Runs(RunsArgs),
    /// Export a self-contained static HTML dashboard for recorded runs, or
    /// serve it locally with `--serve`.
    Dashboard(DashboardArgs),
    /// Compare two recorded runs (event stream, assertions, clock history,
    /// cluster state). Exits with status 1 when the runs differ.
    Compare(CompareArgs),
}

#[derive(Args, Debug)]
struct CompareArgs {
    /// First run: run id, `latest`, or a path to a result JSON file.
    a: String,
    /// Second run: run id, `latest`, or a path to a result JSON file.
    b: String,
}

#[derive(Args, Debug)]
struct InitArgs {
    /// Target directory (defaults to the current directory).
    #[arg(long, default_value = ".")]
    dir: PathBuf,
    /// Overwrite existing scenario files.
    #[arg(long)]
    force: bool,
}

#[derive(Subcommand, Debug)]
enum ScenariosCmd {
    /// List built-in and local scenarios.
    List {
        #[arg(long)]
        category: Option<String>,
    },
    /// Show a scenario's YAML definition and metadata.
    Show { id: String },
}

#[derive(Args, Debug)]
struct ValidateArgs {
    /// Scenario files to validate.
    #[arg(required = true)]
    files: Vec<PathBuf>,
}

#[derive(Args, Debug)]
struct RunArgs {
    /// Scenario file path or built-in scenario id.
    #[arg(long)]
    scenario: String,
    /// Timeout for the user test command (e.g. 60s, 5m). Overrides scenario.timeout.
    #[arg(long)]
    timeout: Option<String>,
    /// Force a runtime adapter (engine, python, node, ...).
    #[arg(long)]
    adapter: Option<String>,
    /// Do not write the run record to .timefault/.
    #[arg(long)]
    no_store: bool,
    /// After running, also render a report in this format to stdout (json|markdown|junit|html).
    #[arg(long)]
    format: Option<String>,
    /// Test command to run inside the virtual-time environment (after `--`).
    #[arg(last = true, allow_hyphen_values = true)]
    command: Vec<String>,
}

#[derive(Args, Debug)]
struct ReportArgs {
    /// Run id or `latest` (default).
    #[arg(default_value = "latest")]
    id: String,
    /// Report format: json, markdown, junit, html.
    #[arg(long, default_value = "markdown")]
    format: String,
    /// Write the report to a file instead of stdout.
    #[arg(long, short)]
    output: Option<PathBuf>,
}

#[derive(Args, Debug)]
struct ReplayArgs {
    /// Run id or `latest`.
    id: String,
    /// Show a single event by sequence number.
    #[arg(long)]
    step: Option<u32>,
    /// First event sequence number to show.
    #[arg(long)]
    from: Option<u32>,
    /// Last event sequence number to show.
    #[arg(long)]
    to: Option<u32>,
}

#[derive(Subcommand, Debug)]
enum AdaptersCmd {
    /// List all adapters with status and detection result.
    List,
    /// Show an adapter's capability matrix and limitations.
    Inspect { id: String },
}

#[derive(Args, Debug)]
struct CapabilitiesArgs {
    /// Show a single adapter (or `engine`).
    #[arg(long)]
    adapter: Option<String>,
}

#[derive(Args, Debug)]
struct DashboardArgs {
    /// Output HTML file (parent directories are created if needed).
    #[arg(long, short, default_value = "timefault-dashboard.html")]
    output: PathBuf,
    /// Maximum number of most recent runs to include.
    #[arg(long, default_value_t = 50)]
    limit: usize,
    /// Serve the dashboard over HTTP instead of writing a static file. The
    /// page is regenerated from the run store on every request.
    #[arg(long)]
    serve: bool,
    /// Address to bind when serving.
    #[arg(long, default_value = "127.0.0.1")]
    host: String,
    /// Port to listen on when serving (0 picks a free port).
    #[arg(long, default_value_t = 7878)]
    port: u16,
}

#[derive(Args, Debug)]
struct RunsArgs {
    /// Limit number of rows.
    #[arg(long, default_value_t = 20)]
    limit: usize,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match dispatch(&cli) {
        Ok(code) => ExitCode::from(code as u8),
        Err(e) => {
            if cli.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&e.to_json()).unwrap_or_default()
                );
            } else {
                eprintln!(
                    "error [{code}]: {msg}{path}",
                    code = e.code,
                    msg = e.message,
                    path = e
                        .path
                        .as_ref()
                        .map(|p| format!(" (at {p})"))
                        .unwrap_or_default()
                );
            }
            ExitCode::from(e.exit_code() as u8)
        }
    }
}

fn dispatch(cli: &Cli) -> Result<i32> {
    match &cli.command {
        Commands::Init(a) => cmd_init(a, cli),
        Commands::Scenarios { command } => match command {
            ScenariosCmd::List { category } => cmd_scenarios_list(category.as_deref(), cli),
            ScenariosCmd::Show { id } => cmd_scenarios_show(id, cli),
        },
        Commands::Validate(a) => cmd_validate(a, cli),
        Commands::Run(a) => cmd_run(a, cli),
        Commands::Report(a) => cmd_report(a, cli),
        Commands::Replay(a) => cmd_replay(a, cli),
        Commands::Adapters { command } => match command {
            AdaptersCmd::List => cmd_adapters_list(cli),
            AdaptersCmd::Inspect { id } => cmd_adapters_inspect(id, cli),
        },
        Commands::Capabilities(a) => cmd_capabilities(a, cli),
        Commands::Runs(a) => cmd_runs(a, cli),
        Commands::Dashboard(a) => cmd_dashboard(a, cli),
        Commands::Compare(a) => cmd_compare(a, cli),
    }
}

fn store_root() -> PathBuf {
    match std::env::var_os("TIMEFAULT_HOME") {
        Some(p) => PathBuf::from(p),
        None => PathBuf::from(".timefault"),
    }
}

fn store() -> RunStore {
    RunStore::new(store_root())
}

// ---------------------------------------------------------------------------
// init
// ---------------------------------------------------------------------------

fn cmd_init(a: &InitArgs, cli: &Cli) -> Result<i32> {
    let root = &a.dir;
    std::fs::create_dir_all(root)
        .map_err(|e| TimeFaultError::io(format!("cannot create {}: {e}", root.display())))?;
    let mut written = Vec::new();
    let mut skipped = Vec::new();
    for s in builtin_scenarios() {
        let dir = root.join("scenarios").join(s.category.as_str());
        std::fs::create_dir_all(&dir)
            .map_err(|e| TimeFaultError::io(format!("cannot create {}: {e}", dir.display())))?;
        let path = dir.join(format!("{}.yaml", s.id));
        if path.exists() && !a.force {
            skipped.push(path);
            continue;
        }
        std::fs::write(&path, s.yaml)
            .map_err(|e| TimeFaultError::io(format!("cannot write {}: {e}", path.display())))?;
        written.push(path);
    }
    let config_path = root.join("timefault.yaml");
    if !config_path.exists() || a.force {
        let cfg = "version: \"1.0\"\nscenarios_dir: scenarios\ndefault_timeout: 60s\n";
        std::fs::write(&config_path, cfg)
            .map_err(|e| TimeFaultError::io(format!("cannot write timefault.yaml: {e}")))?;
        written.push(config_path);
    } else {
        skipped.push(config_path);
    }
    let gitignore = root.join(".gitignore");
    if !gitignore.exists() {
        let _ = std::fs::write(&gitignore, ".timefault/\n");
    }

    if cli.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "initialized": true,
                "dir": root,
                "written": written,
                "skipped": skipped,
            }))
            .unwrap()
        );
    } else {
        println!("Initialized TimeFault project in {}", root.display());
        println!(
            "  scenarios written : {}",
            written.iter().filter(|p| p.starts_with_scenarios()).count()
        );
        println!("  files skipped     : {}", skipped.len());
        println!();
        println!("Next steps:");
        println!("  timefault scenarios list");
        println!("  timefault run --scenario scenarios/calendar/leap-year.yaml");
        println!("  timefault run --scenario scenarios/calendar/leap-year.yaml -- pytest tests/");
    }
    Ok(0)
}

trait PathExt {
    fn starts_with_scenarios(&self) -> bool;
}
impl PathExt for PathBuf {
    fn starts_with_scenarios(&self) -> bool {
        self.components().any(|c| c.as_os_str() == "scenarios")
    }
}

// ---------------------------------------------------------------------------
// scenarios list / show
// ---------------------------------------------------------------------------

struct ScenarioEntry {
    id: String,
    name: String,
    category: String,
    version: String,
    description: Option<String>,
    tags: Vec<String>,
    requirements: Vec<Capability>,
    source: String,
    yaml: String,
}

fn local_scenario_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
        entries.sort();
        for p in entries {
            if p.is_dir() {
                walk(&p, out);
            } else if matches!(
                p.extension().and_then(|e| e.to_str()),
                Some("yaml") | Some("yml") | Some("json")
            ) {
                out.push(p);
            }
        }
    }
    walk(dir, &mut out);
    out
}

fn collect_entries() -> Vec<ScenarioEntry> {
    let mut map: std::collections::BTreeMap<String, ScenarioEntry> =
        std::collections::BTreeMap::new();
    for b in builtin_scenarios() {
        if let Ok(doc) = parse_scenario(b.yaml) {
            map.insert(
                b.id.to_string(),
                ScenarioEntry {
                    id: doc.scenario.id.clone(),
                    name: doc.scenario.name.clone(),
                    category: doc.scenario.category.as_str().to_string(),
                    version: doc.scenario.version.clone(),
                    description: doc.scenario.description.clone(),
                    tags: doc.scenario.tags.clone(),
                    requirements: doc.scenario.runtime_requirements.clone(),
                    source: "builtin".into(),
                    yaml: b.yaml.to_string(),
                },
            );
        }
    }
    for p in local_scenario_files(Path::new("scenarios")) {
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        let Ok(doc) = parse_scenario(&text) else {
            continue;
        };
        map.insert(
            doc.scenario.id.clone(),
            ScenarioEntry {
                id: doc.scenario.id.clone(),
                name: doc.scenario.name.clone(),
                category: doc.scenario.category.as_str().to_string(),
                version: doc.scenario.version.clone(),
                description: doc.scenario.description.clone(),
                tags: doc.scenario.tags.clone(),
                requirements: doc.scenario.runtime_requirements.clone(),
                source: p.display().to_string(),
                yaml: text,
            },
        );
    }
    map.into_values().collect()
}

fn cmd_scenarios_list(category: Option<&str>, cli: &Cli) -> Result<i32> {
    let entries: Vec<ScenarioEntry> = collect_entries()
        .into_iter()
        .filter(|e| category.map(|c| e.category == c).unwrap_or(true))
        .collect();
    if cli.json {
        let arr: Vec<serde_json::Value> = entries
            .iter()
            .map(|e| {
                serde_json::json!({
                    "id": e.id,
                    "name": e.name,
                    "category": e.category,
                    "version": e.version,
                    "description": e.description,
                    "tags": e.tags,
                    "runtime_requirements": e.requirements,
                    "source": e.source,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&arr).unwrap());
        return Ok(0);
    }
    if entries.is_empty() {
        println!("No scenarios found.");
        return Ok(0);
    }
    let id_w = entries.iter().map(|e| e.id.len()).max().unwrap_or(2).max(2);
    let cat_w = entries
        .iter()
        .map(|e| e.category.len())
        .max()
        .unwrap_or(8)
        .max(8);
    println!(
        "{:<id_w$}  {:<cat_w$}  {:<10}  NAME",
        "ID", "CATEGORY", "SOURCE"
    );
    println!(
        "{:<id_w$}  {:<cat_w$}  {:<10}  ----",
        "-".repeat(id_w),
        "-".repeat(cat_w),
        "----------"
    );
    for e in &entries {
        let src = if e.source == "builtin" {
            "builtin".to_string()
        } else {
            "local".to_string()
        };
        println!(
            "{:<id_w$}  {:<cat_w$}  {:<10}  {}",
            e.id, e.category, src, e.name
        );
    }
    println!(
        "\n{} scenario(s). Run `timefault scenarios show <id>` for details.",
        entries.len()
    );
    Ok(0)
}

fn cmd_scenarios_show(id: &str, cli: &Cli) -> Result<i32> {
    let entry = collect_entries()
        .into_iter()
        .find(|e| e.id == id)
        .ok_or_else(|| {
            TimeFaultError::new(
                ErrorCode::NotFound,
                format!("scenario `{id}` not found; run `timefault scenarios list`"),
            )
        })?;
    if cli.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "id": entry.id,
                "name": entry.name,
                "category": entry.category,
                "version": entry.version,
                "description": entry.description,
                "tags": entry.tags,
                "runtime_requirements": entry.requirements,
                "source": entry.source,
            }))
            .unwrap()
        );
    } else {
        println!("{} — {}", entry.id, entry.name);
        println!("category: {}", entry.category);
        println!("version : {}", entry.version);
        println!("source  : {}", entry.source);
        if let Some(d) = &entry.description {
            println!("about   : {d}");
        }
        let req: Vec<String> = entry
            .requirements
            .iter()
            .map(|c| c.as_str().to_string())
            .collect();
        println!(
            "requires: {}",
            if req.is_empty() {
                "(none)".into()
            } else {
                req.join(", ")
            }
        );
        println!();
        println!("{}", entry.yaml);
    }
    Ok(0)
}

// ---------------------------------------------------------------------------
// validate
// ---------------------------------------------------------------------------

fn cmd_validate(a: &ValidateArgs, cli: &Cli) -> Result<i32> {
    let mut results = Vec::new();
    let mut any_invalid = false;
    for file in &a.files {
        let (valid, errors) = match std::fs::read_to_string(file) {
            Err(e) => (
                false,
                vec![TimeFaultError::io(format!(
                    "cannot read {}: {e}",
                    file.display()
                ))],
            ),
            Ok(text) => match parse_scenario(&text) {
                Err(e) => (false, vec![e]),
                Ok(doc) => {
                    let errs = doc.validate_all();
                    (errs.is_empty(), errs)
                }
            },
        };
        if !valid {
            any_invalid = true;
        }
        results.push((file.clone(), valid, errors));
    }
    if cli.json {
        let arr: Vec<serde_json::Value> = results
            .iter()
            .map(|(path, valid, errs)| {
                serde_json::json!({
                    "path": path,
                    "valid": valid,
                    "errors": errs.iter().map(|e| e.to_json()).collect::<Vec<_>>(),
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&arr).unwrap());
    } else {
        for (path, valid, errs) in &results {
            if *valid {
                println!("✓ {} is valid", path.display());
            } else {
                println!("✗ {} is invalid", path.display());
                for e in errs {
                    println!(
                        "  - [{code}] {msg}{at}",
                        code = e.code,
                        msg = e.message,
                        at = e
                            .path
                            .as_ref()
                            .map(|p| format!(" (at {p})"))
                            .unwrap_or_default()
                    );
                }
            }
        }
    }
    Ok(if any_invalid { 2 } else { 0 })
}

// ---------------------------------------------------------------------------
// run
// ---------------------------------------------------------------------------

fn resolve_scenario(spec: &str) -> Result<(String, String)> {
    let p = Path::new(spec);
    if p.is_file() {
        let text = std::fs::read_to_string(p)
            .map_err(|e| TimeFaultError::io(format!("cannot read {}: {e}", p.display())))?;
        return Ok((spec.to_string(), text));
    }
    if let Some(b) = find_builtin(spec) {
        return Ok((spec.to_string(), b.yaml.to_string()));
    }
    Err(TimeFaultError::new(
        ErrorCode::NotFound,
        format!("scenario `{spec}` is neither an existing file nor a built-in scenario id"),
    ))
}

fn cmd_run(a: &RunArgs, cli: &Cli) -> Result<i32> {
    let (scenario_label, source) = resolve_scenario(&a.scenario)?;
    let doc: ScenarioDocument = load_scenario(&source)?;

    let timeout_str = a
        .timeout
        .clone()
        .or_else(|| doc.scenario.timeout.clone())
        .unwrap_or_else(|| DEFAULT_TIMEOUT.to_string());
    let timeout_dur = parse_non_negative_duration(&timeout_str)?;
    let timeout = Duration::from_nanos(timeout_dur.num_nanoseconds().unwrap_or(0).max(1) as u64);

    let command = if a.command.is_empty() {
        None
    } else {
        Some(CommandSpec {
            program: a.command[0].clone(),
            args: a.command[1..].to_vec(),
            timeout,
            env: Vec::new(),
            cwd: None,
        })
    };

    let reproduce_command = {
        let mut s = format!("timefault run --scenario {scenario_label}");
        if let Some(ad) = &a.adapter {
            s.push_str(&format!(" --adapter {ad}"));
        }
        if !a.command.is_empty() {
            s.push_str(" -- ");
            s.push_str(&a.command.join(" "));
        }
        s
    };

    let st = store();
    let opts = RunOptions {
        command,
        adapter: a.adapter.clone(),
        reproduce_command,
        protocol_dir: Some(st.root().join("protocol")),
    };

    let record = execute_scenario(&doc, &opts)?;

    if !a.no_store {
        st.save(&record)?;
        timefault_replay::save_run_scenario(&st, &record.run_id, &source)?;
    }

    let code = match record.status {
        RunStatus::Passed => 0,
        RunStatus::Failed => 1,
        RunStatus::Unsupported => 3,
        RunStatus::Error => 5,
    };

    if let Some(fmt) = &a.format {
        let format = ReportFormat::parse(fmt).ok_or_else(|| {
            TimeFaultError::new(ErrorCode::Usage, format!("unknown report format `{fmt}`"))
        })?;
        println!("{}", render(&record, format)?);
        return Ok(code);
    }

    if cli.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&record).unwrap_or_default()
        );
        return Ok(code);
    }

    print_run_summary(&record, cli.verbose);
    Ok(code)
}

fn print_run_summary(rec: &RunRecord, verbose: bool) {
    let icon = match rec.status {
        RunStatus::Passed => "PASS",
        RunStatus::Failed => "FAIL",
        RunStatus::Unsupported => "UNSUPPORTED",
        RunStatus::Error => "ERROR",
    };
    println!("{icon}  {} ({})", rec.scenario.name, rec.scenario.id);
    println!("  run id   : {}", rec.run_id);
    println!("  adapter  : {} ({})", rec.adapter.id, rec.adapter.status);
    println!("  timezone : {}", rec.environment.timezone);
    println!(
        "  assertions: {} passed, {} failed",
        rec.total_assertions() - rec.failed_assertions(),
        rec.failed_assertions()
    );
    if let Some(err) = &rec.error {
        println!("  error    : {err}");
    }
    if !rec.adapter.missing_capabilities.is_empty() {
        let m: Vec<&str> = rec
            .adapter
            .missing_capabilities
            .iter()
            .map(|c| c.as_str())
            .collect();
        println!("  missing  : {}", m.join(", "));
    }
    println!();
    for st in &rec.steps {
        let mark = if st.passed { "✓" } else { "✗" };
        println!(
            "{mark} step {} [{}]  after {}  wall {}  mono {}",
            st.id,
            st.index + 1,
            timefault_scenario::format_nanos(st.after_nanos),
            st.wall_after
                .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true),
            timefault_scenario::format_nanos(st.monotonic_after_nanos as i64)
        );
        for a in &st.assertions {
            if !a.passed {
                println!(
                    "    ✗ {}: expected `{}`, got `{}`{}",
                    a.assertion_type,
                    a.expected,
                    a.actual,
                    a.message
                        .as_ref()
                        .map(|m| format!(" — {m}"))
                        .unwrap_or_default()
                );
            } else if verbose {
                println!("    ✓ {}: {} ({})", a.assertion_type, a.expected, a.actual);
            }
        }
    }
    if let Some(cmd) = &rec.command {
        println!();
        println!(
            "command: {} {}  (exit {:?}, {} ms{})",
            cmd.program,
            cmd.args.join(" "),
            cmd.exit_code,
            cmd.duration_ms,
            if cmd.timed_out { ", TIMED OUT" } else { "" }
        );
        if !cmd.stdout.trim().is_empty() {
            println!("--- stdout ---\n{}", cmd.stdout.trim_end());
        }
        if !cmd.stderr.trim().is_empty() {
            println!("--- stderr ---\n{}", cmd.stderr.trim_end());
        }
    }
    println!();
    println!(
        "events: {}  digest: {}",
        rec.events.len(),
        &rec.event_digest[..16.min(rec.event_digest.len())]
    );
    println!("report : timefault report {} --format html", rec.run_id);
}

// ---------------------------------------------------------------------------
// report / replay / runs
// ---------------------------------------------------------------------------

fn cmd_report(a: &ReportArgs, cli: &Cli) -> Result<i32> {
    let format = ReportFormat::parse(&a.format).ok_or_else(|| {
        TimeFaultError::new(
            ErrorCode::Usage,
            format!(
                "unknown report format `{}`; use json, markdown, junit or html",
                a.format
            ),
        )
    })?;
    let rec = store().load(&a.id)?;
    let rendered = render(&rec, format)?;
    match &a.output {
        Some(path) => {
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    let _ = std::fs::create_dir_all(parent);
                }
            }
            std::fs::write(path, &rendered)
                .map_err(|e| TimeFaultError::io(format!("cannot write {}: {e}", path.display())))?;
            if cli.json {
                println!(
                    "{}",
                    serde_json::json!({ "output": path, "format": a.format, "run_id": rec.run_id })
                );
            } else {
                println!(
                    "Wrote {} report for run {} to {}",
                    a.format,
                    rec.run_id,
                    path.display()
                );
            }
        }
        None => {
            print!("{rendered}");
            if !rendered.ends_with('\n') {
                println!();
            }
        }
    }
    Ok(0)
}

fn cmd_replay(a: &ReplayArgs, cli: &Cli) -> Result<i32> {
    let st = store();
    let outcome = replay_run(&st, &a.id, a.from, a.to, a.step)?;
    if cli.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&outcome).unwrap_or_default()
        );
    } else {
        println!("Replay of run {} ({})", outcome.run_id, outcome.scenario_id);
        println!("  original digest : {}", outcome.original_digest);
        println!("  replayed digest : {}", outcome.replayed_digest);
        println!(
            "  event stream    : {}",
            if outcome.event_stream_match {
                "MATCH (deterministic)"
            } else {
                "MISMATCH"
            }
        );
        if let Some(i) = outcome.first_mismatch {
            println!("  first mismatch  : event index {i}");
        }
        println!(
            "  status          : original {} / replayed {}",
            outcome.original_status, outcome.replayed_status
        );
        println!(
            "  events          : {} original / {} replayed",
            outcome.original_events, outcome.replayed_events
        );
        println!();
        println!("Timeline window ({} event(s)):", outcome.window.len());
        for e in &outcome.window {
            println!(
                "  #{:<3} {:<18} {:<18} wall {}  mono {}  {}",
                e.seq,
                e.kind,
                e.step.as_deref().unwrap_or("-"),
                e.at_wall
                    .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true),
                timefault_scenario::format_nanos(e.at_monotonic_nanos as i64),
                serde_json::to_string(&e.detail).unwrap_or_default()
            );
        }
        println!();
        println!("Scope: {}", outcome.scope_note);
    }
    if outcome.event_stream_match {
        Ok(0)
    } else {
        Err(TimeFaultError::new(
            ErrorCode::ReplayMismatch,
            "replayed event stream differs from the recorded run",
        ))
    }
}

fn cmd_runs(a: &RunsArgs, cli: &Cli) -> Result<i32> {
    let runs = store().list()?;
    if cli.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&runs).unwrap_or_default()
        );
        return Ok(0);
    }
    if runs.is_empty() {
        println!("No runs recorded in {}", store().root().display());
        return Ok(0);
    }
    println!(
        "{:<40} {:<24} {:<12} {:>6}  STARTED (UTC)",
        "RUN ID", "SCENARIO", "STATUS", "ASSERTS"
    );
    for r in runs.iter().take(a.limit) {
        println!(
            "{:<40} {:<24} {:<12} {:>3}/{:<2}  {}",
            r.run_id,
            r.scenario_id,
            r.status.as_str(),
            r.passed_assertions,
            r.passed_assertions + r.failed_assertions,
            r.started_at
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        );
    }
    Ok(0)
}

// ---------------------------------------------------------------------------
// adapters / capabilities
// ---------------------------------------------------------------------------

fn status_str(s: AdapterStatus) -> &'static str {
    match s {
        AdapterStatus::Implemented => "implemented",
        AdapterStatus::Partial => "partial",
        AdapterStatus::Planned => "planned",
    }
}

fn cmd_adapters_list(cli: &Cli) -> Result<i32> {
    let adapters = all_adapters();
    if cli.json {
        let arr: Vec<serde_json::Value> = adapters
            .iter()
            .map(|a| {
                serde_json::json!({
                    "id": a.id,
                    "language": a.language,
                    "package": a.package,
                    "version": a.version,
                    "status": status_str(a.status),
                    "executable": a.executable,
                    "detected": a.detected(),
                    "supported_capabilities": a.matrix.supported(),
                    "limitations": a.matrix.limitations,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&arr).unwrap());
        return Ok(0);
    }
    println!(
        "{:<8} {:<28} {:<12} {:<10} PACKAGE",
        "ID", "LANGUAGE", "STATUS", "DETECTED"
    );
    println!(
        "{:<8} {:<28} {:<12} {:<10} -------",
        "--------", "----------------------------", "------------", "----------"
    );
    for a in &adapters {
        println!(
            "{:<8} {:<28} {:<12} {:<10} {}",
            a.id,
            a.language,
            status_str(a.status),
            if a.detected() { "yes" } else { "no" },
            a.package
        );
    }
    println!("\nThe in-process `engine` runtime supports all scenario capabilities for engine-only runs.");
    Ok(0)
}

fn print_matrix(matrix: &timefault_core::CapabilityMatrix) {
    println!("Adapter : {} v{}", matrix.adapter, matrix.version);
    println!("{:<24} {:<10} NOTE", "CAPABILITY", "SUPPORTED");
    println!(
        "{:<24} {:<10} ----",
        "------------------------", "---------"
    );
    for c in Capability::ALL {
        let st = matrix.capabilities.get(c);
        let (sup, note) = st
            .map(|s| (s.supported, s.note.as_str()))
            .unwrap_or((false, ""));
        println!(
            "{:<24} {:<10} {}",
            c.as_str(),
            if sup { "yes" } else { "no" },
            note
        );
    }
    if !matrix.limitations.is_empty() {
        println!("\nLimitations:");
        for l in &matrix.limitations {
            println!("  - {l}");
        }
    }
}

fn cmd_adapters_inspect(id: &str, cli: &Cli) -> Result<i32> {
    if id == "engine" {
        let m = engine_matrix();
        if cli.json {
            println!("{}", serde_json::to_string_pretty(&m).unwrap_or_default());
        } else {
            print_matrix(&m);
        }
        return Ok(0);
    }
    let a = find_adapter(id).ok_or_else(|| {
        TimeFaultError::new(
            ErrorCode::NotFound,
            format!("unknown adapter `{id}`; run `timefault adapters list`"),
        )
    })?;
    if cli.json {
        println!("{}", serde_json::to_string_pretty(&a).unwrap_or_default());
    } else {
        println!("{} — {}", a.id, a.language);
        println!("package : {}", a.package);
        println!("status  : {}", status_str(a.status));
        println!("detected: {}", if a.detected() { "yes" } else { "no" });
        println!();
        print_matrix(&a.matrix);
    }
    Ok(0)
}

fn cmd_capabilities(a: &CapabilitiesArgs, cli: &Cli) -> Result<i32> {
    if let Some(id) = &a.adapter {
        return cmd_adapters_inspect(id, cli);
    }
    let mut cols: Vec<(String, timefault_core::CapabilityMatrix)> =
        vec![("engine".into(), engine_matrix())];
    for ad in all_adapters() {
        cols.push((ad.id.clone(), ad.matrix.clone()));
    }
    if cli.json {
        let obj: serde_json::Map<String, serde_json::Value> = cols
            .iter()
            .map(|(k, m)| (k.clone(), serde_json::to_value(m).unwrap_or_default_value()))
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::Value::Object(obj)).unwrap()
        );
        return Ok(0);
    }
    let mut header = format!("{:<24}", "CAPABILITY");
    for (name, _) in &cols {
        header.push_str(&format!(" {:<10}", name));
    }
    println!("{header}");
    for c in Capability::ALL {
        let mut row = format!("{:<24}", c.as_str());
        for (_, m) in &cols {
            row.push_str(&format!(
                " {:<10}",
                if m.supports(*c) { "yes" } else { "no" }
            ));
        }
        println!("{row}");
    }
    println!("\nEngine-only runs evaluate scenarios in-process. Process-level injection requires a test command (`-- <cmd>`) and an implemented adapter.");
    Ok(0)
}

trait ValueExt {
    fn unwrap_or_default_value(self) -> serde_json::Value;
}
impl ValueExt for std::result::Result<serde_json::Value, serde_json::Error> {
    fn unwrap_or_default_value(self) -> serde_json::Value {
        self.unwrap_or(serde_json::Value::Null)
    }
}

// Keep unused imports referenced for clarity of public surface.
#[allow(dead_code)]
fn _touch(_: &dyn Fn(&str) -> Option<chrono::Duration>) {
    let _ = parse_duration;
}

// ---------------------------------------------------------------------------
// dashboard
// ---------------------------------------------------------------------------

fn load_run_arg(st: &RunStore, arg: &str) -> Result<RunRecord> {
    let path = Path::new(arg);
    if path.is_file() {
        let text = std::fs::read_to_string(path).map_err(|e| {
            TimeFaultError::at(
                ErrorCode::Io,
                path.display().to_string(),
                format!("cannot read run record: {e}"),
            )
        })?;
        return serde_json::from_str::<RunRecord>(&text).map_err(|e| {
            TimeFaultError::at(
                ErrorCode::Validation,
                path.display().to_string(),
                format!("invalid run record JSON: {e}"),
            )
        });
    }
    st.load(arg)
}

fn cmd_compare(a: &CompareArgs, cli: &Cli) -> Result<i32> {
    let st = store();
    let rec_a = load_run_arg(&st, &a.a)?;
    let rec_b = load_run_arg(&st, &a.b)?;
    let cmp = compare_records(&rec_a, &rec_b);
    if cli.json {
        println!("{}", serde_json::to_string_pretty(&cmp).unwrap_or_default());
    } else {
        let side = |label: &str, s: &timefault_replay::CompareSide| {
            println!(
                "  {label}: {}  scenario={}  status={}  adapter={}  events={}  assertions={}/{} failed",
                s.run_id,
                s.scenario_id,
                s.status,
                s.adapter,
                s.events,
                s.assertions_failed,
                s.assertions_total
            );
        };
        println!("Compare runs");
        side("A", &cmp.a);
        side("B", &cmp.b);
        println!(
            "Scenario: {}",
            if cmp.same_scenario {
                format!("same ({})", cmp.a.scenario_id)
            } else {
                format!("DIFFERENT ({} vs {})", cmp.a.scenario_id, cmp.b.scenario_id)
            }
        );
        println!(
            "Status: {}",
            if cmp.status_changed {
                format!("changed ({} -> {})", cmp.a.status, cmp.b.status)
            } else {
                format!("same ({})", cmp.a.status)
            }
        );
        println!(
            "Event digest: {} ({} vs {})",
            if cmp.events.digest_match {
                "match"
            } else {
                "DIFFER"
            },
            short_digest(&cmp.a.event_digest),
            short_digest(&cmp.b.event_digest)
        );
        println!(
            "Events: a={} b={} same={} differences={}",
            cmp.events.a_events,
            cmp.events.b_events,
            cmp.events.same,
            cmp.events.differences.len()
        );
        for d in &cmp.events.differences {
            println!(
                "  seq {} step={} kind={} [{}]",
                d.seq,
                d.step.as_deref().unwrap_or("-"),
                d.kind,
                d.change
            );
            for f in &d.differences {
                println!("    {f}");
            }
        }
        println!(
            "Assertions: a={} b={} same={} differences={}",
            cmp.assertions.a_total,
            cmp.assertions.b_total,
            cmp.assertions.same,
            cmp.assertions.differences.len()
        );
        for d in &cmp.assertions.differences {
            println!(
                "  step {} #{} {} [{}]",
                d.step, d.index, d.assertion_type, d.change
            );
            for f in &d.differences {
                println!("    {f}");
            }
        }
        println!(
            "Clock history: a={} b={} {}",
            cmp.clock.a_events,
            cmp.clock.b_events,
            if cmp.clock.match_all {
                "match".to_string()
            } else {
                format!(
                    "DIFFER (first mismatch at index {})",
                    cmp.clock
                        .first_mismatch
                        .map(|i| i.to_string())
                        .unwrap_or_else(|| "?".into())
                )
            }
        );
        if let Some(c) = &cmp.cluster {
            println!("Cluster:");
            for n in &c.nodes {
                println!(
                    "  node {}: skew {} -> {} (delta {}), wall {} -> {}{}",
                    n.node,
                    n.a_skew_nanos.map(fmt_nanos).unwrap_or_else(|| "-".into()),
                    n.b_skew_nanos.map(fmt_nanos).unwrap_or_else(|| "-".into()),
                    n.skew_delta_nanos
                        .map(|d| format!("{:+}", d))
                        .unwrap_or_else(|| "-".into()),
                    n.a_wall
                        .map(|w| w.to_rfc3339())
                        .unwrap_or_else(|| "-".into()),
                    n.b_wall
                        .map(|w| w.to_rfc3339())
                        .unwrap_or_else(|| "-".into()),
                    if n.a_wall != n.b_wall
                        || n.a_skew_nanos != n.b_skew_nanos
                        || n.a_frozen != n.b_frozen
                    {
                        " [changed]"
                    } else {
                        ""
                    }
                );
            }
            println!(
                "  messages: delivered {} -> {}, dropped {} -> {}, pending {} -> {} [{}]",
                c.a_messages.delivered,
                c.b_messages.delivered,
                c.a_messages.dropped,
                c.b_messages.dropped,
                c.a_messages.pending,
                c.b_messages.pending,
                if c.messages_changed {
                    "changed"
                } else {
                    "same"
                }
            );
            if c.a_partitions != c.b_partitions {
                println!("  partitions: {:?} -> {:?}", c.a_partitions, c.b_partitions);
            }
        }
        println!(
            "Result: {} — {}",
            if cmp.identical {
                "IDENTICAL"
            } else {
                "DIFFERENT"
            },
            cmp.summary
        );
    }
    Ok(if cmp.identical { 0 } else { 1 })
}

fn short_digest(d: &str) -> &str {
    d.get(..12).unwrap_or(d)
}

fn fmt_nanos(ns: i64) -> String {
    if ns % 1_000_000_000 == 0 {
        format!("{}s", ns / 1_000_000_000)
    } else if ns % 1_000_000 == 0 {
        format!("{}ms", ns / 1_000_000)
    } else {
        format!("{ns}ns")
    }
}

fn cmd_dashboard(a: &DashboardArgs, cli: &Cli) -> Result<i32> {
    let st = store();
    if a.serve {
        return serve_dashboard(&st, a.limit, &a.host, a.port, cli);
    }
    let summaries = st.list()?;
    let mut records = Vec::new();
    for summary in summaries.iter().take(a.limit) {
        records.push(st.load(&summary.run_id)?);
    }
    let html = render_dashboard(&records);
    if let Some(parent) = a.output.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| {
                TimeFaultError::at(
                    ErrorCode::Io,
                    parent.display().to_string(),
                    format!("cannot create dashboard directory: {e}"),
                )
            })?;
        }
    }
    std::fs::write(&a.output, html).map_err(|e| {
        TimeFaultError::at(
            ErrorCode::Io,
            a.output.display().to_string(),
            format!("cannot write dashboard: {e}"),
        )
    })?;
    if cli.json {
        println!(
            "{}",
            serde_json::json!({
                "output": a.output.display().to_string(),
                "runs": records.len(),
                "store_backend": st.backend(),
            })
        );
    } else {
        println!(
            "Wrote dashboard for {} run(s) to {} (store backend: {})",
            records.len(),
            a.output.display(),
            st.backend()
        );
    }
    Ok(0)
}

// ---------------------------------------------------------------------------
// dashboard --serve
// ---------------------------------------------------------------------------

fn dashboard_records(st: &RunStore, limit: usize) -> Result<Vec<RunRecord>> {
    let summaries = st.list()?;
    let mut records = Vec::new();
    for summary in summaries.iter().take(limit) {
        records.push(st.load(&summary.run_id)?);
    }
    Ok(records)
}

fn serve_dashboard(st: &RunStore, limit: usize, host: &str, port: u16, cli: &Cli) -> Result<i32> {
    let addr = format!("{host}:{port}");
    let listener = std::net::TcpListener::bind(&addr).map_err(|e| {
        TimeFaultError::at(
            ErrorCode::Io,
            addr.clone(),
            format!("cannot bind dashboard server: {e}"),
        )
    })?;
    let local = listener.local_addr().map_err(|e| {
        TimeFaultError::at(
            ErrorCode::Io,
            addr.clone(),
            format!("cannot read local address: {e}"),
        )
    })?;
    let url = format!("http://{local}/");
    if cli.json {
        println!(
            "{}",
            serde_json::json!({
                "serving": true,
                "url": url,
                "store_backend": st.backend(),
                "limit": limit,
            })
        );
    } else {
        println!(
            "Serving dashboard on {url} (store backend: {}, up to {} run(s))",
            st.backend(),
            limit
        );
        println!(
            "Endpoints: / (HTML, regenerated per request), /api/runs, /api/runs/<id>, /healthz"
        );
        println!("Press Ctrl+C to stop.");
    }
    let _ = std::io::stdout().flush();
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                if let Err(e) = handle_dashboard_conn(st, limit, stream) {
                    eprintln!("dashboard request error: {}", e.message);
                }
            }
            Err(e) => eprintln!("dashboard accept error: {e}"),
        }
    }
    Ok(0)
}

fn handle_dashboard_conn(
    st: &RunStore,
    limit: usize,
    mut stream: std::net::TcpStream,
) -> Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    loop {
        if buf.len() > 16 * 1024 {
            break;
        }
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&buf);
    let first = text.lines().next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_path = parts.next().unwrap_or("/");
    let path = raw_path.split('?').next().unwrap_or("/");

    let json_ct = "application/json; charset=utf-8";
    let (status, ctype, body): (&str, &str, String) = if method != "GET" && method != "HEAD" {
        (
            "405 Method Not Allowed",
            json_ct,
            serde_json::json!({"error": "method not allowed"}).to_string(),
        )
    } else if path == "/" || path == "/index.html" {
        match dashboard_records(st, limit).map(|records| render_dashboard(&records)) {
            Ok(html) => ("200 OK", "text/html; charset=utf-8", html),
            Err(e) => (
                "500 Internal Server Error",
                json_ct,
                serde_json::json!({"error": e.message}).to_string(),
            ),
        }
    } else if path == "/api/runs" {
        match st.list() {
            Ok(summaries) => {
                let count = summaries.len();
                let body = serde_json::json!({
                    "store_backend": st.backend(),
                    "count": count,
                    "runs": summaries,
                });
                ("200 OK", json_ct, body.to_string())
            }
            Err(e) => (
                "500 Internal Server Error",
                json_ct,
                serde_json::json!({"error": e.message}).to_string(),
            ),
        }
    } else if let Some(id) = path.strip_prefix("/api/runs/") {
        if id.is_empty() || id.contains('/') {
            (
                "404 Not Found",
                json_ct,
                serde_json::json!({"error": "run not found"}).to_string(),
            )
        } else {
            match st.load(id) {
                Ok(record) => (
                    "200 OK",
                    json_ct,
                    serde_json::to_string_pretty(&record).unwrap_or_default(),
                ),
                Err(e) => (
                    "404 Not Found",
                    json_ct,
                    serde_json::json!({"error": e.message}).to_string(),
                ),
            }
        }
    } else if path == "/healthz" {
        ("200 OK", "text/plain; charset=utf-8", "ok".to_string())
    } else {
        (
            "404 Not Found",
            json_ct,
            serde_json::json!({"error": "not found", "path": path}).to_string(),
        )
    };

    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream
        .write_all(head.as_bytes())
        .and_then(|_| {
            if method == "HEAD" {
                Ok(())
            } else {
                stream.write_all(body.as_bytes())
            }
        })
        .and_then(|_| stream.flush())
        .map_err(|e| TimeFaultError::io(format!("dashboard response failed: {e}")))
}
