//! Report engine: local run store plus JSON, Markdown, JUnit XML and HTML
//! renderers. All formats are rendered from the same `RunRecord`.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use timefault_core::{ErrorCode, Result, TimeFaultError};
use timefault_runner::{RunRecord, RunStatus};

/// Local history store under `.timefault/`.
///
/// With the default `sqlite` feature, runs are stored in
/// `.timefault/timefault.db` (SQLite, bundled). Building with
/// `--no-default-features` falls back to one JSON file per run under
/// `.timefault/runs/`.
#[derive(Debug, Clone)]
pub struct RunStore {
    root: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunSummary {
    pub run_id: String,
    pub scenario_id: String,
    pub scenario_name: String,
    pub status: RunStatus,
    pub started_at: chrono::DateTime<chrono::Utc>,
    pub duration_ms: u128,
    pub passed_assertions: usize,
    pub failed_assertions: usize,
    pub event_digest: String,
}

#[cfg(not(feature = "sqlite"))]
mod store_files;
#[cfg(feature = "sqlite")]
mod store_sqlite;

impl RunStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Directory used by the JSON file backend (and by legacy stores).
    pub fn runs_dir(&self) -> PathBuf {
        self.root.join("runs")
    }

    /// Legacy latest pointer used by the JSON file backend.
    pub fn latest_file(&self) -> PathBuf {
        self.root.join("latest")
    }

    /// Storage backend in use: `"sqlite"` or `"files"`.
    pub fn backend(&self) -> &'static str {
        #[cfg(feature = "sqlite")]
        {
            "sqlite"
        }
        #[cfg(not(feature = "sqlite"))]
        {
            "files"
        }
    }

    pub fn save(&self, record: &RunRecord) -> Result<PathBuf> {
        #[cfg(feature = "sqlite")]
        {
            store_sqlite::save(self, record)
        }
        #[cfg(not(feature = "sqlite"))]
        {
            store_files::save(self, record)
        }
    }

    /// Resolve `latest` or a concrete run id to a run record.
    pub fn load(&self, id_or_latest: &str) -> Result<RunRecord> {
        #[cfg(feature = "sqlite")]
        {
            store_sqlite::load(self, id_or_latest)
        }
        #[cfg(not(feature = "sqlite"))]
        {
            store_files::load(self, id_or_latest)
        }
    }

    pub fn list(&self) -> Result<Vec<RunSummary>> {
        #[cfg(feature = "sqlite")]
        {
            store_sqlite::list(self)
        }
        #[cfg(not(feature = "sqlite"))]
        {
            store_files::list(self)
        }
    }

    /// Persist the scenario source for a run so it can be replayed later.
    pub fn save_scenario_source(&self, run_id: &str, source: &str) -> Result<()> {
        #[cfg(feature = "sqlite")]
        {
            store_sqlite::save_scenario_source(self, run_id, source)
        }
        #[cfg(not(feature = "sqlite"))]
        {
            store_files::save_scenario_source(self, run_id, source)
        }
    }

    /// Load the stored scenario source for a run.
    pub fn load_scenario_source(&self, run_id: &str) -> Result<String> {
        #[cfg(feature = "sqlite")]
        {
            store_sqlite::load_scenario_source(self, run_id)
        }
        #[cfg(not(feature = "sqlite"))]
        {
            store_files::load_scenario_source(self, run_id)
        }
    }
}

pub fn summarize(rec: &RunRecord) -> RunSummary {
    let total = rec.total_assertions();
    let failed = rec.failed_assertions();
    RunSummary {
        run_id: rec.run_id.clone(),
        scenario_id: rec.scenario.id.clone(),
        scenario_name: rec.scenario.name.clone(),
        status: rec.status,
        started_at: rec.started_at,
        duration_ms: rec.duration_ms,
        passed_assertions: total.saturating_sub(failed),
        failed_assertions: failed,
        event_digest: rec.event_digest.clone(),
    }
}

// ---------------------------------------------------------------------------
// Renderers
// ---------------------------------------------------------------------------

pub fn render_json(rec: &RunRecord) -> Result<String> {
    serde_json::to_string_pretty(rec)
        .map_err(|e| TimeFaultError::new(ErrorCode::Io, format!("cannot render JSON: {e}")))
}

