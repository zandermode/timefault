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

## v0.2.0 — Adapter depth and deeper simulation (released 2026-12-29)

- Java (`java.time.Clock`), Go (`Clock`) and .NET (`TimeProvider`) adapters
  with virtual timers and protocol env support.
- Java `VirtualScheduledExecutorService` and JUnit 5 extension
  (`TimeFaultExtension` + `@TimeFaultClock`).
- Python pure-Python transparent patching + asyncio loop patching;
  `time.localtime`/`gmtime`/`ctime`/`asctime`/`strftime` and
  `clock_gettime` patching; thread-local `use_clock(clock)`.
- Node.js `node:timers/promises` interception via an ESM loader hook and
  `Date()` without `new` via a Proxy.
- `tokio::time` paused-clock bridge behind the `tokio` feature in the Rust SDK.
- Go stdlib-style `Since`/`Until`/`After`/`NewTimer`/`AfterFunc`/`NewTicker`.
- Distributed multi-node clock simulation and built-in `distributed`
  scenarios (`clock-skew-cluster`, `ntp-resync-after-jump`,
  `partition-message-loss`); network partitions, message delays and drops.
- SQLite-backed run store behind the existing `RunStore` abstraction.
- Static dashboard export (`timefault dashboard`) and local dashboard server
  (`timefault dashboard --serve`).
- `timefault compare <run-a> <run-b>` for run diffs.

## Next

- Optional Python scheduler framework adapter (Celery beat) and Node cron
  adapter (e.g. node-cron) with honest capability entries.
- Scenario parameterization (variables, matrix expansion) without code
  execution.
- Per-node adapter execution for the distributed simulation and a consensus /
  retransmission model.
- Full application-level replay capture (network, filesystem, randomness).
- Richer interactive dashboard (editing, multi-user, history) and published
  binary releases for Linux, macOS, Windows.
- Editor schema support (`yaml-language-server` annotations).

## Later

- Additional timezone rule sources (custom tzdata versions).
- Property-based scenario generation for calendar edge cases.
- Plugin interface for third-party adapters.
