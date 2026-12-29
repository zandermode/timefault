# Roadmap

## v0.1.0 — Foundation (released)

- Deterministic virtual clock engine (wall/monotonic separation, rollback,
  freeze, rate, drift, NTP offset).
- IANA timezone and calendar engine with DST gap/fold handling.
- Scenario DSL 1.0, validator, 20 built-in scenarios (22 after the unreleased
  follow-up milestone).
- Timer queue and deterministic scheduler simulation.
- Python + Node.js adapters, pytest plugin, Rust SDK.
- Reports (JSON/Markdown/JUnit/HTML), run store, deterministic replay.
- CLI, demos, benchmarks, schemas, docs, CI.

## Delivered after v0.1.0 (unreleased)

- Java (`java.time.Clock`), Go (`Clock`) and .NET (`TimeProvider`) adapters
  with virtual timers and protocol env support.
- Python pure-Python transparent patching + asyncio loop patching.
- Node.js `node:timers/promises` interception via an ESM loader hook.
- `tokio::time` paused-clock bridge behind the `tokio` feature in the Rust SDK.
- Distributed multi-node clock simulation and built-in `distributed`
  scenarios (`clock-skew-cluster`, `ntp-resync-after-jump`).
- SQLite-backed run store behind the existing `RunStore` abstraction.
- Static dashboard export (`timefault dashboard`).

## v0.2 — Adapter depth

- JUnit 5 extension for the Java adapter; Maven/Gradle example project.
- Optional Python scheduler framework adapter (Celery beat) and Node cron
  adapter with honest capability entries.
- Evaluate Go `time.After` / `time.NewTimer` interception.
- Python `time.localtime()`/`gmtime()` patching where feasible.

## v0.3 — Deeper simulation

- Scenario parameterization (variables, matrix expansion) without code
  execution.
- Cluster network partitions, message delays and per-node adapter execution.
- Property-based scenario generation for calendar edge cases.

## v0.4 — Developer experience

- Live/interactive dashboard to browse runs, timelines and diffs from the
  store.
- `timefault compare <run-a> <run-b>` for timeline diffs.
- Published binary releases for Linux, macOS, Windows.
- Editor schema support (`yaml-language-server` annotations).

## Later

- Additional timezone rule sources (custom tzdata versions).
- Property-based scenario generation for calendar edge cases.
- Plugin interface for third-party adapters.
