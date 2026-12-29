# Development Status

Updated: 2026-12-29 — v0.1.0 (initial public foundation)

## Completed

| Area | Status | Evidence |
| --- | --- | --- |
| Rust workspace (10 library crates + CLI + benchmarks) | done | `cargo test --workspace` |
| VirtualClock: wall/monotonic separation, rollback, freeze, rate, drift, tick, audit log | done | `crates/timefault-clock` unit tests |
| IANA timezone engine: offsets, DST gap/fold (`Unique`/`Ambiguous`/`Nonexistent`), calendar helpers | done | `crates/timefault-timezone` tests |
| Scenario DSL 1.0: strict YAML/JSON parsing, semantic validation with JSON-pointer paths, durations, 5-field cron with DST policy | done | `crates/timefault-scenario` tests |
| 20 built-in scenarios (calendar, timezone, clock, scheduler, security, system) | done | all pass engine-only; determinism verified |
| TimerQueue O(log n) + deterministic SchedulerSim (cron/interval/delay, retry, timeout, expiry, dedup) | done | `crates/timefault-scheduler` tests |
| Runtime adapter registry with honest capability matrices; supervised command runner (timeout, env isolation) | done | `crates/timefault-runtime` tests |
| Runner, assertions, event log, SHA-256 event digest | done | `crates/timefault-runner` tests |
| Reports: JSON, Markdown, JUnit XML, self-contained HTML; `.timefault/` run store | done | `crates/timefault-report` |
| Deterministic replay with `--step` / `--from` / `--to` windowing and scope note | done | `crates/timefault-replay`, CLI tests |
| CLI: init, scenarios list/show, validate, run, report, replay, adapters list/inspect, capabilities, runs | done | `crates/timefault-cli` tests |
| Python adapter `timefault-python` + pytest plugin `pytest-timefault` | done | 15 pytest tests |
| Node.js adapter `timefault-node` (ESM, no deps) | done | 14 `node --test` tests |
| Rust SDK (`VClock`, `VirtualRuntime`, `TimerQueue`) | done | `crates/timefault-sdk` tests |
| Demos A–E | done | see `docs/DEMOS.md` |
| Benchmarks (release numbers in `docs/PERFORMANCE.md`) | done | `benchmarks/` |
| JSON Schemas: scenario, result, event, capability | done | `schemas/` |
| Docs: README (EN/ZH), ARCHITECTURE, SCENARIO_SPEC, ADAPTER_DEVELOPMENT, COMPATIBILITY, SCENARIOS, DEMOS, PERFORMANCE, SECURITY, CONTRIBUTING, CODE_OF_CONDUCT, CHANGELOG, ROADMAP | done | this repository |
| CI: GitHub Actions (Rust fmt/clippy/test on Linux/Windows/macOS, Python, Node, demos, schema check) | done | `.github/workflows/ci.yml` |
| Composite GitHub Action | done | `action.yml` |

## Not implemented / known gaps (honest list)

1. **Storage**: runs are stored as JSON files under `.timefault/runs/`, not in
   SQLite. The original design allowed SQLite; it was deferred because the
   build environment has no C compiler and pure-Rust alternatives were not
   justified for v0.1.0. `RunStore` is the single abstraction to swap.
2. **Java, Go, .NET adapters**: descriptors exist with status `planned` and no
   capabilities. Running with `--adapter java|go|dotnet` returns `unsupported`
   (exit 3). Planned integration points: `java.time.Clock` + JUnit 5,
   Go `Clock` interface, .NET `TimeProvider`.
3. **Rust adapter**: `timefault-sdk` provides dependency injection only. Global
   interception of `std::time`/`chrono` is intentionally not attempted;
   `tokio::time` integration is not implemented.
4. **Python transparent patching**: requires the optional third-party
   `time-machine` package. Without it, `Clock.install()` returns `None`; asyncio
   timers and `time.sleep` are not intercepted by the base adapter.
5. **Node.js**: `node:timers/promises`, worker threads, native addons, and
   `Date()` called without `new` are not intercepted.
6. **Replay scope**: replay deterministically reproduces the time-event stream
   and scheduler simulation; it does not record or replay network, filesystem,
   or test-process randomness.
7. **Dashboard (Phase 11)**: not implemented. Reports are generated as
   self-contained HTML/Markdown/JSON/JUnit by the CLI. A React/Vite dashboard
   is planned for a later milestone.
8. **Distributed time simulation (category `distributed`)**: the category is
   accepted by the schema, but no multi-node clock simulation and no built-in
   distributed scenarios ship in v0.1.0.
9. **`clock.system` mode**: accepted in schema for diagnostics only; steps are
   always executed on the virtual clock and the host clock is never mutated.
10. **JSON Schema validation in tests**: schemas are checked as valid JSON in
    CI; full JSON-Schema instance validation of scenarios is performed by the
    Rust validator, not by a JSON-Schema engine.

## Next steps

- Java adapter (JUnit 5 extension), Go adapter (`Clock` interface), .NET
  adapter (`TimeProvider`).
- `tokio::time` paused-clock integration behind a feature flag.
- SQLite-backed run store behind the existing `RunStore` API.
- Distributed multi-node clock scenario model.
- Minimal dashboard (Vite + React + TypeScript) reading `.timefault/runs/`.
