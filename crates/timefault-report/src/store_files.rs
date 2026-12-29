//! JSON file run store (used when built with `--no-default-features`).

use std::path::{Path, PathBuf};

use timefault_core::{ErrorCode, Result, TimeFaultError};
use timefault_runner::RunRecord;

use crate::{summarize, RunStore, RunSummary};

pub(crate) fn save(store: &RunStore, record: &RunRecord) -> Result<PathBuf> {
    let dir = store.runs_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|e| TimeFaultError::io(format!("cannot create {}: {e}", dir.display())))?;
    let path = dir.join(format!("{}.json", record.run_id));
    let data = serde_json::to_vec_pretty(record).map_err(|e| {
        TimeFaultError::new(ErrorCode::Io, format!("cannot serialize run record: {e}"))
    })?;
    std::fs::write(&path, data)
        .map_err(|e| TimeFaultError::io(format!("cannot write {}: {e}", path.display())))?;
    std::fs::write(store.latest_file(), &record.run_id)
        .map_err(|e| TimeFaultError::io(format!("cannot update latest pointer: {e}")))?;
    Ok(path)
}

pub(crate) fn load(store: &RunStore, id_or_latest: &str) -> Result<RunRecord> {
    let id = if id_or_latest == "latest" {
        let raw = std::fs::read_to_string(store.latest_file()).map_err(|_| {
            TimeFaultError::new(
                ErrorCode::NotFound,
                "no runs recorded yet; run a scenario first",
            )
        })?;
        raw.trim().to_string()
    } else {
        id_or_latest.to_string()
    };
    let path = store.runs_dir().join(format!("{id}.json"));
    let raw = std::fs::read_to_string(&path).map_err(|_| {
        TimeFaultError::new(
            ErrorCode::NotFound,
            format!("run `{id}` not found in {}", store.runs_dir().display()),
        )
    })?;
    serde_json::from_str(&raw)
        .map_err(|e| TimeFaultError::new(ErrorCode::Io, format!("corrupt run record `{id}`: {e}")))
}

pub(crate) fn list(store: &RunStore) -> Result<Vec<RunSummary>> {
    let dir = store.runs_dir();
    let mut out = Vec::new();
    let Ok(entries) = read_dir_sorted(&dir) else {
        return Ok(out);
    };
    let mut entries = entries;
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

pub(crate) fn save_scenario_source(store: &RunStore, run_id: &str, source: &str) -> Result<()> {
    std::fs::create_dir_all(store.runs_dir())
        .map_err(|e| TimeFaultError::io(format!("cannot create runs dir: {e}")))?;
    let path = store.runs_dir().join(format!("{run_id}.scenario.yaml"));
    std::fs::write(&path, source)
        .map_err(|e| TimeFaultError::io(format!("cannot save scenario source: {e}")))
}

pub(crate) fn load_scenario_source(store: &RunStore, run_id: &str) -> Result<String> {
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

fn read_dir_sorted(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    Ok(std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect())
}
