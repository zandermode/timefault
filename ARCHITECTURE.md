# Architecture

TimeFault is a Rust workspace plus a monorepo of language adapters. The engine
is deterministic by construction: every time computation uses integer
nanoseconds and every scenario executes on a virtual clock, never the host
clock.

## Crates

| Crate | Responsibility |
| --- | --- |
| `timefault-core` | Error codes (`TF-Exxxx`), exit-code mapping, `Capability` enum, `CapabilityMatrix` |
| `timefault-clock` | `Clock` trait, `VirtualClock` (wall + monotonic + rate/drift + audit log), read-only `SystemClock` |
| `timefault-timezone` | IANA resolution (`Unique` / `Ambiguous` / `Nonexistent`), offsets, calendar helpers (leap years, ISO week, month/quarter ends) |
| `timefault-scenario` | Scenario model, strict YAML/JSON parser, semantic validator, duration parser, 5-field cron evaluator, embedded built-in library |
| `timefault-scheduler` | `TimerQueue` (O(log n) ordered maps, explicit wall/monotonic domain), `VClock` handle, `SchedulerSim` (cron/interval/delay, retry, timeout, expiry, dedup) |
| `timefault-runtime` | Adapter descriptors + honest capability matrices, executable detection, supervised command runner (timeout, env isolation, output capture) |
| `timefault-runner` | Scenario execution, event log, assertion evaluation, run record (`RunRecord`) |
| `timefault-report` | `.timefault/` run store + JSON / Markdown / JUnit XML / HTML renderers |
| `timefault-replay` | Deterministic replay: re-execute scenario, compare event-stream digest, event window |
| `timefault-sdk` | Rust adapter SDK: `VClock`, `VirtualRuntime`, re-exports |
| `timefault-cli` | `timefault` binary (clap) |
| `benchmarks` | Micro-benchmark binary (not published) |

## Time model

```
                 advance_wall(d) / tick(real)
                 ┌───────────────────────────┐
                 ▼                            ▼
           Wall clock                    Monotonic clock
     (can rewind / jump / set)      (never decreases)
                 ▲                            ▲
                 │ rewind / jump / set        │ advance_monotonic
                 └── wall-only actions        └── monotonic-only actions
```

- `advance_wall(d)` models real elapsed time: both domains advance by `d`.
- `rewind_wall`, `set_wall`, `jump_wall` move wall time only. Monotonic time is
  untouched and cannot be made to go backwards (the API rejects negative
  monotonic advances).
- `freeze` stops `tick` from moving either domain; explicit actions still work.
- `set_rate(r)` and `set_drift_ppm(p)` scale `tick(real)` by `r + p/1e6`.
- Every mutation is recorded in an audit log (`ClockEvent`) with both domains
  before/after; reports include the full history.

## Scenario execution

1. Parse and validate the scenario (`load_scenario`).
2. Resolve adapter: explicit `--adapter`, else inferred from the test command,
   else `engine`. Required capabilities (`runtime_requirements`) are checked
   against the adapter matrix. Missing capabilities → `unsupported` run record,
   exit code 3, no test command executed.
3. Create `VirtualClock` at `environment.start` with optional
   `monotonic_start`, and `SchedulerSim` if a scheduler block is enabled.
4. For each step (document order):
   - advance virtual time by `after` (`advance_wall`), notify scheduler;
   - apply `wall_clock` / `monotonic_clock` actions, notify scheduler;
   - evaluate assertions against the current snapshot, clock history and
     scheduler simulation;
   - record an event for every advance, action and assertion.
5. If a user command was given, write the protocol JSON and run the command
   with `TIMEFAULT_*` environment variables, a hard timeout, stdin closed, and
   ambient `TIMEFAULT_*` variables removed.
6. Compute the SHA-256 digest of the canonical event stream and produce a
   `RunRecord`; store it under `.timefault/runs/<run_id>.json` with the
   scenario source next to it for replay.

## Scheduler simulation

`SchedulerSim` is event-driven and deterministic:

- Cron expressions are evaluated in the job's IANA timezone. Nonexistent local
  times (DST gaps) are skipped; ambiguous times (folds) fire once on the
  earliest occurrence.
- Interval and delay jobs are anchored to the monotonic timeline.
- A high-water cursor for cron and a monotonic ordering of pending events mean
  a wall-clock rollback never re-executes an already handled slot; duplicate
  detection is also enforced explicitly by slot key.
- Retries, timeouts, expiry and injected failures (`fail_first`) are evaluated
  per attempt and recorded for the report.

## Adapters

Process-level adapters receive the scenario's final virtual state through
environment variables and an optional protocol JSON file. They are ordinary
packages (`adapters/python/timefault-python`, `adapters/python/pytest-timefault`,
`adapters/node`) with their own test suites. The engine never imports or
executes adapter code implicitly.

## Determinism and replay

Same scenario + same adapter + same seed produces an identical event stream.
`timefault replay` re-executes the stored scenario on a fresh clock and compares
the digest. Replay covers time events, assertions and scheduler simulation — it
does **not** capture network, filesystem or randomness of a test process.
