# Scenario Specification (schema_version 1.0)

A scenario is a YAML or JSON document. JSON Schema:
[`schemas/scenario.schema.json`](../schemas/scenario.schema.json). The Rust
validator performs additional semantic checks (IANA zones, cron expressions,
durations, offsets, step id uniqueness, duplicate job ids).

## Top-level fields

| Field | Required | Description |
| --- | --- | --- |
| `schema_version` | yes | Must be `"1.0"` |
| `scenario` | yes | Metadata, capability requirements, timeout, seed |
| `environment` | yes | `timezone` (IANA), `start` (RFC 3339 with offset), optional `monotonic_start` |
| `clock` | no | `wall_clock` / `monotonic_clock`: `virtual` (default) or `system` (diagnostic only) |
| `scheduler` | no | Deterministic scheduler simulation jobs |
| `cluster` | no | Multi-node clock simulation (`nodes` with per-node offsets, drift, rate) |
| `steps` | yes | Non-empty list of steps, executed in document order |

### `scenario`

| Field | Notes |
| --- | --- |
| `id` | `^[a-z0-9_-]{1,64}$` |
| `name` | Non-empty |
| `category` | `calendar`, `timezone`, `clock`, `scheduler`, `distributed`, `security`, `system` |
| `version` | Defaults to `1.0.0` |
| `tags` | Free-form strings |
| `runtime_requirements` | Capability names the adapter must support (see below) |
| `timeout` | Duration for the user test command; default 60s, CLI `--timeout` overrides |
| `seed` | Unsigned integer recorded in the run record |

Capability names: `wall_clock`, `wall_clock_rollback`, `monotonic_clock`,
`timer`, `async_timer`, `timezone_database`, `calendar`, `scheduler`,
`clock_rate`, `timestamp_bounds`, `deterministic_replay`.

### Durations

`<number><unit>` components concatenated; optional leading sign where noted.
Units: `ns`, `us`, `ms`, `s`, `m`, `h`, `d`, `w`. Examples: `5m`, `1h30m`,
`500ms`, `59.9s`, `-1h`. `after` and non-negative actions reject negative
values.

## Steps

| Field | Description |
| --- | --- |
| `id` | Optional unique step id (defaults to `step-N`) |
| `after` | Virtual time elapsed since the previous step (default `0s`) |
| `description` | Human-readable note |
| `wall_clock` | One wall action |
| `monotonic_clock` | One monotonic action |
| `cluster` | One cluster action (requires a top-level `cluster` block) |
| `assertions` | List of assertions evaluated after the actions |

`after` advances **both** wall and monotonic clocks (it is real elapsed time).
Rollback actions do not rewind the step timeline.

### Wall actions (`wall_clock.action`)

| Action | Fields | Effect |
| --- | --- | --- |
| `advance` | `duration` (non-negative) | Advance wall + monotonic together |
| `rewind` | `duration` (non-negative) | Wall moves back; monotonic untouched |
| `jump` | `duration` (signed) | Instantaneous wall jump; monotonic untouched |
| `set` | `to` (RFC 3339) | Set wall; monotonic untouched |
| `freeze` / `unfreeze` | — | Block/resume `tick` progression |
| `rate` | `rate` (>= 0) | Rate multiplier for `tick` |
| `drift` | `drift_ppm` (-999999..=1000000) | Persistent drift for `tick` |
| `tick` | `real` (non-negative) | Let `real` host time elapse, scaled by `rate + drift/1e6`; no-op when frozen |
| `ntp_offset` | `offset` (signed) | Simulated NTP offset: instantaneous wall jump (virtual only) |
| `sync_delay` | `duration` (non-negative) | Simulated NTP sync delay: monotonic advances, wall does not (virtual only) |

### Monotonic actions (`monotonic_clock.action`)

`advance` (`duration`), `freeze`, `unfreeze`.

## Cluster simulation

A scenario may declare a simulated multi-node cluster. Each node owns an
independent virtual wall and monotonic clock; **true time** is the cluster
reference (`environment.start` plus real elapsed time, advanced by `after`),
and node skew is `node wall - true time` (positive = node is ahead).

```yaml
cluster:
  nodes:
    - id: api                    # unique id, ^[a-zA-Z0-9_-]{1,64}$
    - id: worker
      offset: 5s                 # initial signed wall offset from true time
      drift_ppm: 100000          # persistent drift in parts per million
      rate: 1.0                  # rate multiplier for real elapsed time (default 1.0)
    - id: cache
      offset: -3s
```

Node fields: `id` (required, unique), `offset` (signed duration, default
`0s`), `drift_ppm` (-999999..=1000000, default 0), `rate` (>= 0, default 1.0).
At most 64 nodes. When a scenario defines `cluster`, each step's `after`
advances every node's clock by the real elapsed time scaled by its rate and
drift (frozen nodes do not move; their skew decreases).

### Cluster actions (`step.cluster.action`)

| Action | Fields | Effect |
| --- | --- | --- |
| `jump` | `node`, `duration` (signed) | Instantaneous wall jump on one node; monotonic untouched |
| `ntp_sync` | optional `node` | Simulated NTP step: set the node's wall clock (or every node when `node` is omitted) to true time; monotonic untouched |
| `drift` | `node`, `drift_ppm` | Change the node's persistent drift |
| `rate` | `node`, `rate` | Change the node's rate multiplier |
| `freeze` / `unfreeze` | `node` | Stop/resume the node's clock during real-time advances |
| `partition` | `groups`: list of node-id lists (>= 2 groups) | Split the network: nodes in the same group can exchange messages, nodes in different groups cannot. Every cluster node must appear in exactly one group |
| `heal` | — | Remove the active partition (all nodes connected again) |
| `send` | `from`, `to`, optional `delay` (non-negative duration, default `0s`), optional `payload` (string) | Send a message from one node to another |

