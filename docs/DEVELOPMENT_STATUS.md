# Development Status

Updated: 2026-12-29 — v0.1.0 foundation plus the follow-up milestone
(SQLite store, transparent patching, async timers, Java/Go/.NET adapters,
distributed simulation, static dashboard). See [CHANGELOG.md](../CHANGELOG.md)
for the full list.

## Completed

| Area | Status | Evidence |
| --- | --- | --- |
| Rust workspace (11 library crates + CLI + benchmarks) | done | `cargo test --workspace` |
| VirtualClock: wall/monotonic separation, rollback, freeze, rate, drift, tick, audit log | done | `crates/timefault-clock` unit tests |
| IANA timezone engine: offsets, DST gap/fold (`Unique`/`Ambiguous`/`Nonexistent`), calendar helpers | done | `crates/timefault-timezone` tests |
| Scenario DSL 1.0: strict YAML/JSON parsing, semantic validation with JSON-pointer paths, durations, 5-field cron with DST policy, cluster blocks | done | `crates/timefault-scenario` tests |
| 22 built-in scenarios (calendar, timezone, clock, scheduler, security, system, distributed) | done | all pass engine-only; determinism verified |
| TimerQueue O(log n) + deterministic SchedulerSim (cron/interval/delay, retry, timeout, expiry, dedup) | done | `crates/timefault-scheduler` tests |
| Runtime adapter registry with honest capability matrices; supervised command runner (timeout, env isolation) | done | `crates/timefault-runtime` tests |
| Runner, assertions, event log, SHA-256 event digest | done | `crates/timefault-runner` tests |
| Distributed cluster simulation (`timefault-distributed`): per-node wall/monotonic clocks, skew vs true time, jump / NTP sync / drift / rate / freeze, cluster assertions and report | done | `crates/timefault-distributed` tests, `clock-skew-cluster`, `ntp-resync-after-jump` |
| Reports: JSON, Markdown (incl. cluster table), JUnit XML, self-contained HTML | done | `crates/timefault-report` |
| Run store: SQLite by default (`rusqlite` bundled, `.timefault/timefault.db`), JSON-file fallback with `--no-default-features` | done | `store_sqlite.rs`, `store_files.rs`, CLI tests |
| Static dashboard export (`timefault dashboard --output <file>`) — single self-contained HTML file, no network, no npm build | done | `render_dashboard`, CLI test |
| Deterministic replay with `--step` / `--from` / `--to` windowing and scope note | done | `crates/timefault-replay`, CLI tests |
| CLI: init, scenarios list/show, validate, run, report, replay, runs, dashboard, adapters list/inspect, capabilities | done | `crates/timefault-cli` tests |
| Python adapter `timefault-python` + pytest plugin `pytest-timefault`: explicit `Clock`, pure-Python transparent patching (`install()`, `--timefault-patch`), asyncio loop patching (`patch_loop`), optional `time-machine` backend | done | 22 pytest tests |
| Node.js adapter `timefault-node`: `Date`/`performance`/`hrtime`/global timers plus `node:timers/promises` via `--import timefault-node/register` (Node >= 22.15) | done | 20 `node --test` tests |
| Rust SDK (`VClock`, `VirtualRuntime`, `TimerQueue`) + `tokio_bridge::TokioBridge` behind feature `tokio` | done | `cargo test -p timefault-sdk --features tokio` |
| Java adapter `com.timefault.VirtualClock` (extends `java.time.Clock`, virtual timers, protocol env) | done | 9 tests, `adapters/java/run-tests.sh` |
| Go adapter `github.com/zandermode/timefault/adapters/go/timefault` (`Clock`, virtual timers, protocol env) | done | 11 tests, `go test ./...` |
| .NET adapter `TimeFault.VirtualTimeProvider` (`TimeProvider` + virtual `ITimer`, async timers) | done | 11 tests, `dotnet run --project TimeFault.Clock.Tests` |
| Demos A–E | done | see `docs/DEMOS.md` |
| Benchmarks (release numbers in `docs/PERFORMANCE.md`) | done | `benchmarks/` |
| JSON Schemas: scenario, result, event, capability (all 22 scenario YAML files validate against the scenario schema) | done | `schemas/` |
| Docs: README (EN/ZH), ARCHITECTURE, SCENARIO_SPEC, ADAPTER_DEVELOPMENT, COMPATIBILITY, SCENARIOS, DEMOS, PERFORMANCE, SECURITY, CONTRIBUTING, CODE_OF_CONDUCT, CHANGELOG, ROADMAP | done | this repository |
| CI: GitHub Actions (Rust fmt/clippy/test on Linux/Windows/macOS, Python, Node, Java, Go, .NET, demos, schema validation) | done | `.github/workflows/ci.yml` |
| Composite GitHub Action | done | `action.yml` |

