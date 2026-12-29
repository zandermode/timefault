# Compatibility and Known Limitations

This document records what TimeFault supports on each platform and runtime,
and what it explicitly does not do.

## Host platforms

| Platform | Status | Notes |
| --- | --- | --- |
| Windows 10/11 (x64) | tested | Primary development host for v0.1.0 |
| Linux (x64) | CI | GitHub Actions `ubuntu-latest` |
| macOS (x64 / arm64) | CI | GitHub Actions `macos-latest` |

The engine is pure Rust (no C toolchain required). Paths, process spawning and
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
  bundled with Node. On minimal containers install `tzdata` for Python.
- Timezone rules are historical data, not fixed offsets: scenarios use real
  DST transitions for 2027+ dates.

## Language adapters

### Python (`timefault-python`, `pytest-timefault`)

| Area | Supported | Notes |
| --- | --- | --- |
| Virtual wall clock | yes | explicit `Clock` API |
| Wall rollback | yes | `rewind_wall`, `set_wall`, negative `jump_wall` |
| Virtual monotonic clock | yes | `Clock.monotonic()` |
| Sleep / timers | partial | `Clock.sleep()`; stdlib `time.sleep` only via optional `time-machine` |
| Transparent patching | optional | requires third-party `time-machine`; `install()` returns `None` without it |
| asyncio timers | no | not intercepted |
| Timezones | yes | stdlib `zoneinfo` |
| Rate / drift | yes | `set_rate`, `set_drift_ppm`, `tick` |
| 2038 helpers | yes | `fits_int32`, `overflows_int32` |

### Node.js (`timefault-node`)

| Area | Supported | Notes |
| --- | --- | --- |
| `Date` / `Date.now` | yes | patched class; `Date()` without `new` is not supported |
| `performance.now` | yes | monotonic domain |
| `process.hrtime` / `.bigint` | yes | monotonic domain |
| `setTimeout` / `setInterval` / `setImmediate` | yes | virtual timers, exact due instants, `(due, insertion)` ordering |
| `node:timers/promises` | no | not intercepted |
| Worker threads / native addons | no | not intercepted |
| Timezones | yes | `Intl.DateTimeFormat` |
| Rate / drift | yes | `setRate`, `setDriftPpm`, `tick` |

### Rust (`timefault-sdk`)

| Area | Supported | Notes |
| --- | --- | --- |
| Wall + monotonic clock | yes | `VClock` dependency injection |
| Timers | yes | `TimerQueue`, explicit wall or monotonic domain |
| `std::time` / `chrono::Utc::now` interception | no | not possible safely; use injection |
| `tokio::time` | no | planned |
| Scheduler simulation | yes | `SchedulerSim` |

### Java / Go / .NET

Descriptors only (`planned`). Selecting these adapters returns `unsupported`
with exit code 3 and lists the missing capabilities. Planned APIs: Java
`java.time.Clock` injection + JUnit 5 extension; Go `Clock` interface; .NET
`TimeProvider` / `FakeTimeProvider`.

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
