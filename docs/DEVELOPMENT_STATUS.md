# Development Status

Updated: 2026-12-29 — v0.2.0: v0.1.0 foundation plus the follow-up milestones
(SQLite store, transparent patching, async timers, Java/Go/.NET adapters,
distributed simulation, static dashboard, network partitions and messages,
run comparison, local dashboard server, deeper adapter coverage). See
[CHANGELOG.md](../CHANGELOG.md) for the full list.

## Completed

| Area | Status | Evidence |
| --- | --- | --- |
| Rust workspace (11 library crates + CLI + benchmarks) | done | `cargo test --workspace` |
| VirtualClock: wall/monotonic separation, rollback, freeze, rate, drift, tick, audit log | done | `crates/timefault-clock` unit tests |
| IANA timezone engine: offsets, DST gap/fold (`Unique`/`Ambiguous`/`Nonexistent`), calendar helpers | done | `crates/timefault-timezone` tests |
| Scenario DSL 1.0: strict YAML/JSON parsing, semantic validation with JSON-pointer paths, durations, 5-field cron with DST policy, cluster blocks (incl. partition/heal/send) | done | `crates/timefault-scenario` tests |
| 23 built-in scenarios (calendar, timezone, clock, scheduler, security, system, distributed) | done | all pass engine-only; determinism verified |
| TimerQueue O(log n) + deterministic SchedulerSim (cron/interval/delay, retry, timeout, expiry, dedup) | done | `crates/timefault-scheduler` tests |
| Runtime adapter registry with honest capability matrices; supervised command runner (timeout, env isolation) | done | `crates/timefault-runtime` tests |
| Runner, assertions, event log, SHA-256 event digest | done | `crates/timefault-runner` tests |
| Distributed cluster simulation (`timefault-distributed`): per-node wall/monotonic clocks, skew vs true time, jump / NTP sync / drift / rate / freeze, network `partition` / `heal`, messages via `send` (delay, delivery, drop on partition), cluster and message assertions, report | done | `crates/timefault-distributed` tests, `clock-skew-cluster`, `ntp-resync-after-jump`, `partition-message-loss` |
| Reports: JSON, Markdown (incl. cluster nodes, partitions and messages), JUnit XML, self-contained HTML | done | `crates/timefault-report` |
| Run store: SQLite by default (`rusqlite` bundled, `.timefault/timefault.db`), JSON-file fallback with `--no-default-features` | done | `store_sqlite.rs`, `store_files.rs`, CLI tests |
| Dashboard: static export (`timefault dashboard --output <file>`) and local read-only HTTP server (`--serve [--host] [--port]`; `/`, `/api/runs`, `/api/runs/<id>`, `/healthz`; regenerated per request) | done | `render_dashboard`, CLI integration test |
| Deterministic replay with `--step` / `--from` / `--to` windowing and scope note | done | `crates/timefault-replay`, CLI tests |
| Run comparison `timefault compare <a> <b> [--json]` (run ids, `latest` or result JSON files): scenario, status, event digest and event diff, assertion diff, clock history, cluster skew/messages/partitions | done | `crates/timefault-replay/src/compare.rs`, CLI integration test |
| CLI: init, scenarios list/show, validate, run, report, replay, compare, runs, dashboard (export/serve), adapters list/inspect, capabilities | done | `crates/timefault-cli` tests |
| Python adapter `timefault-python` + pytest plugin `pytest-timefault`: explicit `Clock`, pure-Python transparent patching (`install()`, `--timefault-patch`) incl. `time.localtime`/`gmtime`/`ctime`/`asctime`/`strftime` (no-argument forms) and `clock_gettime`/`clock_gettime_ns`, thread-local `use_clock(clock)`, asyncio loop patching (`patch_loop`), optional `time-machine` backend | done | 25 pytest tests |
| Node.js adapter `timefault-node`: `Date` (incl. `Date()` without `new` via Proxy)/`performance`/`hrtime`/global timers plus `node:timers/promises` via `--import timefault-node/register` (Node >= 22.15) | done | 21 `node --test` tests |
| Rust SDK (`VClock`, `VirtualRuntime`, `TimerQueue`) + `tokio_bridge::TokioBridge` behind feature `tokio` | done | `cargo test -p timefault-sdk --features tokio` |
| Java adapter `com.timefault.VirtualClock` (extends `java.time.Clock`, virtual timers, protocol env), `VirtualScheduledExecutorService` (`ScheduledExecutorService` on the virtual clock: immediate, one-shot, fixed-rate, fixed-delay), JUnit 5 extension `com.timefault.junit5.TimeFaultExtension` + `@TimeFaultClock` | done | 26 tests (9 clock + 11 executor + 6 JUnit 5), `adapters/java/run-tests.sh` |
| Go adapter `github.com/zandermode/timefault/adapters/go/timefault` (`Clock`, virtual timers, stdlib-style `Since`/`Until`/`After`/`NewTimer`/`AfterFunc`/`NewTicker`, protocol env) | done | 16 tests, `go test ./...` |
| .NET adapter `TimeFault.VirtualTimeProvider` (`TimeProvider` + virtual `ITimer`, `Task.Delay(TimeSpan, TimeProvider)`, `PeriodicTimer`, `Task.WaitAsync(TimeSpan, TimeProvider)`) | done | 13 tests, `dotnet run --project TimeFault.Clock.Tests` |
| Demos A–E | done | see `docs/DEMOS.md` |
| Benchmarks (release numbers in `docs/PERFORMANCE.md`) | done | `benchmarks/` |
| JSON Schemas: scenario, result, event, capability (all 23 scenario YAML files validate against the scenario schema) | done | `schemas/` |
| Docs: README (EN/ZH), ARCHITECTURE, SCENARIO_SPEC, ADAPTER_DEVELOPMENT, COMPATIBILITY, SCENARIOS, DEMOS, PERFORMANCE, SECURITY, CONTRIBUTING, CODE_OF_CONDUCT, CHANGELOG, ROADMAP | done | this repository |
| CI: GitHub Actions (Rust fmt/clippy/test on Linux/Windows/macOS, Python, Node, Java, Go, .NET, demos, schema validation) | done | `.github/workflows/ci.yml` |
| Composite GitHub Action | done | `action.yml` |