Cluster actions are virtual and never touch the host clock or NTP. Each action
is recorded as an event of kind `cluster`; the final node state is stored in
the run record (`cluster.nodes`) and shown in Markdown/HTML/dashboard reports.

Message delivery model (`send`): the message gets an id, a `sent_at` (true
time), `sent_wall` (the sender node's wall clock, which may be skewed) and a
`due_at` (`sent_at + delay`). With `delay: 0s` delivery is attempted
immediately: delivered when the endpoints are connected, dropped when they are
in different partition groups. With a positive delay the message is `pending`
until `due_at` is reached by an `after` advance; at that moment it is delivered
if the endpoints are connected and dropped otherwise. A dropped message is
lost — there is no retransmission, reordering or consensus protocol. Messages
still in flight at the end of the scenario stay `pending`. Final messages are
stored in `cluster.messages` (status `pending` / `delivered` / `dropped`) and
active partition groups in `cluster.partitions` (empty after `heal`).

## Assertions

| `type` | Fields | Passes when |
| --- | --- | --- |
| `local_time_valid` | optional `timezone`, `local` | Local time exists (not in a DST gap) |
| `local_time` | `expected` | Wall time in environment timezone equals expected (`YYYY-MM-DDTHH:MM:SS`) |
| `local_time_is` | `timezone`, `expected` | Same, in a specific timezone |
| `timezone_offset` | `expected` (`+HH:MM`), optional `timezone` | Offset at current instant |
| `utc_time` | `expected` (RFC 3339) | Wall time equals expected instant (nanosecond precision) |
| `unix_timestamp` | `expected` (integer) | Unix seconds equal expected |
| `unix_timestamp_fits_32_bit_signed` | — | Timestamp within `i32` |
| `unix_timestamp_overflows_32_bit_signed` | — | Timestamp outside `i32` |
| `weekday` | `expected` (English name) | Weekday of current local date |
| `is_leap_year` | `expected` (bool) | Leap-year status of current local year |
| `days_in_month` | `expected` | Days in current local month |
| `local_resolution` | `local`, `expected`: `unique`/`ambiguous`/`nonexistent`, optional `timezone` | Resolution kind of the local time |
| `monotonic_non_decreasing` | — | Monotonic clock never decreased in recorded history or snapshot |
| `monotonic_equals` | `expected` (duration) | Current monotonic value |
| `monotonic_at_least` | `expected` (duration) | Current monotonic >= expected |
| `wall_before` / `wall_after` | `expected` (RFC 3339) | Strict wall comparison |
| `clock_frozen` | `expected` (bool) | Freeze state |
| `rate_equals` | `expected` (number) | Rate multiplier |
| `drift_equals` | `drift_ppm` | Drift |
| `scheduler_executions` | `job`, `expected` | Successful executions of a simulated job |
| `scheduler_attempts` | `job`, `expected` | All attempts including failures/timeouts/expired |
| `scheduler_no_duplicates` | optional `job` | No slot executed twice |
| `scheduler_max_executions` | `job`, `max` | Executions <= max |
| `node_wall` | `node`, `expected` (RFC 3339) | Node's wall clock equals expected instant |
| `node_skew_at_most` | `node`, `max` (non-negative duration) | Absolute skew of the node <= max |
| `node_skew_at_least` | `node`, `min` (signed duration) | Signed skew of the node >= min |
| `cluster_max_skew_at_most` | `max` (non-negative duration) | Absolute skew of every node <= max |
| `messages_delivered` | `expected` (integer) | Number of cluster messages delivered so far equals expected |
| `messages_dropped` | `expected` (integer) | Number of cluster messages dropped (blocked by a partition) equals expected |
| `messages_pending` | `expected` (integer) | Number of cluster messages still in flight equals expected |

Cluster and message assertions require a top-level `cluster` block and a known
node id (validated at load time with a JSON-pointer path).

## Scheduler simulation

```yaml
scheduler:
  enabled: true
  jobs:
    - id: sync
      schedule: { kind: delay, delay: "1h" }        # or kind: interval, every: 1h
      retries: 2
      retry_delay: "30s"
      fail_first: 2        # first N attempts fail deterministically
      duration: "5s"       # simulated execution time
      timeout: "10s"       # duration > timeout => TimedOut attempt
      expire_after: "1h"   # skip if fired later than scheduled + expire_after
    - id: nightly
      schedule: { kind: cron, expr: "0 2 * * *", timezone: "America/New_York" }
      retries: 0
      expire_after: "1h"
```

Cron is 5-field (`minute hour day-of-month month day-of-week`) with `*`,
lists, ranges, steps, month names (`JAN`..`DEC`) and weekday names (`SUN`..`SAT`,
`7` = Sunday). When both day-of-month and day-of-week are restricted, either
may match. Cron occurrences are evaluated in the job's timezone: DST gaps are
skipped (job waits for the next valid day), folds fire once on the earliest
occurrence.

## Validation errors

Errors use code `TF-E1002` with a JSON-pointer-like `path` such as
`/steps/0/assertions/1/expected`. Run `timefault validate <file> --json` for
machine-readable output. Unknown fields are rejected at every level.
