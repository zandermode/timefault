# Built-in Scenario Library

All 23 scenarios are embedded in the binary (`timefault scenarios list/show`),
shipped as YAML under `scenarios/`, validated by the schema and executed by
the automated test suite (`crates/timefault-runner/tests/runner_integration.rs`
asserts each passes and is deterministic across repeated runs).

| # | ID | Category | What it checks |
| --- | --- | --- | --- |
| 1 | `leap-year` | calendar | 2028-02-29 exists, 29 days in Feb, Tuesday; next day March 1 |
| 2 | `non-leap-year` | calendar | 2027 has 28 days in Feb; rollover to March 1 |
| 3 | `february-29` | calendar | Midnight rollover from Feb 28 into Feb 29 in a leap year |
| 4 | `month-end` | calendar | Jan 31 -> Feb 1; month length changes 31 -> 28 |
| 5 | `year-end` | calendar | 2027-12-31 -> 2028-01-01; weekday and leap-year flag of new year |
| 6 | `quarter-end` | calendar | Q1 end (Mar 31) -> Q2 start (Apr 1); 31 -> 30 days |
| 7 | `dst-spring-forward` | timezone | America/New_York 2027-03-14 gap 02:00-02:59; offset -05:00 -> -04:00; nonexistent local time |
| 8 | `dst-fall-back` | timezone | America/New_York 2027-11-07 fold; 01:00 repeats with -04:00 then -05:00; monotonic advances 1h5m |
| 9 | `ambiguous-local-time` | timezone | Europe/Berlin 2027-10-31 02:30 is ambiguous; same local time twice with +02:00 then +01:00 |
| 10 | `nonexistent-local-time` | timezone | Europe/London 2027-03-28 01:30 nonexistent; offset +00:00 -> +01:00 |
| 11 | `cross-timezone-date` | timezone | One instant on different dates in Tokyo / Los Angeles / UTC with real offsets |
| 12 | `timezone-offset-change` | timezone | Australia/Sydney DST end 2027-04-04; offset +11:00 -> +10:00; fold |
| 13 | `clock-freeze` | clock | Frozen clock ignores `tick`; unfreeze resumes |
| 14 | `clock-forward` | clock | +2h wall jump leaves monotonic at 0; elapsed time then advances both |
| 15 | `clock-backward` | clock | -2h rollback leaves monotonic non-decreasing and still advancing |
| 16 | `clock-drift` | clock | -10% drift then 60x rate; effective 59.9x tick; cumulative monotonic |
| 17 | `clock-skew` | clock | NTP +500ms / -500ms offsets are wall-only jumps; monotonic unaffected |
| 18 | `unix-2038-boundary` | system | 2147483647 fits i32; +1s overflows i32 |
| 19 | `token-expiration` | security | Token valid at 59m, expired at 60m; wall rollback -30m cannot be trusted, monotonic still 1h |
| 20 | `scheduler-retry` | scheduler | Delay job fails twice, succeeds on 3rd attempt (30s retry); rollback does not duplicate; DST-gap cron fires next valid day |
| 21 | `clock-skew-cluster` | distributed | 3-node cluster: worker +5s with +10% drift, cache -3s; skew grows to 65s after 10m; NTP sync steps worker (and then all nodes) to true time without moving monotonic clocks |
| 22 | `ntp-resync-after-jump` | distributed | replica-a jumps -2s, replica-b drifts +5% to +60s over 20m; NTP sync resynchronises replica-b then the whole cluster to zero skew |
| 23 | `partition-message-loss` | distributed | 3-node cluster partitioned into {api, cache} and {worker}: immediate and delayed messages inside a group are delivered at their due time, messages across the split (including one already in flight) are dropped, healing restores delivery |

## Writing your own

1. `timefault init` copies the library into `scenarios/`.
2. Edit or add a YAML file following [SCENARIO_SPEC.md](SCENARIO_SPEC.md).
3. `timefault validate scenarios/<category>/<file>.yaml`
4. `timefault run --scenario scenarios/<category>/<file>.yaml`

Scenarios in `scenarios/` override built-in scenarios with the same id in
`timefault scenarios list/show`.