## Known limitations (honest list)

1. **Python patching scope**: patching is process-local; each thread sees the
   default clock unless it enters `use_clock(clock)` (thread-local override).
   Names bound before patching (`from datetime import datetime`) keep the
   original class; C extensions calling the OS clock directly are not
   affected; `time.mktime`, `time.process_time`, `time.perf_counter` and
   `time.thread_time` are not patched. `asyncio` support patches
   `BaseEventLoop.time`; existing loops need `patch_loop(clock, loop)`, and
   timers only fire when the virtual clock advances and the loop runs again.
2. **Node.js scope**: `node:timers/promises` interception requires Node.js >=
   22.15 and the `--import timefault-node/register` loader hook; without it the
   builtin module is untouched. Worker threads and native addons are not
   intercepted. `Date()` without `new` is supported through a Proxy wrapper.
3. **Rust adapter**: dependency injection only (`VClock`, `TimerQueue`);
   `std::time` / `chrono::Utc::now` are not intercepted globally.
   `tokio::time` works through `TokioBridge` behind the `tokio` feature and
   requires a paused Tokio runtime plus Tokio's `test-util` feature.
4. **Java / Go / .NET adapters**: dependency injection only. `Instant.now()`,
   `System.currentTimeMillis()`, `Thread.sleep`, `time.Now()`, `time.Sleep` and
   `DateTime.UtcNow` read the host clock. Java provides
   `VirtualScheduledExecutorService` and a JUnit 5 extension, but
   `CompletableFuture.delayed` and `Executors.newScheduledThreadPool` are not
   intercepted. Go provides `Clock.After`/`NewTimer`/`AfterFunc`/`NewTicker`
   but the standard library `time.After`/`time.NewTimer`/`time.NewTicker` are
   not intercepted globally. .NET async timers work only through
   `TimeProvider`-aware APIs (`Task.Delay(TimeSpan, TimeProvider)`,
   `PeriodicTimer`, `Task.WaitAsync(TimeSpan, TimeProvider)`); `Task.Delay(int)`
   still uses the system timer.
5. **Replay scope**: replay deterministically reproduces the time-event stream
   and scheduler simulation; it does not record or replay network, filesystem,
   or test-process randomness.
6. **Distributed simulation scope**: `ClusterSim` is an in-engine model. Nodes
   are simulated clocks inside one process; the network model is minimal
   (`partition`, `heal`, `send` with delivery delay and drop-on-partition).
   There is no packet reordering, retransmission, congestion or consensus
   protocol, and adapters are not driven per node.
7. **Dashboard scope**: `timefault dashboard --output <file>` writes a static
   self-contained HTML file; `timefault dashboard --serve` is a read-only,
   single-machine, single-request-at-a-time HTTP server without
   authentication, editing or multi-user support.
8. **`clock.system` mode**: accepted in schema for diagnostics only; steps are
   always executed on the virtual clock and the host clock is never mutated.
9. **SQLite store**: `rusqlite` is bundled, so building the default feature set
   requires a C compiler (MSVC Build Tools on Windows, `cc`/`gcc` on Unix).
   `cargo build --no-default-features` falls back to the JSON-file store with
   no C dependency.
10. **Scheduler frameworks**: scheduler simulation is an in-engine model; no
    adapter for third-party scheduler frameworks (Celery, Quartz, node-cron,
    Hangfire, ...) ships yet.
11. **Compare scope**: `timefault compare` diffs recorded data only; it does
    not re-execute runs or merge timelines of different scenarios.

## Next steps

- Optional Python scheduler framework adapter (Celery beat) and Node cron
  adapter (e.g. node-cron) with honest capability entries.
- Per-node adapter execution and a consensus / retransmission model for the
  distributed simulation.
- Full application-level replay capture (network, filesystem, randomness).
- Richer interactive dashboard and published binary releases.
- Scenario parameterization (variables, matrix expansion) without code
  execution.