## Known limitations (honest list)

1. **Python patching scope**: patching is process-local and not thread-isolated.
   Names bound before patching (`from datetime import datetime`) keep the
   original class; `time.timezone`, `time.localtime()`/`gmtime()` without
   arguments and C extensions calling the OS clock directly still read the host
   clock. `asyncio` support patches `BaseEventLoop.time`; existing loops need
   `patch_loop(clock, loop)`, and timers only fire when the virtual clock
   advances and the loop runs again.
2. **Node.js scope**: `node:timers/promises` interception requires Node.js >=
   22.15 and the `--import timefault-node/register` loader hook; without it the
   builtin module is untouched. Worker threads, native addons and `Date()`
   called without `new` are not intercepted.
3. **Rust adapter**: dependency injection only (`VClock`, `TimerQueue`);
   `std::time` / `chrono::Utc::now` are not intercepted globally.
   `tokio::time` works through `TokioBridge` behind the `tokio` feature and
   requires a paused Tokio runtime plus Tokio's `test-util` feature.
4. **Java / Go / .NET adapters**: dependency injection only. `Instant.now()`,
   `time.Now()` and `DateTime.UtcNow` read the host clock. Java has no JUnit 5
   extension yet (tests use a dependency-free runner); Java/Go do not
   intercept `CompletableFuture.delayed` / `ScheduledExecutorService` or
   `time.After` / `time.NewTimer` / `time.NewTicker` (use the adapter's own
   timer methods). .NET async timers work only through `TimeProvider`-aware
   APIs (`Task.Delay(TimeSpan, TimeProvider)`, `PeriodicTimer` with a
   provider); `Task.Delay(int)` still uses the system timer.
5. **Replay scope**: replay deterministically reproduces the time-event stream
   and scheduler simulation; it does not record or replay network, filesystem,
   or test-process randomness.
6. **Distributed simulation scope**: `ClusterSim` is an in-engine model. Nodes
   are simulated clocks inside one process; no network partition, message
   delay or consensus protocol is modelled, and adapters are not driven
   per-node.
7. **Dashboard scope**: `timefault dashboard` exports a static, self-contained
   HTML file from recorded runs. It has no live server, no run diffing and no
   editing; a richer interactive dashboard remains a later milestone.
8. **`clock.system` mode**: accepted in schema for diagnostics only; steps are
   always executed on the virtual clock and the host clock is never mutated.
9. **SQLite store**: `rusqlite` is bundled, so building the default feature set
   requires a C compiler (MSVC Build Tools on Windows, `cc`/`gcc` on Unix).
   `cargo build --no-default-features` falls back to the JSON-file store with
   no C dependency.
10. **Scheduler frameworks**: scheduler simulation is an in-engine model; no
    adapter for third-party scheduler frameworks (Celery, Quartz, node-cron,
    Hangfire, ...) ships yet.

## Next steps

- Optional Python scheduler framework adapter (Celery beat) and Node cron
  adapter with honest capability entries.
- JUnit 5 extension for the Java adapter; `time.After`/`time.NewTimer`
  interception evaluation for Go.
- `timefault compare <run-a> <run-b>` for timeline diffs.
- Live/interactive dashboard and published binary releases.
- Scenario parameterization (variables, matrix expansion) without code
  execution.