pub fn render_markdown(rec: &RunRecord) -> String {
    let mut s = String::new();
    let badge = match rec.status {
        RunStatus::Passed => "PASSED",
        RunStatus::Failed => "FAILED",
        RunStatus::Unsupported => "UNSUPPORTED",
        RunStatus::Error => "ERROR",
    };
    let _ = writeln!(s, "# TimeFault Report: {} ({badge})", rec.scenario.name);
    let _ = writeln!(s);
    let _ = writeln!(s, "- **Run ID**: `{}`", rec.run_id);
    let _ = writeln!(
        s,
        "- **Scenario**: `{}` v{} ({})",
        rec.scenario.id, rec.scenario.version, rec.scenario.category
    );
    let _ = writeln!(s, "- **Status**: `{}`", rec.status.as_str());
    let _ = writeln!(s, "- **Seed**: `{}`", rec.scenario.seed);
    let _ = writeln!(s, "- **Timezone**: `{}`", rec.environment.timezone);
    let _ = writeln!(s, "- **Start**: `{}`", rec.environment.start);
    let _ = writeln!(
        s,
        "- **Adapter**: `{}` ({})",
        rec.adapter.id, rec.adapter.status
    );
    let _ = writeln!(s, "- **tzdata**: {}", rec.environment.tzdata_source);
    let _ = writeln!(
        s,
        "- **Host**: {} / {}",
        rec.environment.host_os, rec.environment.host_arch
    );
    let _ = writeln!(s, "- **Duration**: {} ms", rec.duration_ms);
    let _ = writeln!(s, "- **Event digest**: `{}`", rec.event_digest);
    let _ = writeln!(s, "- **Reproduce**: `{}`", rec.reproduce_command);
    let _ = writeln!(s);
    if let Some(err) = &rec.error {
        let _ = writeln!(s, "> **Error**: {err}");
        let _ = writeln!(s);
    }
    let _ = writeln!(s, "## Steps");
    let _ = writeln!(s);
    let _ = writeln!(
        s,
        "| # | Step | After | Wall after (UTC) | Monotonic | Result |"
    );
    let _ = writeln!(
        s,
        "|---|------|-------|------------------|-----------|--------|"
    );
    for st in &rec.steps {
        let _ = writeln!(
            s,
            "| {} | {} | {} | {} | {} | {} |",
            st.index + 1,
            st.id,
            timefault_scenario_fmt(st.after_nanos),
            st.wall_after
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            timefault_scenario_fmt(st.monotonic_after_nanos as i64),
            if st.passed { "pass" } else { "FAIL" }
        );
    }
    let _ = writeln!(s);
    let _ = writeln!(s, "## Assertions");
    let _ = writeln!(s);
    for st in &rec.steps {
        for a in &st.assertions {
            let _ = writeln!(
                s,
                "- [{}] `{}` ({}) expected `{}`, actual `{}`{}",
                if a.passed { "x" } else { " " },
                a.assertion_type,
                st.id,
                a.expected,
                a.actual,
                a.message
                    .as_ref()
                    .map(|m| format!(" — {m}"))
                    .unwrap_or_default()
            );
        }
    }
    let _ = writeln!(s);
    let _ = writeln!(s, "## Time Events");
    let _ = writeln!(s);
    let _ = writeln!(s, "| # | Step | Kind | Wall (UTC) | Monotonic | Detail |");
    let _ = writeln!(s, "|---|------|------|------------|-----------|--------|");
    for e in &rec.events {
        let detail = serde_json::to_string(&e.detail).unwrap_or_default();
        let _ = writeln!(
            s,
            "| {} | {} | {} | {} | {} | `{}` |",
            e.seq,
            e.step.as_deref().unwrap_or("-"),
            e.kind,
            e.at_wall
                .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true),
            timefault_scenario_fmt(e.at_monotonic_nanos as i64),
            detail.replace('|', "\\|")
        );
    }
    if let Some(sched) = &rec.scheduler {
        let _ = writeln!(s);
        let _ = writeln!(s, "## Scheduler Simulation");
        let _ = writeln!(s);
        let _ = writeln!(s, "| Job | Executions | Attempts | Expired |");
        let _ = writeln!(s, "|-----|------------|----------|---------|");
        for (job, sum) in &sched.summaries {
            let _ = writeln!(
                s,
                "| {} | {} | {} | {} |",
                job, sum.executions, sum.attempts, sum.expired
            );
        }
        let _ = writeln!(s);
        let _ = writeln!(s, "Duplicate slots: {}", sched.duplicate_slots);
    }
    if let Some(cluster) = &rec.cluster {
        let _ = writeln!(s);
        let _ = writeln!(s, "## Cluster Simulation (final state)");
        let _ = writeln!(s);
        let _ = writeln!(
            s,
            "| Node | Wall (UTC) | Skew vs true time | Monotonic | Frozen |"
        );
        let _ = writeln!(
            s,
            "|------|------------|--------------------|-----------|--------|"
        );
        for node in &cluster.nodes {
            let _ = writeln!(
                s,
                "| {} | {} | {} | {} | {} |",
                node.id,
                node.wall
                    .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true),
                timefault_scenario_fmt(node.skew_nanos),
                timefault_scenario_fmt(node.monotonic_nanos as i64),
                node.frozen
            );
        }
        if !cluster.partitions.is_empty() {
            let groups = cluster
                .partitions
                .iter()
                .map(|g| format!("[{}]", g.join(", ")))
                .collect::<Vec<_>>()
                .join(" | ");
            let _ = writeln!(s);
            let _ = writeln!(s, "Active partition groups: {groups}");
        }
        if !cluster.messages.is_empty() {
            let _ = writeln!(s);
            let _ = writeln!(s, "### Messages");
            let _ = writeln!(s);
            let _ = writeln!(
                s,
                "| # | From | To | Payload | Sent (UTC) | Sender wall (UTC) | Due (UTC) | Delivered (UTC) | Status | Detail |"
            );
            let _ = writeln!(
                s,
                "|---|------|----|---------|------------|--------------------|-----------|-----------------|--------|--------|"
            );
            let fmt_opt = |d: &Option<chrono::DateTime<chrono::Utc>>| {
                d.map(|x| x.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true))
                    .unwrap_or_else(|| "-".into())
            };
            for m in &cluster.messages {
                let _ = writeln!(
                    s,
                    "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                    m.id,
                    m.from,
                    m.to,
                    m.payload.as_deref().unwrap_or("-"),
                    m.sent_at
                        .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true),
                    m.sent_wall
                        .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true),
                    m.due_at
                        .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true),
                    fmt_opt(&m.delivered_at),
                    match m.status {
                        timefault_distributed::MessageStatus::Pending => "pending",
                        timefault_distributed::MessageStatus::Delivered => "delivered",
                        timefault_distributed::MessageStatus::Dropped => "dropped",
                    },
                    m.detail
                );
            }
        }
    }
    if let Some(cmd) = &rec.command {
        let _ = writeln!(s);
        let _ = writeln!(s, "## Test Command");
        let _ = writeln!(s);
        let _ = writeln!(s, "- Command: `{} {}`", cmd.program, cmd.args.join(" "));
        let _ = writeln!(s, "- Exit code: `{:?}`", cmd.exit_code);
        let _ = writeln!(s, "- Timed out: `{}`", cmd.timed_out);
        let _ = writeln!(s, "- Duration: {} ms", cmd.duration_ms);
        if !cmd.stdout.trim().is_empty() {
            let _ = writeln!(s, "\n### stdout\n\n```text\n{}\n```", cmd.stdout.trim_end());
        }
        if !cmd.stderr.trim().is_empty() {
            let _ = writeln!(s, "\n### stderr\n\n```text\n{}\n```", cmd.stderr.trim_end());
        }
    }
    s
}

