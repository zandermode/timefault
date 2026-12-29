# Compatibility and Known Limitations

This document records what TimeFault supports on each platform and runtime,
and what it explicitly does not do.

## Host platforms

| Platform | Status | Notes |
| --- | --- | --- |
| Windows 10/11 (x64) | tested | Primary development host; MSVC Build Tools needed for the bundled SQLite |
| Linux (x64) | CI | GitHub Actions `ubuntu-latest` |
| macOS (x64) | CI | GitHub Actions `macos-15-intel` |

The Rust engine is pure Rust; the default `sqlite` feature bundles SQLite via
`rusqlite`, which needs a C compiler. `cargo build --no-default-features`
builds the JSON-file store with no C toolchain. Paths, process spawning and
signal/kill behaviour are covered by CI on all three platforms.

## Host clock safety

- TimeFault never modifies the operating system clock, NTP settings, timezone
  or locale. All clock faults are process-level virtual simulations.
- `SystemClock` is read-only and returns `TF-E2001` for any mutation.
- No administrator/root privileges are requested.

## Timezone data

- The Rust engine uses `chrono-tz` (embedded IANA tz database). Reports record
  the source string in `environment.tzdata_source`.
- Python adapter uses the host's `zoneinfo` database; Node.js uses ICU data
  bundled with Node; Java uses the JDK tzdb; Go uses `time.LoadLocation`
  (system tzdata); .NET uses `TimeZoneInfo` (system tzdata). On minimal
  containers install `tzdata` for Python/Go.
- Timezone rules are historical data, not fixed offsets: scenarios use real
  DST transitions for 2027+ dates.

## Language adapters

### Python (`timefault-python`, `pytest-timefault`)

| Area | Supported | Notes |
| --- | --- | --- |
| Virtual wall clock | yes | explicit `Clock` API |
| Wall rollback | yes | `rewind_wall`, `set_wall`, negative `jump_wall` |
| Virtual monotonic clock | yes | `Clock.monotonic()` |
| Sleep / timers | yes | `Clock.sleep()`; `time.sleep` patched by `install()` / `--timefault-patch` |
| Transparent patching | yes | pure-Python default (`install(clock, backend="patch")`): `time.time`/`time_ns`/`monotonic`/`monotonic_ns`/`sleep`, `datetime.datetime.now/utcnow/today`, `datetime.date.today`; optional `backend="time-machine"` |
| asyncio timers | yes | `asyncio.BaseEventLoop.time` patched; `patch_loop(clock, loop)` for loops created before patching |
| Timezones | yes | stdlib `zoneinfo` |
| Rate / drift | yes | `set_rate`, `set_drift_ppm`, `tick` |
| 2038 helpers | yes | `fits_int32`, `overflows_int32` |

Limitations: patching is process-local and not thread-isolated; names bound
before patching (`from datetime import datetime`) keep the original class;
`time.timezone`, `time.localtime()`/`gmtime()` without arguments and C
extensions calling the OS clock directly are not intercepted. Timers fire when
the virtual clock advances and the event loop runs again.

### Node.js (`timefault-node`)

| Area | Supported | Notes |
| --- | --- | --- |
| `Date` / `Date.now` | yes | patched class; `Date()` without `new` is not supported |
| `performance.now` | yes | monotonic domain |
| `process.hrtime` / `.bigint` | yes | monotonic domain |
| `setTimeout` / `setInterval` / `setImmediate` | yes | virtual timers, exact due instants, `(due, insertion)` ordering |
| `node:timers/promises` | yes (Node >= 22.15) | `node --import timefault-node/register` redirects the builtin module to the virtual clock |
| Worker threads / native addons | no | not intercepted |
| Timezones | yes | `Intl.DateTimeFormat` |
| Rate / drift | yes | `setRate`, `setDriftPpm`, `tick` |

### Rust (`timefault-sdk`)

| Area | Supported | Notes |
| --- | --- | --- |
| Wall + monotonic clock | yes | `VClock` dependency injection |
| Timers | yes | `TimerQueue`, explicit wall or monotonic domain |
| `std::time` / `chrono::Utc::now` interception | no | not possible safely; use injection |
| `tokio::time` | yes (feature `tokio`) | `tokio_bridge::TokioBridge` drives `sleep`/`timeout`/`interval` from the virtual clock on a paused Tokio runtime; requires Tokio `test-util` |
| Scheduler simulation | yes | `SchedulerSim` |

