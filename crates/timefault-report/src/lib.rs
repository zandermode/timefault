//! Report engine: local run store plus JSON, Markdown, JUnit XML and HTML
//! renderers. All formats are rendered from the same `RunRecord`.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use timefault_core::{ErrorCode, Result, TimeFaultError};
use timefault_runner::{RunRecord, RunStatus};

/// Local history store under `.timefault/`.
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

impl RunStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn runs_dir(&self) -> PathBuf {
        self.root.join("runs")
    }

    pub fn latest_file(&self) -> PathBuf {
        self.root.join("latest")
    }

    pub fn save(&self, record: &RunRecord) -> Result<PathBuf> {
        let dir = self.runs_dir();
        std::fs::create_dir_all(&dir)
            .map_err(|e| TimeFaultError::io(format!("cannot create {}: {e}", dir.display())))?;
        let path = dir.join(format!("{}.json", record.run_id));
        let data = serde_json::to_vec_pretty(record).map_err(|e| {
            TimeFaultError::new(ErrorCode::Io, format!("cannot serialize run record: {e}"))
        })?;
        std::fs::write(&path, data)
            .map_err(|e| TimeFaultError::io(format!("cannot write {}: {e}", path.display())))?;
        std::fs::write(self.latest_file(), &record.run_id)
            .map_err(|e| TimeFaultError::io(format!("cannot update latest pointer: {e}")))?;
        Ok(path)
    }

    /// Resolve `latest` or a concrete run id to a run record.
    pub fn load(&self, id_or_latest: &str) -> Result<RunRecord> {
        let id = if id_or_latest == "latest" {
            let raw = std::fs::read_to_string(self.latest_file()).map_err(|_| {
                TimeFaultError::new(
                    ErrorCode::NotFound,
                    "no runs recorded yet; run a scenario first",
                )
            })?;
            raw.trim().to_string()
        } else {
            id_or_latest.to_string()
        };
        let path = self.runs_dir().join(format!("{id}.json"));
        let raw = std::fs::read_to_string(&path).map_err(|_| {
            TimeFaultError::new(
                ErrorCode::NotFound,
                format!("run `{id}` not found in {}", self.runs_dir().display()),
            )
        })?;
        serde_json::from_str(&raw).map_err(|e| {
            TimeFaultError::new(ErrorCode::Io, format!("corrupt run record `{id}`: {e}"))
        })
    }

    pub fn list(&self) -> Result<Vec<RunSummary>> {
        let dir = self.runs_dir();
        let mut out = Vec::new();
        let Ok(mut entries) = read_dir_sorted(&dir) else {
            return Ok(out);
        };
        entries.sort();
        for path in entries {
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if let Ok(raw) = std::fs::read_to_string(&path) {
                if let Ok(rec) = serde_json::from_str::<RunRecord>(&raw) {
                    out.push(summarize(&rec));
                }
            }
        }
        out.sort_by_key(|a| std::cmp::Reverse(a.started_at));
        Ok(out)
    }
}

fn read_dir_sorted(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    Ok(std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect())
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
