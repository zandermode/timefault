//! Runtime adapters: honest capability declarations plus a supervised,
//! timeout-bounded process runner for user-provided test commands.
//!
//! TimeFault never executes scripts named inside a scenario file. A test
//! command is only ever run when the user passes it explicitly on the command
//! line after `--`.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use timefault_core::{
    Capability, CapabilityMatrix, CapabilityStatus, ErrorCode, Result, TimeFaultError,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdapterStatus {
    /// Adapter package exists and is exercised by tests.
    Implemented,
    /// Adapter covers a subset of capabilities (listed honestly in the matrix).
    Partial,
    /// Descriptor only; no adapter package shipped yet.
    Planned,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdapterDescriptor {
    pub id: String,
    pub language: String,
    pub package: String,
    pub version: String,
    pub status: AdapterStatus,
    pub executable: Option<String>,
    pub matrix: CapabilityMatrix,
}

impl AdapterDescriptor {
    /// Whether the adapter's executable is available on this machine.
    pub fn detected(&self) -> bool {
        match &self.executable {
            Some(exe) => which(exe).is_some(),
            None => false,
        }
    }

    /// Whether the process-level adapter package is usable.
    pub fn available(&self) -> bool {
        matches!(
            self.status,
            AdapterStatus::Implemented | AdapterStatus::Partial
        ) && self.detected()
    }
}

fn cap(supported: bool, note: &str) -> CapabilityStatus {
    CapabilityStatus {
        supported,
        note: note.to_string(),
    }
}

fn matrix(
    adapter: &str,
    version: &str,
    entries: &[(Capability, bool, &str)],
    limitations: &[&str],
) -> CapabilityMatrix {
    let mut capabilities = BTreeMap::new();
    for c in Capability::ALL {
        capabilities.insert(*c, cap(false, "not supported by this adapter"));
    }
    for (c, supported, note) in entries {
        capabilities.insert(*c, cap(*supported, note));
    }
    CapabilityMatrix {
        adapter: adapter.to_string(),
        version: version.to_string(),
        capabilities,
        limitations: limitations.iter().map(|s| s.to_string()).collect(),
    }
}

/// All known adapters, including planned ones (reported honestly).
pub fn all_adapters() -> Vec<AdapterDescriptor> {
    vec![
        AdapterDescriptor {
            id: "python".into(),
            language: "Python".into(),
            package: "timefault-python + pytest-timefault".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            status: AdapterStatus::Implemented,
            executable: Some("python".into()),
            matrix: matrix(
                "python",
                env!("CARGO_PKG_VERSION"),
                &[
                    (Capability::WallClock, true, "explicit timefault_python.Clock plus pure-Python patching of time.time/time_ns, time.sleep, time.localtime/gmtime/ctime/asctime/strftime (no-argument forms), time.clock_gettime/clock_gettime_ns and datetime.datetime.now/utcnow/today via install() or --timefault-patch"),
                    (Capability::WallClockRollback, true, "Clock.rewind_wall / Clock.set_wall / negative Clock.jump_wall"),
                    (Capability::MonotonicClock, true, "Clock.monotonic() and patched time.monotonic/time.monotonic_ns; rollback never moves monotonic backwards"),
                    (Capability::Timer, true, "Clock.sleep() and patched time.sleep (virtual tick); time-machine backend optional via install(backend='time-machine')"),
                    (Capability::AsyncTimer, true, "asyncio loop.time() reads the virtual monotonic clock after patching (patching.patch / patch_loop); timers fire when the virtual clock advances and the loop runs again"),
                    (Capability::TimezoneDatabase, true, "stdlib zoneinfo (system IANA tzdata)"),
                    (Capability::Calendar, true, "stdlib datetime/calendar"),
                    (Capability::Scheduler, false, "no Python scheduler framework adapter yet (the engine's SchedulerSim is available to every adapter)"),
                    (Capability::ClockRate, true, "Clock.tick() applies rate and drift; patched time.sleep honours them"),
                    (Capability::TimestampBounds, true, "Clock.fits_int32 / overflows_int32 and unix_timestamp"),
                    (Capability::DeterministicReplay, true, "scenario time events are replayed deterministically by the engine"),
                ],
                &[
                    "Patching is process-local; other threads see the default clock unless they enter `use_clock(clock)` (thread-local clock override).",
                    "Names bound before patching (for example `from datetime import datetime`) keep the original class.",
                    "C extensions calling the OS clock directly are not affected; time.mktime, time.process_time, time.perf_counter and time.thread_time are not patched.",
                    "time-machine integration is optional; the default patcher needs no third-party package.",
                ],
            ),
        },
        AdapterDescriptor {
            id: "node".into(),
            language: "JavaScript / TypeScript (Node.js)".into(),
            package: "timefault-node".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            status: AdapterStatus::Implemented,
            executable: Some("node".into()),
            matrix: matrix(
                "node",
                env!("CARGO_PKG_VERSION"),
                &[
                    (Capability::WallClock, true, "installVirtualClock patches global Date"),
                    (Capability::WallClockRollback, true, "clock.rewindWall / clock.setWall"),
                    (Capability::MonotonicClock, true, "performance.now and process.hrtime are patched to a virtual monotonic clock"),
                    (Capability::Timer, true, "setTimeout / setInterval / setImmediate are driven by the virtual clock at their exact due instants"),
                    (Capability::AsyncTimer, true, "node:timers/promises (setTimeout, setInterval, setImmediate, scheduler.wait/yield) is redirected to the virtual clock by the ESM loader hook `node --import timefault-node/register` (requires Node.js >= 22.15)"),
                    (Capability::TimezoneDatabase, true, "Intl.DateTimeFormat with full ICU tzdata"),
                    (Capability::Calendar, true, "Date UTC arithmetic"),
                    (Capability::Scheduler, false, "no Node scheduler framework adapter yet (the engine's SchedulerSim is available to every adapter)"),
                    (Capability::ClockRate, true, "clock.setRate / clock.setDriftPpm"),
                    (Capability::TimestampBounds, true, "Date range and 32-bit timestamp checks"),
                    (Capability::DeterministicReplay, true, "scenario time events are replayed deterministically by the engine"),
                ],
                &[
                    "Native addons that call the OS clock directly are not intercepted.",
                    "Worker threads are not intercepted.",
                    "node:timers/promises interception requires Node.js >= 22.15 and `--import timefault-node/register`; without the loader hook the builtin module is untouched.",
                    "Date() called without `new` returns the virtual time string through a Proxy wrapper; `instanceof Date` still holds.",
                    "Sinon / Jest / Vitest fake timers remain usable; timefault-node is self-contained and does not require them.",
                ],
            ),
        },
        AdapterDescriptor {
            id: "rust".into(),
            language: "Rust".into(),
            package: "timefault-sdk".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            status: AdapterStatus::Partial,
            executable: None,
            matrix: matrix(
                "rust",
                env!("CARGO_PKG_VERSION"),
                &[
                    (Capability::WallClock, true, "timefault_sdk::VClock dependency injection"),
                    (Capability::WallClockRollback, true, "VClock::rewind"),
                    (Capability::MonotonicClock, true, "VClock::monotonic_now"),
                    (Capability::Timer, true, "TimerQueue bound to wall or monotonic domain"),
                    (Capability::AsyncTimer, true, "tokio::time paused-clock bridge: timefault_sdk::tokio_bridge::TokioBridge (crate feature `tokio`) drives tokio::time::sleep/timeout/interval from the virtual clock"),
                    (Capability::TimezoneDatabase, true, "timefault-timezone (chrono-tz)"),
                    (Capability::Calendar, true, "timefault-timezone::calendar"),
                    (Capability::Scheduler, true, "timefault-scheduler simulation"),
                    (Capability::ClockRate, true, "VClock::set_rate / set_drift_ppm"),
                    (Capability::TimestampBounds, true, "integer timestamp helpers"),
                    (Capability::DeterministicReplay, true, "engine replay"),
                ],
                &[
                    "Rust uses dependency injection for std::time and chrono::Utc::now: they are not intercepted globally.",
                    "tokio::time support requires the `tokio` feature of timefault-sdk, a paused Tokio runtime (TokioBridge::new_paused or #[tokio::test(start_paused = true)]) and Tokio's test-util feature.",
                ],
            ),
        },
        AdapterDescriptor {
            id: "java".into(),
            language: "Java".into(),
            package: "timefault-java (com.timefault.VirtualClock)".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            status: AdapterStatus::Implemented,
            executable: Some("java".into()),
            matrix: matrix(
                "java",
                env!("CARGO_PKG_VERSION"),
                &[
                    (Capability::WallClock, true, "com.timefault.VirtualClock extends java.time.Clock (instant/millis/withZone) for dependency injection"),
                    (Capability::WallClockRollback, true, "rewindWall / setWall / negative jumpWall"),
                    (Capability::MonotonicClock, true, "VirtualClock.monotonicNanos() never moves backwards"),
                    (Capability::Timer, true, "scheduleAfter / scheduleEvery virtual timers bound to the monotonic domain, fired at exact due instants; VirtualScheduledExecutorService implements ScheduledExecutorService (immediate, one-shot, fixed-rate, fixed-delay) on the virtual clock"),
                    (Capability::AsyncTimer, false, "CompletableFuture.delayed and Executors.newScheduledThreadPool are not intercepted; use VirtualScheduledExecutorService for scheduled tasks on the virtual clock"),
                    (Capability::TimezoneDatabase, true, "java.time.ZoneId with the JDK tzdb"),
                    (Capability::Calendar, true, "java.time (ZonedDateTime, OffsetDateTime, Instant)"),
                    (Capability::Scheduler, false, "no Java scheduler framework adapter yet (the engine's SchedulerSim is available to every adapter)"),
                    (Capability::ClockRate, true, "setRate / setDriftPpm / tick"),
                    (Capability::TimestampBounds, true, "fitsInt32 / overflowsInt32"),
                    (Capability::DeterministicReplay, true, "fromEnvironment reads the TIMEFAULT_* protocol; scenario time events replay deterministically"),
                ],
                &[
                    "Dependency injection only: Instant.now(), System.currentTimeMillis() and Thread.sleep read the host clock.",
                    "JUnit 5: com.timefault.junit5.TimeFaultExtension with @TimeFaultClock injects VirtualClock / java.time.Clock parameters and reads TIMEFAULT_WALL_TIME, TIMEFAULT_TIMEZONE and TIMEFAULT_MONOTONIC_NS; other test frameworks construct VirtualClock directly.",
                ],
            ),
        },
        AdapterDescriptor {
            id: "go".into(),
            language: "Go".into(),
            package: "timefault-go (github.com/zandermode/timefault/adapters/go/timefault)".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            status: AdapterStatus::Implemented,
            executable: Some("go".into()),
            matrix: matrix(
                "go",
                env!("CARGO_PKG_VERSION"),
                &[
                    (Capability::WallClock, true, "*timefault.Clock Now/NowIn/Time dependency injection"),
                    (Capability::WallClockRollback, true, "RewindWall / SetWall / negative JumpWall"),
                    (Capability::MonotonicClock, true, "Clock.Monotonic() never decreases"),
                    (Capability::Timer, true, "ScheduleAfter / ScheduleEvery virtual timers on the monotonic domain; stdlib-style Since / Until / After / NewTimer / AfterFunc / NewTicker are driven by the same virtual clock"),
                    (Capability::AsyncTimer, false, "the standard library time.After / time.NewTimer / time.NewTicker are not intercepted globally; the Clock equivalents After / NewTimer / AfterFunc / NewTicker are"),
                    (Capability::TimezoneDatabase, true, "time.LoadLocation (system IANA tzdata)"),
                    (Capability::Calendar, true, "time package (Date, Weekday, AddDate)"),
                    (Capability::Scheduler, false, "no Go scheduler framework adapter yet (the engine's SchedulerSim is available to every adapter)"),
                    (Capability::ClockRate, true, "SetRate / SetDriftPpm / Tick"),
                    (Capability::TimestampBounds, true, "FitsInt32 / OverflowsInt32"),
                    (Capability::DeterministicReplay, true, "FromEnvironment reads the TIMEFAULT_* protocol; scenario time events replay deterministically"),
                ],
                &[
                    "Dependency injection only: time.Now() and time.Sleep read the host clock.",
                    "Standard-library time.After, time.NewTimer, time.NewTicker and time.Sleep are not intercepted; use the Clock's After, NewTimer, AfterFunc, NewTicker, Since, Until and Sleep.",
                ],
            ),
        },
        AdapterDescriptor {
            id: "dotnet".into(),
            language: ".NET".into(),
            package: "TimeFault.Clock (TimeFault.VirtualTimeProvider)".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            status: AdapterStatus::Implemented,
            executable: Some("dotnet".into()),
            matrix: matrix(
                "dotnet",
                env!("CARGO_PKG_VERSION"),
                &[
                    (Capability::WallClock, true, "VirtualTimeProvider : TimeProvider overrides GetUtcNow/LocalTimeZone (DateTimeOffset, UTC)"),
                    (Capability::WallClockRollback, true, "RewindWall / SetWall / JumpWall"),
                    (Capability::MonotonicClock, true, "GetTimestamp() at 10 MHz (TimeSpan ticks) from the virtual monotonic clock"),
                    (Capability::Timer, true, "CreateTimer returns virtual ITimer fired at exact due instants; Change/Dispose supported"),
                    (Capability::AsyncTimer, true, "TimeProvider-aware async APIs (Task.Delay(TimeSpan, TimeProvider), PeriodicTimer, WaitAsync) run on the virtual clock"),
                    (Capability::TimezoneDatabase, true, "TimeZoneInfo (system IANA/Windows tzdata)"),
                    (Capability::Calendar, true, "DateTimeOffset / TimeZoneInfo"),
                    (Capability::Scheduler, false, "no .NET scheduler framework adapter yet (the engine's SchedulerSim is available to every adapter)"),
                    (Capability::ClockRate, true, "SetRate / SetDriftPpm / Tick"),
                    (Capability::TimestampBounds, true, "FitsInt32 / OverflowsInt32"),
                    (Capability::DeterministicReplay, true, "FromEnvironment reads the TIMEFAULT_* protocol; scenario time events replay deterministically"),
                ],
                &[
                    "Dependency injection only: DateTime.UtcNow / DateTimeOffset.UtcNow read the host clock.",
                    "Async APIs that do not accept a TimeProvider (for example Task.Delay(int)) still use the system timer.",
                ],
            ),
        },
    ]
}

pub fn find_adapter(id: &str) -> Option<AdapterDescriptor> {
    all_adapters().into_iter().find(|a| a.id == id)
}

/// Detect which executable name corresponds to an adapter.
pub fn detect_adapter_for_command(program: &str) -> Option<String> {
    let base = std::path::Path::new(program)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(program)
        .to_ascii_lowercase();
    let id = match base.as_str() {
        "python" | "python3" | "py" | "pytest" => "python",
        "node" | "npm" | "npx" | "pnpm" | "yarn" | "vitest" | "jest" => "node",
        "java" | "mvn" | "gradle" | "gradlew" => "java",
        "go" => "go",
        "dotnet" => "dotnet",
        _ => return None,
    };
    Some(id.to_string())
}

/// Locate an executable on PATH.
pub fn which(exe: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let exts: Vec<String> = std::env::var("PATHEXT")
        .unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".into())
        .split(';')
        .map(|s| s.to_ascii_lowercase())
        .collect();
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(exe);
        if candidate.is_file() {
            return Some(candidate);
        }
        if !exe.contains('.') {
            for ext in &exts {
                let c = dir.join(format!("{exe}{ext}"));
                if c.is_file() {
                    return Some(c);
                }
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Supervised command execution
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub timeout: Duration,
    /// Extra environment variables (protocol variables) to inject.
    pub env: Vec<(String, String)>,
    pub cwd: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandOutcome {
    pub program: String,
    pub args: Vec<String>,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub duration_ms: u128,
}

const MAX_CAPTURE_BYTES: usize = 4 * 1024 * 1024;

/// Run a user-supplied test command with a hard timeout and a sanitized
/// environment (all inherited `TIMEFAULT_*` variables are removed first).
pub fn run_command(spec: &CommandSpec) -> Result<CommandOutcome> {
    let started = Instant::now();
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = &spec.cwd {
        cmd.current_dir(cwd);
    }
    // Isolate from any ambient TimeFault protocol variables.
    for (k, _) in std::env::vars() {
        if k.starts_with("TIMEFAULT_") {
            cmd.env_remove(k);
        }
    }
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
    cmd.env("TIMEFAULT_CHILD", "1");

    let mut child = cmd.spawn().map_err(|e| {
        TimeFaultError::new(
            ErrorCode::Process,
            format!("failed to spawn `{}`: {e}", spec.program),
        )
    })?;

    // Drain stdout/stderr on background threads to avoid pipe deadlocks.
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let out_handle = std::thread::spawn(move || read_limited(stdout_pipe));
    let err_handle = std::thread::spawn(move || read_limited(stderr_pipe));

    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if started.elapsed() >= spec.timeout {
                    timed_out = true;
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => {
                let _ = child.kill();
                return Err(TimeFaultError::new(
                    ErrorCode::Process,
                    format!("failed while waiting for `{}`: {e}", spec.program),
                ));
            }
        }
    };

    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();
    let duration_ms = started.elapsed().as_millis();

    Ok(CommandOutcome {
        program: spec.program.clone(),
        args: spec.args.clone(),
        exit_code: status.and_then(|s| s.code()),
        stdout,
        stderr,
        timed_out,
        duration_ms,
    })
}

fn read_limited<R: Read + Send + 'static>(pipe: Option<R>) -> String {
    let Some(mut p) = pipe else {
        return String::new();
    };
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match p.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if buf.len() < MAX_CAPTURE_BYTES {
                    let take = n.min(MAX_CAPTURE_BYTES - buf.len());
                    buf.extend_from_slice(&chunk[..take]);
                }
            }
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_matrix_is_honest() {
        let py = find_adapter("python").unwrap();
        assert!(py.matrix.supports(Capability::WallClock));
        assert!(py.matrix.supports(Capability::AsyncTimer));
        assert!(!py.matrix.supports(Capability::Scheduler));
        let java = find_adapter("java").unwrap();
        assert_eq!(java.status, AdapterStatus::Implemented);
        assert!(java.matrix.supports(Capability::WallClock));
        assert!(!java.matrix.supports(Capability::Scheduler));
        let go = find_adapter("go").unwrap();
        assert_eq!(go.status, AdapterStatus::Implemented);
        assert!(!go.matrix.supports(Capability::AsyncTimer));
        let dotnet = find_adapter("dotnet").unwrap();
        assert_eq!(dotnet.status, AdapterStatus::Implemented);
        assert!(dotnet.matrix.supports(Capability::AsyncTimer));
        for a in all_adapters() {
            // Every capability in the matrix has an explicit status entry.
            assert_eq!(a.matrix.capabilities.len(), Capability::ALL.len());
        }
    }

    #[test]
    fn detects_adapter_for_commands() {
        assert_eq!(
            detect_adapter_for_command("pytest").as_deref(),
            Some("python")
        );
        assert_eq!(detect_adapter_for_command("npm").as_deref(), Some("node"));
        assert_eq!(detect_adapter_for_command("node").as_deref(), Some("node"));
        assert_eq!(detect_adapter_for_command("bash"), None);
    }
}
