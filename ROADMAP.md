# Roadmap

## v0.1.0 — Foundation (current)

- Deterministic virtual clock engine (wall/monotonic separation, rollback,
  freeze, rate, drift, NTP offset).
- IANA timezone and calendar engine with DST gap/fold handling.
- Scenario DSL 1.0, validator, 20 built-in scenarios.
- Timer queue and deterministic scheduler simulation.
- Python + Node.js adapters, pytest plugin, Rust SDK.
- Reports (JSON/Markdown/JUnit/HTML), run store, deterministic replay.
- CLI, demos, benchmarks, schemas, docs, CI.

## v0.2 — Adapter breadth

- Java adapter: `java.time.Clock` injection, JUnit 5 extension, Maven/Gradle
  example project.
- Go adapter: `Clock` interface package with timers/tickers.
- .NET adapter: `TimeProvider` / `FakeTimeProvider` integration.
- Python: asyncio timer support where feasible; clearer diagnostics when
  `time-machine` is missing.
- Node.js: evaluate `node:timers/promises` interception with honest tests.

## v0.3 — Deeper simulation

- `tokio::time` paused-clock integration behind a feature flag in the Rust SDK.
- Distributed multi-node clock simulation (skew between nodes, partition and
  drift scenarios) and built-in `distributed` scenarios.
- SQLite-backed run store behind the existing `RunStore` abstraction.
- Scenario parameterization (variables, matrix expansion) without code
  execution.

## v0.4 — Developer experience

- Minimal dashboard (Vite + React + TypeScript) to browse runs, timelines and
  diffs from `.timefault/`.
- `timefault compare <run-a> <run-b>` for timeline diffs.
- Published binary releases for Linux, macOS, Windows.
- Editor schema support (`yaml-language-server` annotations).

## Later

- Additional timezone rule sources (custom tzdata versions).
- Property-based scenario generation for calendar edge cases.
- Plugin interface for third-party adapters.
