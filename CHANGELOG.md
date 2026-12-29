# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and this project
adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

_Nothing yet._

## [0.2.0] - 2026-12-29

### Added

- Python patching of `time.localtime`/`gmtime`/`ctime`/`asctime`/`strftime`
  (no-argument forms) and `time.clock_gettime`/`clock_gettime_ns`; thread-local
  clock override via `timefault_python.use_clock(clock)` (25 pytest tests).
- Node.js `Date()` called without `new` returns the virtual time string via a
  Proxy wrapper around the patched `Date` class (21 tests).
- Java `com.timefault.VirtualScheduledExecutorService`: a
  `ScheduledExecutorService` driven by `VirtualClock` (immediate, one-shot,
  fixed-rate, fixed-delay tasks, cancellation, shutdown semantics; 11 tests).
- Java JUnit 5 extension `com.timefault.junit5.TimeFaultExtension` with
  `@TimeFaultClock` (class or method annotation, `TIMEFAULT_*` fallback,
  injects `VirtualClock` / `java.time.Clock`; 6 JUnit 5 tests).
  `adapters/java/run-tests.sh` downloads the JUnit Platform Console Standalone
  1.10.2 jar from Maven Central and runs the JUnit 5 tests; `pom.xml` declares
  the JUnit API as a provided, optional dependency.
- Go stdlib-style virtual timers on `Clock`: `Since`, `Until`, `After`,
  `NewTimer` (`Stop`/`Reset`), `AfterFunc`, `NewTicker` (`Stop`/`Reset`)
  (16 tests).
- .NET tests for `PeriodicTimer` and `Task.WaitAsync(TimeSpan, TimeProvider)`
  on the virtual clock (13 tests).
- Distributed network model: cluster actions `partition` (groups),
  `heal` and `send` (`from`, `to`, optional `delay` and `payload`);
  `MessageRecord`/`MessageStatus` with `sent_at`, `sent_wall` (sender clock),
  `due_at`, `delivered_at`; delivery at due time when endpoints are connected,
  drop when partitioned at send time (zero delay) or at due time (delayed).
- Assertions `messages_delivered`, `messages_dropped`, `messages_pending`;
  run record `cluster.messages` and `cluster.partitions`; Markdown, HTML and
  dashboard rendering of partitions and messages.
- Built-in scenario `partition-message-loss` (23 built-in scenarios in total).
- `timefault compare <run-a> <run-b> [--json]` (run ids, `latest` or exported
  result JSON files): scenario, status, event digest and element-wise event
  diff, assertion diff, clock history, cluster node skew deltas, message counts
  and partitions; exit code 0 = identical, 1 = different.
- `timefault dashboard --serve [--host 127.0.0.1] [--port 7878]`: local
  read-only HTTP server (standard library `TcpListener`) that regenerates the
  dashboard HTML per request and exposes `/api/runs`, `/api/runs/<id>` and
  `/healthz`; `--port 0` picks a free port.
- JSON Schemas updated for `partition`/`heal`/`send` cluster actions, message
  assertions, and `cluster.messages`/`cluster.partitions` in the result schema.
- SQLite-backed run store (bundled `rusqlite`, `.timefault/timefault.db`,
  tables `runs`, `scenario_sources`, `meta`) enabled by default; the previous
  JSON-file store remains available with `--no-default-features`.
- Python pure-Python transparent patching (`timefault_python.patching`,
  `install(clock, backend="patch"|"time-machine"|"auto")`, `patch_loop` for
  existing asyncio loops); pytest plugin options `--timefault-patch` and
  `--timefault-patch-backend`; `time.monotonic`/`monotonic_ns`/`time_ns` and
  `asyncio.BaseEventLoop.time` are now patched.
- Node.js `node:timers/promises` interception (`timefault-node/register` ESM
  loader hook, `timefault-node/timers/promises`, requires Node.js >= 22.15)
  covering `setTimeout`, `setInterval`, `setImmediate`, `scheduler.wait` and
  `scheduler.yield`.
- Rust SDK `tokio_bridge::TokioBridge` behind the `tokio` feature, driving
  `tokio::time` sleep/timeout/interval from the virtual clock on a paused
  runtime.
