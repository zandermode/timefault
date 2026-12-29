//! SQLite-backed run store (default). Uses bundled SQLite via `rusqlite`.

use std::path::PathBuf;

use rusqlite::{params, Connection, OptionalExtension};
use timefault_core::{ErrorCode, Result, TimeFaultError};
use timefault_runner::RunRecord;

use crate::{summarize, RunStore, RunSummary};

fn db_error(context: &str, e: rusqlite::Error) -> TimeFaultError {
    TimeFaultError::new(ErrorCode::Io, format!("{context}: {e}"))
}

fn open(store: &RunStore) -> Result<Connection> {
    std::fs::create_dir_all(store.root()).map_err(|e| {
        TimeFaultError::io(format!("cannot create {}: {e}", store.root().display()))
    })?;
    let path = store.root().join("timefault.db");
    let conn = Connection::open(&path).map_err(|e| db_error("cannot open run database", e))?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS runs (
            run_id TEXT PRIMARY KEY,
            scenario_id TEXT NOT NULL,
            status TEXT NOT NULL,
            started_at TEXT NOT NULL,
            payload TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS scenario_sources (
            run_id TEXT PRIMARY KEY,
            source TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );",
    )
    .map_err(|e| db_error("cannot initialize run database", e))?;
    Ok(conn)
}

pub(crate) fn save(store: &RunStore, record: &RunRecord) -> Result<PathBuf> {
    let payload = serde_json::to_string(record).map_err(|e| {
        TimeFaultError::new(ErrorCode::Io, format!("cannot serialize run record: {e}"))
    })?;
    let mut conn = open(store)?;
    let tx = conn
        .transaction()
        .map_err(|e| db_error("cannot start transaction", e))?;
    tx.execute(
        "INSERT OR REPLACE INTO runs (run_id, scenario_id, status, started_at, payload)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            record.run_id,
            record.scenario.id,
            record.status.as_str(),
            record.started_at.to_rfc3339(),
            payload
        ],
    )
    .map_err(|e| db_error("cannot store run record", e))?;
    tx.execute(
        "INSERT OR REPLACE INTO meta (key, value) VALUES ('latest', ?1)",
        params![record.run_id],
    )
    .map_err(|e| db_error("cannot update latest pointer", e))?;
    tx.commit()
        .map_err(|e| db_error("cannot commit run record", e))?;
    Ok(db_path(store))
}

fn resolve_id(conn: &Connection, id_or_latest: &str) -> Result<String> {
    if id_or_latest != "latest" {
        return Ok(id_or_latest.to_string());
    }
    let latest: Option<String> = conn
        .query_row("SELECT value FROM meta WHERE key = 'latest'", [], |r| {
            r.get(0)
        })
        .optional()
        .map_err(|e| db_error("cannot read latest pointer", e))?;
    latest.ok_or_else(|| {
        TimeFaultError::new(
            ErrorCode::NotFound,
            "no runs recorded yet; run a scenario first",
        )
    })
}

pub(crate) fn load(store: &RunStore, id_or_latest: &str) -> Result<RunRecord> {
    let conn = open(store)?;
    let id = resolve_id(&conn, id_or_latest)?;
    let payload: Option<String> = conn
        .query_row(
            "SELECT payload FROM runs WHERE run_id = ?1",
            params![id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| db_error("cannot read run record", e))?;
    let payload = payload.ok_or_else(|| {
        TimeFaultError::new(
            ErrorCode::NotFound,
            format!("run `{id}` not found in {}", db_path(store).display()),
        )
    })?;
    serde_json::from_str(&payload)
        .map_err(|e| TimeFaultError::new(ErrorCode::Io, format!("corrupt run record `{id}`: {e}")))
}

pub(crate) fn list(store: &RunStore) -> Result<Vec<RunSummary>> {
    let db = db_path(store);
    if !db.exists() {
        return Ok(Vec::new());
    }
    let conn = open(store)?;
    let mut stmt = conn
        .prepare("SELECT payload FROM runs")
        .map_err(|e| db_error("cannot query runs", e))?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|e| db_error("cannot query runs", e))?;
    let mut out = Vec::new();
    for row in rows {
        let payload = row.map_err(|e| db_error("cannot read run row", e))?;
        if let Ok(rec) = serde_json::from_str::<RunRecord>(&payload) {
            out.push(summarize(&rec));
        }
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.started_at));
    Ok(out)
}

pub(crate) fn save_scenario_source(store: &RunStore, run_id: &str, source: &str) -> Result<()> {
    let conn = open(store)?;
    conn.execute(
        "INSERT OR REPLACE INTO scenario_sources (run_id, source) VALUES (?1, ?2)",
        params![run_id, source],
    )
    .map_err(|e| db_error("cannot store scenario source", e))?;
    Ok(())
}

pub(crate) fn load_scenario_source(store: &RunStore, run_id: &str) -> Result<String> {
    let conn = open(store)?;
    let source: Option<String> = conn
        .query_row(
            "SELECT source FROM scenario_sources WHERE run_id = ?1",
            params![run_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| db_error("cannot read scenario source", e))?;
    source.ok_or_else(|| {
        TimeFaultError::new(
            ErrorCode::NotFound,
            format!(
                "scenario source for run `{run_id}` was not saved in {}; replay needs the original scenario file",
                db_path(store).display()
            ),
        )
    })
}

fn db_path(store: &RunStore) -> PathBuf {
    store.root().join("timefault.db")
}