fn timefault_scenario_fmt(nanos: i64) -> String {
    timefault_scenario::format_nanos(nanos)
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // Strip control characters that are illegal in XML 1.0.
            c if (c as u32) < 0x20 && c != '\n' && c != '\r' && c != '\t' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// Render JUnit XML. Each scenario step is a testcase; failed assertions are
/// reported as `<failure>` elements with expected/actual details.
pub fn render_junit(rec: &RunRecord) -> String {
    let total = rec.steps.len().max(1);
    let failures = rec.steps.iter().filter(|s| !s.passed).count()
        + if rec.status == RunStatus::Error { 1 } else { 0 };
    let time_s = rec.duration_ms as f64 / 1000.0;
    let mut s = String::new();
    let _ = writeln!(s, r#"<?xml version="1.0" encoding="UTF-8"?>"#);
    let _ = writeln!(
        s,
        r#"<testsuites name="timefault" tests="{total}" failures="{failures}" errors="{}" time="{time_s:.3}">"#,
        if rec.status == RunStatus::Error { 1 } else { 0 }
    );
    let _ = writeln!(
        s,
        r#"  <testsuite name="{}" tests="{total}" failures="{failures}" errors="{}" time="{time_s:.3}" timestamp="{}" hostname="timefault">"#,
        xml_escape(&rec.scenario.id),
        if rec.status == RunStatus::Error { 1 } else { 0 },
        rec.started_at
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    );
    let _ = writeln!(
        s,
        r#"    <properties><property name="adapter" value="{}"/><property name="timezone" value="{}"/><property name="seed" value="{}"/><property name="event_digest" value="{}"/></properties>"#,
        xml_escape(&rec.adapter.id),
        xml_escape(&rec.environment.timezone),
        rec.scenario.seed,
        rec.event_digest
    );
    for st in &rec.steps {
        let name = format!("{}::{}", rec.scenario.id, st.id);
        let _ = writeln!(
            s,
            r#"    <testcase classname="{}" name="{}" time="{:.3}">"#,
            xml_escape(&rec.scenario.category),
            xml_escape(&name),
            st.after_nanos as f64 / 1e9
        );
        for a in &st.assertions {
            if !a.passed {
                let _ = writeln!(
                    s,
                    r#"      <failure type="{}" message="{}">expected: {} | actual: {} | {} | step wall: {} | monotonic_ns: {}</failure>"#,
                    xml_escape(&a.assertion_type),
                    xml_escape(a.message.as_deref().unwrap_or("assertion failed")),
                    xml_escape(&a.expected),
                    xml_escape(&a.actual),
                    xml_escape(&rec.reproduce_command),
                    st.wall_after
                        .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true),
                    st.monotonic_after_nanos
                );
            }
        }
        if !st.passed {
            let _ = writeln!(s, "    </testcase>");
        } else {
            s.push_str("    </testcase>\n");
        }
    }
    if rec.status == RunStatus::Unsupported || rec.status == RunStatus::Error {
        let _ = writeln!(
            s,
            r#"    <testcase classname="timefault" name="{}::execution" time="0.000">"#,
            xml_escape(&rec.scenario.id)
        );
        let _ = writeln!(
            s,
            r#"      <error type="{}" message="{}"/>"#,
            rec.status.as_str(),
            xml_escape(rec.error.as_deref().unwrap_or("run failed"))
        );
        let _ = writeln!(s, "    </testcase>");
    }
    let _ = writeln!(s, "  </testsuite>");
    let _ = writeln!(s, "</testsuites>");
    s
}

/// Render a self-contained HTML report (dark theme, no external assets).
pub fn render_html(rec: &RunRecord) -> String {
    let status_color = match rec.status {
        RunStatus::Passed => "#3fb950",
        RunStatus::Failed => "#f85149",
        RunStatus::Unsupported => "#d29922",
        RunStatus::Error => "#f85149",
    };
    let mut h = String::new();
    h.push_str("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">");
    let _ = write!(
        h,
        "<title>TimeFault · {} · {}</title>",
        html_escape(&rec.scenario.name),
        rec.status.as_str()
    );
    h.push_str(r#"<style>
:root{--bg:#0b0d12;--panel:#12151d;--panel2:#171b25;--border:#232838;--text:#e6e9ef;--muted:#8b93a7;--accent:#7c8cff;--ok:#3fb950;--bad:#f85149;--warn:#d29922}
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--text);font:14px/1.55 ui-sans-serif,system-ui,-apple-system,"Segoe UI",Roboto,sans-serif}
.wrap{max-width:1180px;margin:0 auto;padding:32px 20px 64px}
header{display:flex;justify-content:space-between;align-items:flex-start;gap:16px;flex-wrap:wrap;margin-bottom:24px}
h1{font-size:24px;margin:0 0 4px;letter-spacing:-.02em}h2{font-size:15px;margin:28px 0 12px;color:var(--muted);text-transform:uppercase;letter-spacing:.08em;font-weight:600}
.badge{display:inline-flex;align-items:center;gap:8px;padding:6px 12px;border-radius:999px;font-weight:600;font-size:13px;border:1px solid currentColor}
.muted{color:var(--muted)}code{font:12.5px ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;background:#1b2030;padding:2px 6px;border-radius:5px}
.grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(190px,1fr));gap:12px}
.card{background:var(--panel);border:1px solid var(--border);border-radius:12px;padding:14px 16px}
.card .k{font-size:11px;text-transform:uppercase;letter-spacing:.08em;color:var(--muted);margin-bottom:4px}.card .v{font-size:15px;font-weight:600;word-break:break-word}
table{width:100%;border-collapse:collapse;background:var(--panel);border:1px solid var(--border);border-radius:12px;overflow:hidden}
th{text-align:left;font-size:11px;text-transform:uppercase;letter-spacing:.07em;color:var(--muted);padding:10px 12px;background:var(--panel2);border-bottom:1px solid var(--border)}
td{padding:9px 12px;border-bottom:1px solid var(--border);vertical-align:top;font-size:13px}tr:last-child td{border-bottom:none}
.pill{display:inline-block;padding:2px 8px;border-radius:999px;font-size:11.5px;font-weight:600}.pass{background:rgba(63,185,80,.14);color:var(--ok)}.fail{background:rgba(248,81,73,.14);color:var(--bad)}
.step{background:var(--panel);border:1px solid var(--border);border-radius:12px;margin-bottom:12px;overflow:hidden}
.step-h{padding:12px 16px;display:flex;justify-content:space-between;gap:12px;align-items:center;background:var(--panel2)}
.step-b{padding:6px 16px 12px}
.assert{display:grid;grid-template-columns:22px 190px 1fr;gap:8px;padding:7px 0;border-bottom:1px solid var(--border);align-items:baseline}
.assert small{color:var(--muted)}
.timeline{list-style:none;margin:0;padding:0}.timeline li{display:grid;grid-template-columns:1fr;padding:8px 12px;border-bottom:1px solid var(--border);font-size:13px}
.timeline li:last-child{border-bottom:none}.kind{font-weight:600;color:var(--accent)}
pre{background:#0f1219;border:1px solid var(--border);border-radius:10px;padding:12px;overflow:auto;font:12.5px ui-monospace,Menlo,Consolas,monospace;white-space:pre-wrap}
footer{margin-top:36px;color:var(--muted);font-size:12px}
@media(max-width:720px){.assert{grid-template-columns:22px 1fr}.assert small{grid-column:2}}
</style></head><body><div class="wrap">"#);

    let _ = write!(
        h,
        r#"<header><div><h1>{}</h1><div class="muted"><code>{}</code> · v{} · {} · seed {}</div></div><div class="badge" style="color:{}">● {}</div></header>"#,
        html_escape(&rec.scenario.name),
        html_escape(&rec.scenario.id),
        html_escape(&rec.scenario.version),
        html_escape(&rec.scenario.category),
        rec.scenario.seed,
        status_color,
        rec.status.as_str().to_uppercase()
    );

    if let Some(desc) = &rec.scenario.description {
        let _ = write!(
            h,
            r#"<p class="muted" style="margin-top:0">{}</p>"#,
            html_escape(desc)
        );
    }
    if let Some(err) = &rec.error {
        let _ = write!(
            h,
            r#"<div class="card" style="border-color:{};margin-top:12px"><div class="k">Error</div><div class="v" style="font-weight:500">{}</div></div>"#,
            status_color,
            html_escape(err)
        );
    }

    h.push_str("<h2>Overview</h2><div class=\"grid\">");
    let cards = [
        (
            "Adapter",
            format!("{} ({})", rec.adapter.id, rec.adapter.status),
        ),
        ("Timezone", rec.environment.timezone.clone()),
        ("Start (wall)", rec.environment.start.clone()),
        (
            "Final wall (UTC)",
            rec.steps
                .last()
                .map(|s| {
                    s.wall_after
                        .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true)
                })
                .unwrap_or_else(|| "-".into()),
        ),
        (
            "Monotonic",
            rec.steps
                .last()
                .map(|s| timefault_fmt(s.monotonic_after_nanos as i64))
                .unwrap_or_else(|| "0s".into()),
        ),
        (
            "Assertions",
            format!(
                "{} passed / {} failed",
                rec.total_assertions() - rec.failed_assertions(),
                rec.failed_assertions()
            ),
        ),
        ("Duration", format!("{} ms", rec.duration_ms)),
        ("tzdata", rec.environment.tzdata_source.clone()),
    ];
    for (k, v) in cards {
        let _ = write!(
            h,
            r#"<div class="card"><div class="k">{}</div><div class="v">{}</div></div>"#,
            html_escape(k),
            html_escape(&v)
        );
    }
    h.push_str("</div>");

    let _ = write!(
        h,
        r#"<h2>Reproduce</h2><pre>{}</pre>"#,
        html_escape(&rec.reproduce_command)
    );
    let _ = write!(
        h,
        r#"<p class="muted">Run ID <code>{}</code> · Event digest <code>{}</code> · Host {} / {} · Tool {}</p>"#,
        html_escape(&rec.run_id),
        rec.event_digest,
        html_escape(&rec.environment.host_os),
        html_escape(&rec.environment.host_arch),
        html_escape(&rec.environment.tool_version)
    );

    h.push_str("<h2>Steps &amp; Assertions</h2>");
    for st in &rec.steps {
        let pill = if st.passed {
            r#"<span class="pill pass">PASS</span>"#
        } else {
            r#"<span class="pill fail">FAIL</span>"#
        };
        let _ = write!(
            h,
            r#"<div class="step"><div class="step-h"><div><strong>{}</strong> <span class="muted">· after {}</span></div><div>{} <span class="muted">wall {} · mono {}</span></div></div><div class="step-b">"#,
            html_escape(&st.id),
            timefault_scenario_fmt(st.after_nanos),
            pill,
            st.wall_after
                .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true),
            timefault_scenario_fmt(st.monotonic_after_nanos as i64)
        );
        if let Some(d) = &st.description {
            let _ = write!(
                h,
                r#"<p class="muted" style="margin:8px 0 4px">{}</p>"#,
                html_escape(d)
            );
        }
        for a in &st.assertions {
            let (mark, cls) = if a.passed {
                ("✓", "pass")
            } else {
                ("✗", "fail")
            };
            let _ = write!(
                h,
                r#"<div class="assert"><span class="pill {}">{}</span><div><code>{}</code></div><div>expected <code>{}</code> · actual <code>{}</code>{}</div></div>"#,
                cls,
                mark,
                html_escape(&a.assertion_type),
                html_escape(&a.expected),
                html_escape(&a.actual),
                a.message
                    .as_ref()
                    .map(|m| format!("<br><small>{}</small>", html_escape(m)))
                    .unwrap_or_default()
            );
        }
        h.push_str("</div></div>");
    }

    if let Some(sched) = &rec.scheduler {
        h.push_str("<h2>Scheduler Simulation</h2><table><thead><tr><th>Job</th><th>Executions</th><th>Attempts</th><th>Expired</th><th>Duplicate slots</th></tr></thead><tbody>");
        for (job, sum) in &sched.summaries {
            let _ = write!(
                h,
                "<tr><td><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                html_escape(job),
                sum.executions,
                sum.attempts,
                sum.expired,
                sched.duplicate_slots
            );
        }
        h.push_str("</tbody></table>");
        h.push_str("<h2>Job Attempts</h2><table><thead><tr><th>Job</th><th>Attempt</th><th>Scheduled (UTC)</th><th>Fired (UTC)</th><th>Status</th><th>Detail</th></tr></thead><tbody>");
        for r in &sched.records {
            let cls = if r.status == timefault_scheduler::AttemptStatus::Succeeded {
                "pass"
            } else {
                "fail"
            };
            let _ = write!(
                h,
                r#"<tr><td><code>{}</code></td><td>{}</td><td>{}</td><td>{}</td><td><span class="pill {}">{:?}</span></td><td>{}</td></tr>"#,
                html_escape(&r.job),
                r.attempt,
                r.scheduled_at
                    .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                r.fired_at
                    .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
                cls,
                r.status,
                html_escape(&r.detail)
            );
        }
        h.push_str("</tbody></table>");
    }

    h.push_str("<h2>Time Events</h2><table><thead><tr><th>#</th><th>Step</th><th>Kind</th><th>Wall (UTC)</th><th>Monotonic</th><th>Detail</th></tr></thead><tbody>");
    for e in &rec.events {
        let _ = write!(
            h,
            r#"<tr><td>{}</td><td>{}</td><td><span class="kind">{}</span></td><td>{}</td><td>{}</td><td><code>{}</code></td></tr>"#,
            e.seq,
            html_escape(e.step.as_deref().unwrap_or("-")),
            html_escape(&e.kind),
            e.at_wall
                .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true),
            timefault_scenario_fmt(e.at_monotonic_nanos as i64),
            html_escape(&serde_json::to_string(&e.detail).unwrap_or_default())
        );
    }
    h.push_str("</tbody></table>");

    if let Some(cmd) = &rec.command {
        h.push_str("<h2>Test Command</h2>");
        let _ = write!(
            h,
            r#"<div class="card"><div class="k">Command</div><div class="v"><code>{} {}</code></div><p class="muted">exit code {:?} · timed out {} · {} ms</p>"#,
            html_escape(&cmd.program),
            html_escape(&cmd.args.join(" ")),
            cmd.exit_code,
            cmd.timed_out,
            cmd.duration_ms
        );
        if !cmd.stdout.trim().is_empty() {
            let _ = write!(h, "<pre>{}</pre>", html_escape(cmd.stdout.trim_end()));
        }
        if !cmd.stderr.trim().is_empty() {
            let _ = write!(
                h,
                "<pre style=\"border-color:#5a2a2a\">{}</pre>",
                html_escape(cmd.stderr.trim_end())
            );
        }
        h.push_str("</div>");
    }

    h.push_str("<footer>Generated by TimeFault — Make Time a Testable Dimension. All clock faults in this report are virtual (process-level) simulations; the host system clock and NTP were not modified.</footer>");
    h.push_str("</div></body></html>");
    h
}