- Java adapter `com.timefault.VirtualClock` (`java.time.Clock` subclass,
  virtual timers, `fromEnvironment`, 9 tests).
- Go adapter `github.com/zandermode/timefault/adapters/go/timefault` (`Clock`,
  virtual timers, `FromEnvironment`, 11 tests).
- .NET adapter `TimeFault.VirtualTimeProvider : TimeProvider` with virtual
  `ITimer` and `TimeProvider`-aware async timers (11 tests).
- `timefault-distributed` crate: `ClusterSim` with per-node wall/monotonic
  clocks, skew vs true time, jump/NTP sync/drift/rate/freeze actions and node
  snapshots.
- Scenario DSL cluster support: top-level `cluster.nodes`, step-level
  `cluster` actions and assertions `node_wall`, `node_skew_at_most`,
  `node_skew_at_least`, `cluster_max_skew_at_most`; two new built-in
  scenarios `clock-skew-cluster` and `ntp-resync-after-jump` (22 total).
- Cluster state in the run record (`cluster.nodes`), Markdown and HTML
  reports, and the result JSON schema.
- Static dashboard export: `timefault dashboard [--output <file>] [--limit N]`
  writes one self-contained HTML file from recorded runs.
- JSON schemas updated for cluster config/actions/assertions, `cluster` event
  kind and cluster report; all scenario YAML files validate against the
  scenario schema.

### Changed

- Adapter descriptors: Python, Node.js, Java, Go and .NET are now
  `implemented` with full capability matrices and honest limitation notes;
  Rust remains `partial` (dependency injection, optional `tokio` bridge).
- `timefault-runner` accepts `cluster` in scenarios and passes cluster state
  to assertion evaluation; integration test now checks unsupported
  capabilities through a real missing capability (Java + scheduler).
- Benchmarks report the dynamic built-in scenario count (23).
- CI adds Java, Go and .NET adapter jobs, Tokio feature tests, dashboard
  export and full JSON-Schema validation of scenario files.

## [0.1.0] - 2026-12-29

### Added

- Rust workspace: `timefault-core`, `timefault-clock`, `timefault-timezone`,
  `timefault-scenario`, `timefault-scheduler`, `timefault-runtime`,
  `timefault-runner`, `timefault-report`, `timefault-replay`, `timefault-sdk`,
  `timefault-cli`, and a benchmark binary.
- `VirtualClock` with independent wall and monotonic domains, rollback, jump,
  set, freeze, rate, drift, tick, NTP offset/sync delay simulation and audit
  history.
- IANA timezone engine via `chrono-tz`: unique/ambiguous/nonexistent local
  resolution, offsets, calendar helpers (leap years, ISO week, quarter and
  month ends).
- Scenario DSL 1.0 with strict parsing (`deny_unknown_fields`), semantic
  validation with JSON-pointer paths, duration parser, 5-field cron evaluator
  with DST gap/fold policy.
- 20 built-in scenarios embedded in the CLI.
- `TimerQueue` (O(log n)) and deterministic `SchedulerSim` with retry,
  timeout, expiry and duplicate detection.
- Runner with capability checks, event log, SHA-256 event digest, supervised
  command execution (timeout, environment isolation, output capture).
- Reports: JSON, Markdown, JUnit XML, self-contained HTML; file-based run
  store under `.timefault/`.
- Deterministic replay with event windowing (`--step`, `--from`, `--to`).
- CLI: `init`, `scenarios list/show`, `validate`, `run`, `report`, `replay`,
  `adapters list/inspect`, `capabilities`, `runs`.
- Python adapter `timefault-python` and pytest plugin `pytest-timefault`
  (15 tests).
- Node.js adapter `timefault-node` (14 tests).
- Rust SDK `timefault-sdk`.
- Demos A–E (Python leap-year bug, Node DST scheduler, token expiry/rollback,
  2038 boundary, deterministic replay).
- JSON Schemas for scenario, result, event and capability documents.
- Documentation set (English and Simplified Chinese) and GitHub Actions CI.

[Unreleased]: https://github.com/zandermode/timefault/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/zandermode/timefault/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/zandermode/timefault/releases/tag/v0.1.0