### Java (`com.timefault.VirtualClock`)

| Area | Supported | Notes |
| --- | --- | --- |
| Virtual wall clock | yes | extends `java.time.Clock` (`instant`, `millis`, `withZone`) |
| Wall rollback | yes | `rewindWall`, `setWall`, negative `jumpWall` |
| Virtual monotonic clock | yes | `monotonicNanos()` never decreases |
| Timers | yes | `scheduleAfter` / `scheduleEvery` on the monotonic domain |
| Async timers | no | `CompletableFuture.delayed`, `ScheduledExecutorService` not intercepted |
| Timezones / calendar | yes | `java.time` with JDK tzdb |
| Rate / drift / 2038 helpers | yes | `setRate`, `setDriftPpm`, `tick`, `fitsInt32`, `overflowsInt32` |
| Protocol env | yes | `fromEnvironment` reads `TIMEFAULT_*` |

Limitations: dependency injection only (`Instant.now()`,
`System.currentTimeMillis()` read the host clock). No JUnit 5 extension yet.

### Go (`github.com/zandermode/timefault/adapters/go/timefault`)

| Area | Supported | Notes |
| --- | --- | --- |
| Virtual wall clock | yes | `Now`, `NowIn`, `Time` dependency injection |
| Wall rollback | yes | `RewindWall`, `SetWall`, negative `JumpWall` |
| Virtual monotonic clock | yes | `Monotonic()` never decreases |
| Timers | yes | `ScheduleAfter` / `ScheduleEvery`; callbacks may call clock methods |
| Async timers | no | `time.After`, `time.NewTimer`, `time.NewTicker` not intercepted |
| Timezones / calendar | yes | `time.LoadLocation` and the `time` package |
| Rate / drift / 2038 helpers | yes | `SetRate`, `SetDriftPpm`, `Tick`, `FitsInt32`, `OverflowsInt32` |
| Protocol env | yes | `FromEnvironment` reads `TIMEFAULT_*` |

Limitations: dependency injection only (`time.Now()` reads the host clock).

### .NET (`TimeFault.VirtualTimeProvider`)

| Area | Supported | Notes |
| --- | --- | --- |
| Virtual wall clock | yes | `TimeProvider` override (`GetUtcNow`, `LocalTimeZone`) |
| Wall rollback | yes | `RewindWall`, `SetWall`, `JumpWall` |
| Virtual monotonic clock | yes | `GetTimestamp()` at 10 MHz (100 ns resolution) |
| Timers | yes | virtual `ITimer` with `Change` / `Dispose` / `DisposeAsync` |
| Async timers | yes | `Task.Delay(TimeSpan, TimeProvider)`, `PeriodicTimer` and other `TimeProvider`-aware APIs |
| Timezones / calendar | yes | `TimeZoneInfo`, `DateTimeOffset` |
| Rate / drift / 2038 helpers | yes | `SetRate`, `SetDriftPpm`, `Tick`, `FitsInt32`, `OverflowsInt32` |
| Protocol env | yes | `FromEnvironment` reads `TIMEFAULT_*` |

Limitations: dependency injection only (`DateTime.UtcNow` /
`DateTimeOffset.UtcNow` read the host clock); async APIs without a
`TimeProvider` parameter (for example `Task.Delay(int)`) still use the system
timer.

## Scenario engine limitations

- Replay reproduces time events, assertions and scheduler simulation. It does
  not capture network, filesystem or randomness of a test process.
- Scheduler simulation is an in-engine model (cron/interval/delay, retries,
  timeout, expiry, dedup). It does not drive third-party scheduler frameworks.
- Cron DST policy: nonexistent local times are skipped (next valid day);
  ambiguous local times fire once at the earliest occurrence.
- `clock.system` mode is accepted in the scenario schema for diagnostics, but
  the runner always executes steps on the virtual clock; system clock is never
  mutated.
- Cluster simulation is an in-engine model: nodes are virtual clocks inside
  one process. Network partitions, message delays and consensus protocols are
  not modelled, and adapters are not driven per node.
- The static dashboard export (`timefault dashboard`) reads recorded runs only;
  it has no live server or run-diff view.
