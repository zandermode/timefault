# TimeFault

**Temporal Chaos Testing Infrastructure**

> **Break Time Before Time Breaks Your Software.**

[![CI](https://github.com/zandermode/timefault/actions/workflows/ci.yml/badge.svg)](https://github.com/zandermode/timefault/actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

English | [简体中文](README.zh-CN.md)

TimeFault is a cross-language temporal fault-injection and time-simulation
infrastructure for testing software on the dates and clocks that break it:
leap days, month ends, DST gaps and folds, clock rollbacks, drift, NTP skew,
token expiry, scheduler retries, the 2038 boundary and more.

One scenario definition → many language runtimes → one report standard.

```
timefault init
timefault scenarios list
timefault validate scenarios/calendar/leap-year.yaml
timefault run --scenario scenarios/calendar/leap-year.yaml -- pytest tests/
timefault report latest --format html
timefault dashboard --output dashboard.html
timefault replay latest
```

## What TimeFault is — and is not

TimeFault is **not** a magic fake clock that transparently rewrites every
language, process and OS clock. No such thing exists safely. TimeFault is
explicit about the layers it controls:

| Layer | What it means |
| --- | --- |
| Wall clock | Civil time seen by the program: freeze, advance, rewind, jump, set |
| Monotonic clock | Non-decreasing counter; **never** moves backwards, even when wall time does |
| Timers | Fired at exact virtual due instants, explicitly bound to wall or monotonic domain |
| Timezone | Real IANA rules (gaps, folds, offsets) via `chrono-tz` / `zoneinfo` / `Intl` |
| Scheduler | Deterministic simulation of cron / interval / delay jobs, retries, timeout, expiry, dedup |
| Clock rate & drift | Acceleration, slowdown, persistent ppm drift, NTP-style offsets |
| Cluster | Multi-node simulation: per-node skew, drift, jumps and NTP resynchronisation |

Guarantees:

- The host operating system clock and NTP configuration are **never modified**.
- No administrator privileges are required.
- Scripts named inside scenario files are **never executed**; only the command
  you pass explicitly after `--` runs.
- Unsupported capabilities are reported as `unsupported` with a non-zero exit
  code — never silently skipped or faked as success.

## Quick start

### Build from source

Prerequisites: Rust 1.80+ (stable) and a C compiler for the bundled SQLite
(MSVC Build Tools on Windows; `cargo build --no-default-features` builds the
JSON-file store without one). Language adapters: Python 3.9+, Node.js 18+
(Node.js 22.15+ for `node:timers/promises` interception), JDK 17+,
Go 1.21+, .NET 8 SDK.

```bash
git clone https://github.com/zandermode/timefault.git
cd timefault
cargo build --release -p timefault-cli
./target/release/timefault --version
```

### First run

```bash
timefault init                      # writes scenarios/ and timefault.yaml
timefault scenarios list
timefault run --scenario scenarios/timezone/dst-spring-forward.yaml
timefault report latest --format html --output report.html
timefault dashboard --output dashboard.html
```

Engine-only runs (`timefault run --scenario ...`) evaluate every assertion in
Rust on a deterministic virtual clock. To inject virtual time into your own
test process, append `-- <command>`:

```bash
# Python (with the adapter on PYTHONPATH); add --timefault-patch to transparently
# patch time.time / time.sleep / datetime.now / asyncio loop time
export PYTHONPATH="$PWD/adapters/python/timefault-python:$PWD/adapters/python/pytest-timefault"
timefault run --scenario scenarios/security/token-expiration.yaml -- \
  python -m pytest tests/ -p pytest_timefault

# Node.js; add --import timefault-node/register (Node >= 22.15) to also intercept
# node:timers/promises
timefault run --scenario scenarios/timezone/dst-spring-forward.yaml -- \
  node --test examples/node/dst_scheduler/scheduler.test.js
```

Inside the test process, the runner exposes `TIMEFAULT_WALL_TIME`,
`TIMEFAULT_START_WALL_TIME`, `TIMEFAULT_TIMEZONE`, `TIMEFAULT_MONOTONIC_NS`,
`TIMEFAULT_SEED`, `TIMEFAULT_SCENARIO_ID` and `TIMEFAULT_PROTOCOL_FILE`.

## Feature tour

### CLI

```text
timefault init [--dir .] [--force]
timefault scenarios list [--category <c>] [--json]
timefault scenarios show <id>
timefault validate <file>... [--json]
timefault run --scenario <file|id> [--timeout 60s] [--adapter <id>] [--json] [--no-store] -- <cmd...>
timefault report [latest|<run-id>] [--format json|markdown|junit|html] [--output <file>]
timefault replay <run-id|latest> [--step N] [--from A --to B] [--json]
timefault runs [--limit 20]
timefault dashboard [--output timefault-dashboard.html] [--limit 50] [--json]
timefault dashboard --serve [--host 127.0.0.1] [--port 7878] [--limit 50]
timefault compare <run-a> <run-b> [--json]
timefault adapters list | inspect <id> [--json]
timefault capabilities [--adapter <id>] [--json]
```

Exit codes: `0` passed, `1` tests/assertions failed (`compare`: runs differ),
`2` usage/validation error, `3` unsupported capability, `4` timeout,
`5` process/I/O/replay-mismatch/internal.

### Scenario example

```yaml
schema_version: "1.0"
scenario:
  id: dst-spring-forward
  name: DST Spring Forward
  category: timezone
  runtime_requirements: [wall_clock, timezone_database, calendar]
environment:
  timezone: America/New_York
  start: "2027-03-14T01:55:00-05:00"
clock:
  wall_clock: virtual
  monotonic_clock: virtual
steps:
  - id: before-transition
    assertions:
      - type: timezone_offset
        expected: "-05:00"
  - id: after-transition
    after: "5m"
    wall_clock: { action: advance, duration: "10m" }
    assertions:
      - type: timezone_offset
        expected: "-04:00"
      - type: local_time
        expected: "2027-03-14T03:10:00"
      - type: local_resolution
        local: "2027-03-14T02:30:00"
        expected: nonexistent
```

Full grammar: [docs/SCENARIO_SPEC.md](docs/SCENARIO_SPEC.md) and
[`schemas/scenario.schema.json`](schemas/scenario.schema.json).

## Architecture

```text
                    ┌─────────────────────────────────────────────┐
                    │                timefault CLI                │
                    │ init · validate · run · report · replay     │
                    └──────────────┬──────────────────────────────┘
                                   │
        ┌──────────────┬───────────┼───────────┬────────────────┐
        ▼              ▼                       ▼                ▼
┌──────────────┐ ┌──────────────┐   ┌──────────────────┐ ┌──────────────┐
│ scenario     │ │ runner       │──▶│ report           │ │ replay       │
│ model/parse/ │ │ execute +    │   │ JSON · Markdown  │ │ digest +     │
│ validate/cron│ │ assertions   │   │ JUnit · HTML     │ │ event window │
└──────────────┘ └──────┬───────┘   └──────────────────┘ └──────────────┘
                        │
        ┌───────────────┼──────────────────┬──────────────────┐
        ▼               ▼                  ▼                  ▼
┌──────────────┐ ┌──────────────┐   ┌──────────────┐  ┌──────────────┐
│ clock        │ │ timezone     │   │ scheduler    │  │ runtime      │
│ VirtualClock │ │ IANA tzdata  │   │ TimerQueue + │  │ adapters +   │
│ wall + mono  │ │ calendar     │   │ SchedulerSim │  │ process ctl  │
└──────────────┘ └──────────────┘   └──────────────┘  └──────┬───────┘
                                                             │ env + TIMEFAULT_*
                          ┌──────────────────────────────────┼──────────────────┐
                          ▼                                  ▼                  ▼
                  ┌───────────────┐                ┌───────────────┐   ┌───────────────┐
                  │ Python adapter│                │ Node adapter  │   │ Rust SDK      │
                  │ timefault_    │                │ timefault-node│   │ VClock +      │
                  │ python+pytest │                │ Date/timers   │   │ TimerQueue    │
                  └───────────────┘                └───────────────┘   └───────────────┘
```

See [ARCHITECTURE.md](ARCHITECTURE.md) for crate-by-crate responsibilities.

## Supported languages and capability matrix

`yes` = implemented and tested in this repository; `—` = not supported (and
reported as unsupported when required).

| Capability | engine | Python | Node.js | Rust SDK | Java | Go | .NET |
| --- | --- | --- | --- | --- | --- | --- | --- |
| wall_clock | yes | yes | yes | yes | yes | yes | yes |
| wall_clock_rollback | yes | yes | yes | yes | yes | yes | yes |
| monotonic_clock | yes | yes | yes | yes | yes | yes | yes |
| timer | yes | yes | yes | yes | yes | yes | yes |
| async_timer | yes (sim) | yes (asyncio) | yes (Node 22.15+) | yes (`tokio` feature) | — | — | yes |
| timezone_database | yes | yes | yes | yes | yes | yes | yes |
| calendar | yes | yes | yes | yes | yes | yes | yes |
| scheduler | yes | — | — | yes | — | — | — |
| clock_rate | yes | yes | yes | yes | yes | yes | yes |
| timestamp_bounds | yes | yes | yes | yes | yes | yes | yes |
| deterministic_replay | yes | yes | yes | yes | yes | yes | yes |

Honest notes:

- **Python** — `timefault_python.Clock` is an explicit virtual clock (dependency
  injection). `install()` / `--timefault-patch` transparently patches
  `time.time`/`time_ns`/`monotonic`/`monotonic_ns`/`sleep`,
  `time.localtime`/`gmtime`/`ctime`/`asctime`/`strftime` (no-argument forms),
  `time.clock_gettime`/`clock_gettime_ns`, `datetime.datetime.now/utcnow/today`,
  `datetime.date.today` and `asyncio.BaseEventLoop.time` in pure Python;
  `time-machine` is an optional backend. Patching is process-local: each thread
  sees the default clock unless it enters `use_clock(clock)` (thread-local
  clock override). Names bound before patching, C extensions calling the OS
  clock and `time.mktime`/`process_time`/`perf_counter`/`thread_time` are not
  intercepted. Existing asyncio loops need `patch_loop(clock, loop)`.
- **Node.js** — `installVirtualClock()` patches global `Date` (including
  `Date()` called without `new` via a Proxy), `performance.now`,
  `process.hrtime`, `setTimeout`, `setInterval`, `setImmediate`.
  `node --import timefault-node/register` additionally redirects
  `node:timers/promises` to the virtual clock (requires Node.js >= 22.15).
  Native addons and worker threads are not intercepted.
- **Rust** — dependency injection (`timefault_sdk::VClock`, `TimerQueue`);
  `std::time` / `chrono::Utc::now` are not intercepted. `tokio::time` works
  through `tokio_bridge::TokioBridge` behind the `tokio` feature on a paused
  Tokio runtime (requires Tokio `test-util`).
- **Java** — `com.timefault.VirtualClock extends java.time.Clock` with virtual
  timers, `VirtualScheduledExecutorService` (a `ScheduledExecutorService` on
  the virtual clock: immediate, one-shot, fixed-rate, fixed-delay) and
  `fromEnvironment`. JUnit 5 tests use `com.timefault.junit5.TimeFaultExtension`
  with `@TimeFaultClock` (injects `VirtualClock` / `java.time.Clock`). Dependency
  injection only: `Instant.now()`, `System.currentTimeMillis()`,
  `Thread.sleep` and `CompletableFuture.delayed` are not intercepted.
- **Go** — `Clock` with `Now`/`NowIn`/`ScheduleAfter`/`ScheduleEvery` plus
  stdlib-style `Since`/`Until`/`After`/`NewTimer`/`AfterFunc`/`NewTicker` on
  the virtual clock, and `FromEnvironment`. Dependency injection only:
  `time.Now()`, `time.Sleep` and the standard library `time.After` /
  `time.NewTimer` / `time.NewTicker` are not intercepted globally.
- **.NET** — `TimeFault.VirtualTimeProvider : TimeProvider` with a virtual
  `ITimer`; `TimeProvider`-aware async APIs (`Task.Delay(TimeSpan, TimeProvider)`,
  `PeriodicTimer`, `Task.WaitAsync(TimeSpan, TimeProvider)`) run on the virtual
  clock. Dependency injection only; `Task.Delay(int)` and `DateTime.UtcNow`
  still use the system clock.

Run `timefault capabilities` or `timefault adapters inspect python` for the
machine-readable matrix ([`schemas/capability.schema.json`](schemas/capability.schema.json)).

## Built-in scenarios (23)

| Category | Scenarios |
| --- | --- |
| calendar | `leap-year`, `non-leap-year`, `february-29`, `month-end`, `year-end`, `quarter-end` |
| timezone | `dst-spring-forward`, `dst-fall-back`, `ambiguous-local-time`, `nonexistent-local-time`, `cross-timezone-date`, `timezone-offset-change` |
| clock | `clock-freeze`, `clock-forward`, `clock-backward`, `clock-drift`, `clock-skew` |
| scheduler | `scheduler-retry` |
| security | `token-expiration` |
| system | `unix-2038-boundary` |
| distributed | `clock-skew-cluster`, `ntp-resync-after-jump`, `partition-message-loss` |

Every scenario has YAML under [`scenarios/`](scenarios/), schema validation,
engine assertions and automated tests (see `crates/timefault-runner/tests/`).
Details: [docs/SCENARIOS.md](docs/SCENARIOS.md).

## Reports

`timefault report latest --format <fmt>` renders from the same run record:

- **JSON** — machine-readable result protocol ([`schemas/result.schema.json`](schemas/result.schema.json))
- **Markdown** — human-readable summary
- **JUnit XML** — one testcase per step, failures carry expected/actual and reproduce command
- **HTML** — self-contained dark-theme report (overview, steps, assertions, scheduler attempts, cluster nodes and messages, event timeline)

Runs are stored in `.timefault/timefault.db` (SQLite, bundled `rusqlite`)
together with the scenario source so `timefault replay <run-id>` can
re-execute and compare the event-stream digest. Building with
`--no-default-features` uses one JSON file per run under `.timefault/runs/`
instead.

### Dashboard (static export or local server)

`timefault dashboard --output dashboard.html` exports a single self-contained
HTML file (inline CSS/JS, embedded run JSON, no network requests, no npm
build) listing recent runs with overview cards, steps and assertions, event
timeline, clock history, scheduler attempts, cluster node state, messages and
command output.

`timefault dashboard --serve [--port 7878]` starts a small HTTP server on
`127.0.0.1` (standard library only) that regenerates the HTML dashboard from
the run store on every request: `/` (HTML), `/api/runs` (run summaries as
JSON), `/api/runs/<id>` (full run record) and `/healthz`. Pass `--port 0` to
pick a free port; the URL is printed on startup. It is read-only and
single-machine: no authentication, no editing, no multi-user support.

### Comparing runs

`timefault compare <run-a> <run-b>` compares two recorded runs (run ids,
`latest`, or exported result JSON files): scenario, status, event-stream digest
and element-wise event diff, assertion diff, clock history and final cluster
state (node skew, message counts, partitions). `--json` emits the full diff
structure. Exit code `0` = identical, `1` = differences found.

## Demos

Five runnable demos live in [`examples/`](examples/) and are documented in
[docs/DEMOS.md](docs/DEMOS.md):

- **A** — Python leap-year billing bug detected by the `leap-year` scenario
- **B** — Node.js daily scheduler across the DST spring-forward gap
- **C** — token expiry and clock rollback (naive vs monotonic-safe)
- **D** — 2038 boundary and 32-bit timestamp overflow
- **E** — repeated runs produce identical event digests; deterministic replay

## Development

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run --release -p timefault-benchmarks

cargo test -p timefault-sdk --features tokio

PYTHONPATH="adapters/python/timefault-python:adapters/python/pytest-timefault" \
  python -m pytest adapters/python/tests -p pytest_timefault -q

(cd adapters/node && npm test)
(cd adapters/java && bash run-tests.sh)
(cd adapters/go && go test ./...)
(cd adapters/dotnet && dotnet run --project TimeFault.Clock.Tests -v q)
```

See [CONTRIBUTING.md](CONTRIBUTING.md), [docs/ADAPTER_DEVELOPMENT.md](docs/ADAPTER_DEVELOPMENT.md)
and [docs/DEVELOPMENT_STATUS.md](docs/DEVELOPMENT_STATUS.md) for current status and gaps.

## Documentation

- [ARCHITECTURE.md](ARCHITECTURE.md)
- [docs/SCENARIO_SPEC.md](docs/SCENARIO_SPEC.md)
- [docs/ADAPTER_DEVELOPMENT.md](docs/ADAPTER_DEVELOPMENT.md)
- [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md)
- [docs/SCENARIOS.md](docs/SCENARIOS.md)
- [docs/DEMOS.md](docs/DEMOS.md)
- [docs/PERFORMANCE.md](docs/PERFORMANCE.md)
- [docs/DEVELOPMENT_STATUS.md](docs/DEVELOPMENT_STATUS.md)
- [ROADMAP.md](ROADMAP.md) · [CHANGELOG.md](CHANGELOG.md) · [SECURITY.md](SECURITY.md)

## Contributing

Contributions are welcome — new scenarios, adapters, assertions and reports.
Read [CONTRIBUTING.md](CONTRIBUTING.md) and [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md)
first. Never claim a capability your adapter does not actually implement.

## License

Apache-2.0 © TimeFault Contributors. See [LICENSE](LICENSE).

**Make Time a Testable Dimension.**
