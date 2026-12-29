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
| `timefault-scenario` | Scenario model, strict YAML/JSON parser, semantic validator (incl. cluster blocks), duration parser, 5-field cron evaluator, embedded built-in library |
| `timefault-scheduler` | `TimerQueue` (O(log n) ordered maps, explicit wall/monotonic domain), `VClock` handle, `SchedulerSim` (cron/interval/delay, retry, timeout, expiry, dedup) |
| `timefault-distributed` | `ClusterSim`: per-node virtual wall/monotonic clocks, true-time reference, skew computation, cluster actions (jump, NTP sync, drift, rate, freeze, partition, heal, send), node snapshots, message records |
| `timefault-runtime` | Adapter descriptors + honest capability matrices, executable detection, supervised command runner (timeout, env isolation, output capture) |
| `timefault-runner` | Scenario execution, event log, assertion evaluation, run record (`RunRecord`) |
| `timefault-report` | Run store (SQLite via bundled `rusqlite` by default; JSON files with `--no-default-features`) + JSON / Markdown / JUnit XML / HTML renderers + static dashboard export |
| `timefault-replay` | Deterministic replay: re-execute scenario, compare event-stream digest, event window; `compare_records` diff of two recorded runs |
| `timefault-sdk` | Rust adapter SDK: `VClock`, `VirtualRuntime`, re-exports; optional `tokio_bridge::TokioBridge` behind feature `tokio` |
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
   `monotonic_start`, `SchedulerSim` if a scheduler block is enabled, and
   `ClusterSim` if a `cluster` block is defined (each node owns its own
   `VirtualClock`; true time is the cluster reference).
4. For each step (document order):
   - advance virtual time by `after` (`advance_wall`), notify scheduler and
     advance every cluster node by the same real elapsed time;
   - apply `wall_clock` / `monotonic_clock` / `cluster` actions, notify
     scheduler;
   - evaluate assertions against the current snapshot, clock history,
     scheduler simulation and cluster state;
   - record an event for every advance, action and assertion.
5. If a user command was given, write the protocol JSON and run the command
   with `TIMEFAULT_*` environment variables, a hard timeout, stdin closed, and
   ambient `TIMEFAULT_*` variables removed.
6. Compute the SHA-256 digest of the canonical event stream and produce a
   `RunRecord` (including the final `cluster` node snapshot when present);
   store it in `.timefault/timefault.db` (SQLite tables `runs`,
   `scenario_sources`, `meta`) together with the scenario source for replay.
   With `--no-default-features` the same API stores one JSON file per run
   under `.timefault/runs/`.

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

## Cluster simulation

`ClusterSim` models a small cluster deterministically in-process:

- true time starts at `environment.start` and advances with every `after`;
- each node has an independent `VirtualClock` with an initial signed wall
  offset, a rate multiplier and persistent ppm drift; advancing real time
  ticks each node's clock by the scaled amount (frozen nodes stay still);
- `jump` moves one node's wall clock only; `ntp_sync` (per node or all nodes)
  steps wall time to true time and leaves monotonic clocks untouched;
- skew is `node wall - true time`; the final node snapshot is stored in the
  run record and rendered in Markdown, HTML and the dashboard;
- `partition` assigns every node to a group (messages between groups are
  blocked), `heal` restores full connectivity, and `send` records a message
  with a sender wall timestamp, a due true time and a status: `pending` until
  an `after` advance reaches its due time, then `delivered` if the endpoints
  are connected or `dropped` if they are partitioned. Messages are stored in
  `cluster.messages` and final groups in `cluster.partitions`.

The simulation is an engine model only: no sockets, real packets or consensus
protocol are involved, and the host clock is never touched.

## Adapters

Process-level adapters receive the scenario's final virtual state through
environment variables and an optional protocol JSON file. They are ordinary
packages with their own test suites:

- `adapters/python/timefault-python` + `adapters/python/pytest-timefault`
  (explicit clock, pure-Python patching, asyncio loop patching, optional
  `time-machine` backend);
- `adapters/node` (`Date`/`performance`/`hrtime`/global timers and
  `node:timers/promises` via `--import timefault-node/register`);
- `adapters/java` (`com.timefault.VirtualClock extends java.time.Clock`);
- `adapters/go` (`github.com/zandermode/timefault/adapters/go/timefault`);
- `adapters/dotnet` (`TimeFault.VirtualTimeProvider : TimeProvider`);
- `crates/timefault-sdk` (`VClock`, `TimerQueue`, `TokioBridge`).

The engine never imports or executes adapter code implicitly.

## Dashboard

`timefault dashboard --output <file>` loads the most recent runs from the
store and writes one self-contained HTML file (inline CSS/JS, run records
embedded as JSON, no network requests). It shows run list, overview, steps and
assertions, event timeline, clock history, scheduler attempts, cluster state
(nodes, partitions, messages) and command output.

`timefault dashboard --serve [--host 127.0.0.1] [--port 7878]` runs a
standard-library `TcpListener` loop that renders the same page from the store
on every request: `/` (HTML), `/api/runs` (summaries), `/api/runs/<id>` (full
record), `/healthz`. Responses are `Cache-Control: no-store`; the server is
read-only and handles one request at a time.

## Comparing runs

`timefault compare <a> <b>` (`timefault_replay::compare_records`) diffs two
recorded runs without re-executing them: scenario and status, event-stream
digest plus element-wise event differences, assertion differences keyed by
step id and index, clock history, and cluster state (node skew deltas, message
counts, partitions). `--json` emits the `RunComparison` structure.

## Determinism and replay

Same scenario + same adapter + same seed produces an identical event stream.
`timefault replay` re-executes the stored scenario on a fresh clock and compares
the digest. Replay covers time events, assertions and scheduler simulation — it
does **not** capture network, filesystem or randomness of a test process.
