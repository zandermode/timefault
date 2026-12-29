# Adapter Development Guide

An adapter connects a language runtime to TimeFault. Adapters must be honest:
declare what is controlled, what is only observed, and what is impossible.

## 1. Descriptor and capability matrix

Adapters are described in `crates/timefault-runtime/src/lib.rs`
(`all_adapters()`). Each descriptor has:

- `id`, `language`, `package`, `version`
- `status`: `implemented`, `partial` or `planned`
- `executable`: optional executable used for detection on `PATH`
- `matrix`: one entry per `Capability` with `supported: bool` and a `note`
  describing the real API used or the known gap
- `limitations`: explicit list shown by `timefault adapters inspect <id>`

Rules:

- A capability is supported only if there is code and a test for it.
- Partial support must say exactly what is and is not covered (for example
  "global `setTimeout` yes, `node:timers/promises` no").
- A `planned` adapter must not claim any capability; runs through it return
  `unsupported` with exit code 3.

## 2. Runner protocol

When the user runs:

```bash
timefault run --scenario <scenario> -- <program> [args...]
```

the runner:

1. resolves the adapter (explicit `--adapter`, else inferred from the program
   name: `python`/`pytest` → python, `node`/`npm`/`npx`/`jest`/`vitest` → node);
2. verifies `scenario.runtime_requirements` against the adapter matrix;
3. executes the scenario engine, writing a protocol file
   `.timefault/protocol/<run_id>.json`;
4. spawns the command with stdin closed, a hard timeout, inherited `TIMEFAULT_*`
   variables removed, and these variables injected:

| Variable | Meaning |
| --- | --- |
| `TIMEFAULT_RUN_ID` | Run identifier |
| `TIMEFAULT_SCENARIO_ID` | Scenario id |
| `TIMEFAULT_TIMEZONE` | Scenario IANA timezone |
| `TIMEFAULT_START_WALL_TIME` | Scenario start instant (RFC 3339) |
| `TIMEFAULT_WALL_TIME` | Final virtual wall time after all steps (RFC 3339) |
| `TIMEFAULT_MONOTONIC_NS` | Final virtual monotonic clock (nanoseconds) |
| `TIMEFAULT_SEED` | Scenario seed |
| `TIMEFAULT_ADAPTER` | Adapter id |
| `TIMEFAULT_PROTOCOL_FILE` | Path to protocol JSON (events, final state) |
| `TIMEFAULT_CHILD` | Always `1` |

The protocol file contains `schema_version`, `run_id`, `scenario_id`,
`timezone`, `seed`, `adapter`, `final_wall`, `final_wall_unix_nanos`,
`final_monotonic_nanos` and the full `events` array.

## 3. Adapter package contract

Ship adapter packages under `adapters/<language>/` with:

- a package manifest (`pyproject.toml`, `package.json`, `pom.xml`, ...);
- an explicit virtual clock API that separates wall and monotonic domains;
- a rollback operation that never moves monotonic time backwards;
- rate/drift support with integer-nanosecond or BigInt arithmetic;
- tests covering: freeze, advance, rollback, monotonic non-decreasing,
  drift/rate, timers, DST gap/fold, 2038 helpers, environment protocol.

Reference implementations:

- `adapters/python/timefault-python` — `Clock` with `advance`, `rewind_wall`,
  `set_wall`, `jump_wall`, `advance_monotonic`, `freeze`, `set_rate`,
  `set_drift_ppm`, `tick`, `sleep`, `fits_int32`. `install(clock, backend=...)`
  returns a `PatchHandle` (or context manager) using the pure-Python patcher by
  default (`time.time`/`time_ns`/`monotonic`/`monotonic_ns`/`sleep`,
  `datetime.datetime.now/utcnow/today`, `datetime.date.today`,
  `asyncio.BaseEventLoop.time`); `backend="time-machine"` is optional and
  returns `None` when that package is absent. `patch_loop(clock, loop)` patches
  an already running asyncio loop.
- `adapters/python/pytest-timefault` — fixtures `timefault_clock` / `tf_clock`,
  options `--timefault-now`, `--timefault-tz`, `--timefault-patch` (pure-Python
  patching) and `--timefault-patch-backend {patch,time-machine,auto}`.
- `adapters/node` — `VirtualClock`, `installVirtualClock()` patching `Date`,
  `performance.now`, `process.hrtime`, global timers; timers fire at exact due
  instants in `(due, insertion)` order. `node --import timefault-node/register`
  redirects `node:timers/promises` to the virtual clock (Node >= 22.15).
- `adapters/java` — `com.timefault.VirtualClock extends java.time.Clock` with
  virtual `scheduleAfter`/`scheduleEvery` timers and `fromEnvironment`;
  `VirtualScheduledExecutorService` implements `ScheduledExecutorService` on
  the virtual clock; `com.timefault.junit5.TimeFaultExtension` with
  `@TimeFaultClock` injects `VirtualClock` / `java.time.Clock` into JUnit 5
  tests (`run-tests.sh` fetches the JUnit Platform Console Standalone jar).
- `adapters/go` — package `github.com/zandermode/timefault/adapters/go/timefault`:
  `Clock` with `Now`/`NowIn`/`ScheduleAfter`/`ScheduleEvery`, stdlib-style
  `Since`/`Until`/`After`/`NewTimer`/`AfterFunc`/`NewTicker` and
  `FromEnvironment`; callbacks run with the clock lock released.
- `adapters/dotnet` — `TimeFault.Clock` (`net8.0`): `TimeFault.VirtualTimeProvider
  : TimeProvider` with virtual `ITimer` (`Change`/`Dispose`/`DisposeAsync`) and
  `TimeProvider`-aware async timers.

The Rust SDK additionally ships `timefault_sdk::tokio_bridge::TokioBridge`
behind the `tokio` feature: construct it with `new_paused(clock)` (or
`new(clock)` on an already paused runtime), then `advance(by).await`,
`sync().await`, `rewind_wall`, `jump_wall`, `freeze`, `unfreeze`.

## 4. Implementing a new language adapter

1. Add the descriptor to `all_adapters()` with `status: Planned` and empty
   support initially.
2. Implement the clock using the language's dependency-injection idiom where
   possible:
   - Java: `java.time.Clock` subclass (see `adapters/java`).
   - Go: `Clock` interface (`Now`, `Since`, `After`, `NewTimer`, `NewTicker`)
     plus a `testing` helper (see `adapters/go`).
   - .NET: `TimeProvider` / `FakeTimeProvider` integration (see
     `adapters/dotnet`).
3. Add tests mirroring the Python/Node suites.
4. Flip `status` to `Partial`/`Implemented` and mark each capability with its
   real note. Never claim process-wide interception without tests proving it.
5. Update `docs/COMPATIBILITY.md`, `README.md` and the capability table.

## 5. Testing locally

```bash
cargo test --workspace
cargo test -p timefault-sdk --features tokio

PYTHONPATH="adapters/python/timefault-python:adapters/python/pytest-timefault" \
  python -m pytest adapters/python/tests -p pytest_timefault -q

(cd adapters/node && npm test)

(cd adapters/java && bash run-tests.sh)
(cd adapters/go && go test ./...)
(cd adapters/dotnet && dotnet run --project TimeFault.Clock.Tests -v q)
```