fn timefault_fmt(n: i64) -> String {
    timefault_scenario::format_nanos(n)
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Render a self-contained static dashboard (single HTML file, no external
/// assets, no network calls) for a list of run records. The records are
/// embedded as JSON and rendered client-side; nothing is uploaded anywhere.
///
/// The caller is responsible for ordering and limiting `records` (the CLI
/// passes the most recent runs first).
pub fn render_dashboard(records: &[RunRecord]) -> String {
    let total = records.len();
    let passed = records
        .iter()
        .filter(|r| r.status == RunStatus::Passed)
        .count();
    let failed = records
        .iter()
        .filter(|r| r.status == RunStatus::Failed)
        .count();
    let other = total - passed - failed;
    let data = serde_json::to_string(records)
        .unwrap_or_else(|_| "[]".into())
        // Escape `<` so embedded strings can never close the script element.
        .replace('<', "\\u003c");

    let mut h = String::new();
    h.push_str("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">");
    h.push_str("<title>TimeFault Dashboard</title><style>");
    h.push_str(r##"
:root{--bg:#0b0d12;--panel:#12151d;--panel2:#171b25;--border:#232838;--text:#e6e9ef;--muted:#8b93a7;--accent:#7c8cff;--ok:#3fb950;--bad:#f85149;--warn:#d29922}
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--text);font:14px/1.55 ui-sans-serif,system-ui,-apple-system,"Segoe UI",Roboto,sans-serif}
a{color:var(--accent)}
header.top{display:flex;justify-content:space-between;align-items:center;gap:16px;flex-wrap:wrap;padding:20px 24px;border-bottom:1px solid var(--border);background:var(--panel)}
header.top h1{font-size:20px;margin:0;letter-spacing:-.02em}header.top .sub{color:var(--muted);font-size:12.5px;margin-top:2px}
.stats{display:flex;gap:10px;flex-wrap:wrap}
.stat{background:var(--panel2);border:1px solid var(--border);border-radius:10px;padding:6px 12px;font-size:12px;color:var(--muted)}
.stat b{display:block;font-size:17px;color:var(--text)}.stat.ok b{color:var(--ok)}.stat.bad b{color:var(--bad)}.stat.warn b{color:var(--warn)}
.layout{display:grid;grid-template-columns:330px 1fr;min-height:calc(100vh - 78px)}
aside{border-right:1px solid var(--border);padding:14px;overflow:auto;max-height:calc(100vh - 78px)}
.run-item{display:block;width:100%;text-align:left;background:var(--panel);border:1px solid var(--border);border-radius:10px;padding:10px 12px;margin-bottom:8px;color:var(--text);cursor:pointer;font:inherit}
.run-item:hover{border-color:#3a4460}.run-item.active{border-color:var(--accent);background:#181d2e}
.run-item .name{font-weight:600;font-size:13.5px;word-break:break-word}.run-item .meta{color:var(--muted);font-size:11.5px;margin-top:3px;display:flex;justify-content:space-between;gap:8px}
.pill{display:inline-block;padding:1px 8px;border-radius:999px;font-size:11px;font-weight:700;text-transform:uppercase;letter-spacing:.04em}
.pill.passed{background:rgba(63,185,80,.14);color:var(--ok)}.pill.failed{background:rgba(248,81,73,.14);color:var(--bad)}.pill.unsupported{background:rgba(210,153,34,.16);color:var(--warn)}.pill.error{background:rgba(248,81,73,.14);color:var(--bad)}
main{padding:22px 26px 60px;overflow:auto;max-height:calc(100vh - 78px)}
h2{font-size:13px;margin:26px 0 10px;color:var(--muted);text-transform:uppercase;letter-spacing:.08em}
h3{font-size:15px;margin:0 0 4px}
.muted{color:var(--muted)}code{font:12.5px ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;background:#1b2030;padding:2px 6px;border-radius:5px}
.head{display:flex;justify-content:space-between;align-items:flex-start;gap:12px;flex-wrap:wrap}
.grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(180px,1fr));gap:10px}
.card{background:var(--panel);border:1px solid var(--border);border-radius:10px;padding:11px 13px}
.card .k{font-size:10.5px;text-transform:uppercase;letter-spacing:.08em;color:var(--muted);margin-bottom:3px}.card .v{font-size:13.5px;font-weight:600;word-break:break-word}
.tabs{display:flex;gap:6px;flex-wrap:wrap;margin:18px 0 12px;border-bottom:1px solid var(--border);padding-bottom:10px}
.tab{background:transparent;border:1px solid transparent;color:var(--muted);padding:5px 11px;border-radius:8px;cursor:pointer;font:inherit;font-size:13px}
.tab:hover{color:var(--text)}.tab.active{background:var(--panel2);border-color:var(--border);color:var(--text);font-weight:600}
table{width:100%;border-collapse:collapse;background:var(--panel);border:1px solid var(--border);border-radius:10px;overflow:hidden}
th{text-align:left;font-size:10.5px;text-transform:uppercase;letter-spacing:.07em;color:var(--muted);padding:8px 10px;background:var(--panel2);border-bottom:1px solid var(--border)}
td{padding:7px 10px;border-bottom:1px solid var(--border);vertical-align:top;font-size:12.5px;word-break:break-word}tr:last-child td{border-bottom:none}
.step{background:var(--panel);border:1px solid var(--border);border-radius:10px;margin-bottom:10px;overflow:hidden}
.step-h{padding:9px 13px;display:flex;justify-content:space-between;gap:10px;align-items:center;background:var(--panel2)}
.step-b{padding:4px 13px 8px}
.assert{display:grid;grid-template-columns:20px 180px 1fr;gap:8px;padding:6px 0;border-bottom:1px solid var(--border);align-items:baseline;font-size:12.5px}
.assert:last-child{border-bottom:none}
.ok{color:var(--ok)}.bad{color:var(--bad)}
pre{background:#0f1219;border:1px solid var(--border);border-radius:8px;padding:10px;overflow:auto;font:12px ui-monospace,Menlo,Consolas,monospace;white-space:pre-wrap;margin:0}
.empty{background:var(--panel);border:1px dashed var(--border);border-radius:10px;padding:18px;color:var(--muted)}
footer{padding:14px 24px;color:var(--muted);font-size:11.5px;border-top:1px solid var(--border)}
@media(max-width:860px){.layout{grid-template-columns:1fr}aside{border-right:none;border-bottom:1px solid var(--border);max-height:260px}main{max-height:none}.assert{grid-template-columns:20px 1fr}}
"##);
    h.push_str("</style></head><body>");

    let _ = write!(
        h,
        r##"<header class="top"><div><h1>TimeFault Dashboard</h1><div class="sub">Static export · {} run(s) · generated by TimeFault v{}</div></div><div class="stats"><div class="stat">Total<b>{}</b></div><div class="stat ok">Passed<b>{}</b></div><div class="stat bad">Failed<b>{}</b></div><div class="stat warn">Unsupported / Error<b>{}</b></div></div></header>"##,
        total,
        html_escape(env!("CARGO_PKG_VERSION")),
        total,
        passed,
        failed,
        other
    );
    h.push_str(
        "<div class=\"layout\"><aside id=\"run-list\"></aside><main id=\"detail\"></main></div>",
    );
    h.push_str("<footer>All clock faults shown here are virtual (process-level) simulations; the host system clock and NTP were not modified. This page is self-contained and makes no network requests.</footer>");
    let _ = write!(
        h,
        "<script id=\"runs-data\" type=\"application/json\">{}</script>",
        data
    );
    h.push_str(r##"<script>
(function(){
"use strict";
var RUNS=[];
try{RUNS=JSON.parse(document.getElementById("runs-data").textContent)||[];}catch(e){RUNS=[];}
function esc(v){return String(v==null?"":v).replace(/&/g,"&amp;").replace(/</g,"&lt;").replace(/>/g,"&gt;").replace(/"/g,"&quot;").replace(/'/g,"&#39;");}
function pill(status){var s=String(status||"unknown");return '<span class="pill '+esc(s)+'">'+esc(s)+'</span>';}
function fmtDur(ns){if(ns==null)return "-";var neg=ns<0;ns=Math.abs(ns);var s=ns/1e9;var out;if(s<1e-3){out=ns+" ns";}else if(s<1){out=(ns/1e6).toFixed(3)+" ms";}else if(s<120){out=(ns/1e9).toFixed(3)+" s";}else if(s<7200){out=(ns/60e9).toFixed(2)+" min";}else if(s<172800){out=(ns/3600e9).toFixed(2)+" h";}else{out=(ns/86400e9).toFixed(2)+" d";}return (neg?"-":"")+out;}
function fmtNum(n){if(n==null)return "-";return Number(n).toLocaleString("en-US");}
function card(k,v){return '<div class="card"><div class="k">'+esc(k)+'</div><div class="v">'+v+'</div></div>';}
var selected=0,tab="overview";
function renderList(){
  var el=document.getElementById("run-list");
  if(!RUNS.length){el.innerHTML='<div class="empty">No recorded runs in this store. Run <code>timefault run --scenario &lt;id&gt;</code> first.</div>';return;}
  el.innerHTML=RUNS.map(function(r,i){
    var total=0,bad=0;(r.steps||[]).forEach(function(s){(s.assertions||[]).forEach(function(a){total++;if(!a.passed)bad++;});});
    return '<button class="run-item'+(i===selected?" active":"")+'" data-i="'+i+'"><div class="name">'+esc(r.scenario&&r.scenario.name)+'</div><div class="meta"><span>'+esc(r.scenario&&r.scenario.id)+'</span>'+pill(r.status)+'</div><div class="meta"><span>'+esc(r.started_at)+'</span><span>'+bad+'/'+total+' failed</span></div></button>';
  }).join("");
  Array.prototype.forEach.call(el.querySelectorAll(".run-item"),function(b){b.addEventListener("click",function(){selected=Number(b.getAttribute("data-i"));tab="overview";renderList();renderDetail();});});
}
function tabsHtml(r){
  var t=[["overview","Overview"],["steps","Steps &amp; Assertions"],["timeline","Timeline ("+((r.events||[]).length)+")"],["clock","Clock History ("+((r.clock_history||[]).length)+")"]];
  if(r.scheduler)t.push(["scheduler","Scheduler"]);
  if(r.cluster)t.push(["cluster","Cluster"]);
  if(r.command)t.push(["command","Command"]);
  return '<div class="tabs">'+t.map(function(x){return '<button class="tab'+(tab===x[0]?" active":"")+'" data-tab="'+x[0]+'">'+x[1]+'</button>';}).join("")+'</div>';
}
function overview(r){
  var total=0,bad=0;(r.steps||[]).forEach(function(s){(s.assertions||[]).forEach(function(a){total++;if(!a.passed)bad++;});});
  var html='<div class="grid">'
    +card("Run ID",'<code>'+esc(r.run_id)+'</code>')
    +card("Status",pill(r.status))
    +card("Scenario",esc(r.scenario&&r.scenario.name)+' <span class="muted">v'+esc(r.scenario&&r.scenario.version)+'</span>')
    +card("Category",esc(r.scenario&&r.scenario.category))
    +card("Adapter",esc(r.adapter&&r.adapter.id)+' <span class="muted">('+esc(r.adapter&&r.adapter.status)+')</span>')
    +card("Assertions",'<span class="'+(bad?"bad":"ok")+'">'+(total-bad)+' passed</span> / '+total)
    +card("Virtual duration",esc(fmtDur(r.virtual_duration_nanos)))
    +card("Real duration",esc(fmtNum(r.duration_ms))+' ms')
    +card("Timezone",esc(r.environment&&r.environment.timezone))
    +card("Virtual start",'<code>'+esc(r.environment&&r.environment.start)+'</code>')
    +card("Recorded at",esc(r.started_at))
    +card("Event digest",'<code>'+esc(r.event_digest)+'</code>')
    +'</div>';
  if(r.scenario&&r.scenario.description)html+='<p class="muted">'+esc(r.scenario.description)+'</p>';
  if(r.error)html+='<h2>Error</h2><pre class="bad">'+esc(r.error)+'</pre>';
  if(r.failure_step)html+='<h2>Failure</h2><div class="empty">Failed at step <code>'+esc(r.failure_step)+'</code></div>';
  html+='<h2>Reproduce</h2><pre>'+esc(r.reproduce_command)+'</pre>';
  if(r.adapter&&r.adapter.limitations&&r.adapter.limitations.length){
    html+='<h2>Adapter limitations</h2><table><tr><th>Limitation</th></tr>'+r.adapter.limitations.map(function(l){return '<tr><td>'+esc(l)+'</td></tr>';}).join("")+'</table>';
  }
  return html;
}
function steps(r){
  if(!r.steps||!r.steps.length)return '<div class="empty">No steps recorded.</div>';
  return r.steps.map(function(s){
    var rows=(s.assertions||[]).map(function(a){
      return '<div class="assert"><span class="'+(a.passed?"ok":"bad")+'">'+(a.passed?"&#10003;":"&#10007;")+'</span><span><code>'+esc(a.assertion_type)+'</code></span><span>expected <code>'+esc(a.expected)+'</code> · actual <code>'+esc(a.actual)+'</code>'+(a.message?'<br><span class="muted">'+esc(a.message)+'</span>':'')+'</span></div>';
    }).join("");
    return '<div class="step"><div class="step-h"><div><h3>#'+esc(s.index)+' '+esc(s.id)+'</h3>'+(s.description?'<div class="muted">'+esc(s.description)+'</div>':'')+'</div><div>'+(s.passed?'<span class="pill passed">passed</span>':'<span class="pill failed">failed</span>')+'</div></div><div class="step-b"><div class="muted" style="padding:6px 0;font-size:12px">after '+esc(fmtDur(s.after_nanos))+' · elapsed '+esc(fmtDur(s.elapsed_nanos))+' · wall '+esc(s.wall_before)+' → '+esc(s.wall_after)+'</div>'+rows+'</div></div>';
  }).join("");
}
function timeline(r){
  var ev=r.events||[];if(!ev.length)return '<div class="empty">No events recorded.</div>';
  return '<table><tr><th>#</th><th>Step</th><th>Kind</th><th>Wall</th><th>Monotonic (ns)</th><th>Detail</th></tr>'+ev.map(function(e){
    return '<tr><td>'+esc(e.seq)+'</td><td>'+esc(e.step||"-")+'</td><td><code>'+esc(e.kind)+'</code></td><td>'+esc(e.at_wall)+'</td><td>'+esc(fmtNum(e.at_monotonic_nanos))+'</td><td><code>'+esc(JSON.stringify(e.detail))+'</code></td></tr>';
  }).join("")+'</table>';
}
function clock(r){
  var ch=r.clock_history||[];if(!ch.length)return '<div class="empty">No clock events recorded.</div>';
  return '<table><tr><th>#</th><th>Kind</th><th>Wall before</th><th>Wall after</th><th>Monotonic before → after (ns)</th><th>Note</th></tr>'+ch.map(function(c){
    var rollback=c.wall_after<c.wall_before?' <span class="pill failed">rollback</span>':'';
    return '<tr><td>'+esc(c.seq)+'</td><td><code>'+esc(c.kind)+'</code></td><td>'+esc(c.wall_before)+'</td><td>'+esc(c.wall_after)+rollback+'</td><td>'+esc(fmtNum(c.monotonic_before_nanos))+' → '+esc(fmtNum(c.monotonic_after_nanos))+'</td><td>'+esc(c.note||"")+'</td></tr>';
  }).join("")+'</table>';
}
function scheduler(r){
  var s=r.scheduler;if(!s)return '<div class="empty">No scheduler activity in this run.</div>';
  var names=Object.keys(s.summaries||{});
  var html='<h2>Summary</h2>';
  if(!names.length){html+='<div class="empty">No scheduled jobs.</div>';}else{
    html+='<table><tr><th>Job</th><th>Executions</th><th>Attempts</th><th>Expired</th></tr>'+names.map(function(n){var x=s.summaries[n];return '<tr><td>'+esc(x.job||n)+'</td><td>'+esc(x.executions)+'</td><td>'+esc(x.attempts)+'</td><td>'+esc(x.expired)+'</td></tr>';}).join("")+'</table>';
  }
  html+='<h2>Attempts</h2>';
  if(!(s.records||[]).length){html+='<div class="empty">No attempts recorded.</div>';}else{
    html+='<table><tr><th>Job</th><th>Slot</th><th>Attempt</th><th>Scheduled at</th><th>Fired at</th><th>Status</th><th>Detail</th></tr>'+s.records.map(function(a){
      return '<tr><td>'+esc(a.job)+'</td><td>'+esc(a.slot)+'</td><td>'+esc(a.attempt)+'</td><td>'+esc(a.scheduled_at)+'</td><td>'+esc(a.fired_at)+'</td><td><code>'+esc(a.status)+'</code></td><td>'+esc(a.detail)+'</td></tr>';
    }).join("")+'</table>';
  }
  html+='<p class="muted">Duplicate slots detected: '+esc(s.duplicate_slots)+'</p>';
  return html;
}
function cluster(r){
  var c=r.cluster;if(!c)return '<div class="empty">No cluster simulation in this run.</div>';
  var nodes=c.nodes||[];if(!nodes.length)return '<div class="empty">Cluster has no nodes.</div>';
  var html='<table><tr><th>Node</th><th>Wall</th><th>Skew vs true time</th><th>Monotonic (ns)</th><th>Frozen</th><th>Rate (ppm)</th><th>Drift (ppm)</th></tr>'+nodes.map(function(n){
    return '<tr><td><code>'+esc(n.id)+'</code></td><td>'+esc(n.wall)+'</td><td>'+esc(fmtDur(n.skew_nanos))+' ('+esc(fmtNum(n.skew_nanos))+' ns)</td><td>'+esc(fmtNum(n.monotonic_nanos))+'</td><td>'+esc(n.frozen)+'</td><td>'+esc(n.rate_ppm)+'</td><td>'+esc(n.drift_ppm)+'</td></tr>';
  }).join("")+'</table>';
  var parts=c.partitions||[];
  if(parts.length){html2='<p><strong>Active partition groups:</strong> '+parts.map(function(g){return '<code>['+esc(g.join(", "))+']</code>';}).join(" | ")+'</p>';}else{html2='';}
  var msgs=c.messages||[];
  if(msgs.length){
    html2+='<h3>Messages</h3><table><tr><th>#</th><th>From</th><th>To</th><th>Payload</th><th>Sent (true time)</th><th>Sender wall</th><th>Due</th><th>Delivered</th><th>Status</th><th>Detail</th></tr>'+msgs.map(function(m){
      return '<tr><td>'+esc(m.id)+'</td><td><code>'+esc(m.from)+'</code></td><td><code>'+esc(m.to)+'</code></td><td>'+esc(m.payload==null?"-":m.payload)+'</td><td>'+esc(m.sent_at)+'</td><td>'+esc(m.sent_wall)+'</td><td>'+esc(m.due_at)+'</td><td>'+esc(m.delivered_at==null?"-":m.delivered_at)+'</td><td><code>'+esc(m.status)+'</code></td><td>'+esc(m.detail)+'</td></tr>';
    }).join("")+'</table>';
  }
  return html+html2;
}
function command(r){
  var c=r.command;if(!c)return '<div class="empty">No user command was executed for this run.</div>';
  var html='<div class="grid">'+card("Program",'<code>'+esc(c.program)+'</code>')+card("Arguments",'<code>'+esc((c.args||[]).join(" "))+'</code>')+card("Exit code",esc(c.exit_code==null?"none":c.exit_code))+card("Timed out",esc(c.timed_out))+card("Duration",esc(fmtNum(c.duration_ms))+' ms')+'</div>';
  html+='<h2>stdout</h2><pre>'+esc(c.stdout||"")+'</pre><h2>stderr</h2><pre>'+esc(c.stderr||"")+'</pre>';
  return html;
}
function renderDetail(){
  var el=document.getElementById("detail");
  if(!RUNS.length){el.innerHTML='<div class="empty">Nothing to show yet.</div>';return;}
  var r=RUNS[Math.min(selected,RUNS.length-1)];
  var body="";
  if(tab==="overview")body=overview(r);else if(tab==="steps")body=steps(r);else if(tab==="timeline")body=timeline(r);else if(tab==="clock")body=clock(r);else if(tab==="scheduler")body=scheduler(r);else if(tab==="cluster")body=cluster(r);else if(tab==="command")body=command(r);
  el.innerHTML='<div class="head"><div><h3>'+esc(r.scenario&&r.scenario.name)+'</h3><div class="muted"><code>'+esc(r.scenario&&r.scenario.id)+'</code> · '+esc(r.started_at)+'</div></div>'+pill(r.status)+'</div>'+tabsHtml(r)+body;
  Array.prototype.forEach.call(el.querySelectorAll(".tab"),function(b){b.addEventListener("click",function(){tab=b.getAttribute("data-tab");renderDetail();});});
}
renderList();renderDetail();
})();
</script></body></html>"##);
    h
}

/// Format selector for the CLI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportFormat {
    Json,
    Markdown,
    JUnit,
    Html,
}

impl ReportFormat {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "json" => Some(ReportFormat::Json),
            "md" | "markdown" => Some(ReportFormat::Markdown),
            "junit" | "junit-xml" | "xml" => Some(ReportFormat::JUnit),
            "html" => Some(ReportFormat::Html),
            _ => None,
        }
    }
}

pub fn render(rec: &RunRecord, format: ReportFormat) -> Result<String> {
    Ok(match format {
        ReportFormat::Json => render_json(rec)?,
        ReportFormat::Markdown => render_markdown(rec),
        ReportFormat::JUnit => render_junit(rec),
        ReportFormat::Html => render_html(rec),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_record() -> RunRecord {
        let builtin = timefault_scenario::builtin_scenarios()
            .iter()
            .find(|b| b.id == "leap-year")
            .expect("leap-year builtin");
        let doc = timefault_scenario::load_scenario(builtin.yaml).expect("load scenario");
        let opts = timefault_runner::RunOptions {
            command: None,
            adapter: Some("engine".into()),
            reproduce_command: String::new(),
            protocol_dir: None,
        };
        timefault_runner::execute_scenario(&doc, &opts).expect("execute scenario")
    }

    #[test]
    fn store_round_trips_runs_and_scenario_source() {
        let root = std::env::temp_dir().join(format!(
            "timefault-report-store-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let store = RunStore::new(&root);
        let rec = sample_record();
        store.save(&rec).unwrap();
        let loaded = store.load("latest").unwrap();
        assert_eq!(loaded.run_id, rec.run_id);
        assert_eq!(loaded.event_digest, rec.event_digest);
        assert_eq!(loaded.status, rec.status);
        let by_id = store.load(&rec.run_id).unwrap();
        assert_eq!(by_id.run_id, rec.run_id);
        let list = store.list().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].run_id, rec.run_id);
        store
            .save_scenario_source(&rec.run_id, "schema_version: \"1.0\"\n")
            .unwrap();
        assert_eq!(
            store.load_scenario_source(&rec.run_id).unwrap(),
            "schema_version: \"1.0\"\n"
        );
        assert!(store.load_scenario_source("missing-run").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn dashboard_is_self_contained_and_escapes_embedded_data() {
        let html = render_dashboard(&[]);
        assert!(html.starts_with("<!doctype html>"));
        assert!(html.contains("<title>TimeFault Dashboard</title>"));
        assert!(html.contains("type=\"application/json\">[]</script>"));
        assert!(!html.contains("<script src"));
        assert!(!html.contains("<link "));
        assert!(!html.contains("http://"));
        assert!(!html.contains("https://"));
    }
}
