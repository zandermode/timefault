# Demos

All commands assume the repository root and a built binary
(`cargo build --release -p timefault-cli`, binary at
`target/release/timefault`). On Windows use `target\debug\timefault.exe` or
`target\release\timefault.exe`.

Python demos need the adapters on `PYTHONPATH`:

```bash
export PYTHONPATH="$PWD/adapters/python/timefault-python:$PWD/adapters/python/pytest-timefault"
# PowerShell:
# $env:PYTHONPATH = "$PWD\adapters\python\timefault-python;$PWD\adapters\python\pytest-timefault"
```

## Demo A — Python leap-year bug detection

`examples/python/leap_year_demo/billing.py` contains two realistic bugs:
February is hardcoded to 28 days and `next_day` skips February 29.

```bash
timefault run --scenario scenarios/calendar/leap-year.yaml -- \
  python -m pytest examples/python/leap_year_demo/test_billing.py -p pytest_timefault -q
```

Expected: TimeFault reports `FAIL` (exit code 1), pytest shows
`test_february_2028_has_29_days` and `test_february_29_is_a_valid_day` failing
while the virtual-clock tests pass. The failure is reported in the run record
with the reproduce command.

## Demo B — Node.js DST scheduler

`examples/node/dst_scheduler/scheduler.js` schedules a daily 02:00
America/New_York job. `nextDailyRun` uses real IANA rules and skips the
nonexistent 02:00 on 2027-03-14; `naiveNextDailyRun` uses a fixed -05:00
offset and fires at 03:00 EDT (the bug the test detects).

```bash
timefault run --scenario scenarios/timezone/dst-spring-forward.yaml -- \
  node --test examples/node/dst_scheduler/scheduler.test.js
```

Expected: `PASS` (exit code 0), 4 Node tests pass, including
`naive fixed-offset scheduler fires at the wrong instant on DST day (bug detected)`
and `daily job fires exactly once per valid day across the DST transition`.

## Demo C — Token expiry and clock rollback

`examples/python/token_demo/token_service.py` has `SafeTokenService` (wall + monotonic
deadline) and `NaiveTokenService` (wall only).

```bash
timefault run --scenario scenarios/security/token-expiration.yaml -- \
  python -m pytest examples/python/token_demo/test_token.py -p pytest_timefault -q
```

Expected: the `test_naive_service_bug_detected_on_rollback` test fails by
design (exit code 1): the naive service accepts an expired token again after
the wall clock is rolled back 30 minutes, while the safe service rejects it.
The TimeFault scenario itself passes all 9 assertions (wall 00:30 after
rollback, monotonic 1h).

## Demo D — 2038 boundary

`examples/python/y2038_demo/y2038.py` packs timestamps into signed 32-bit
integers (`pack_i32`) and 64-bit integers (`pack_i64`).

```bash
timefault run --scenario scenarios/system/unix-2038-boundary.yaml -- \
  python -m pytest examples/python/y2038_demo/test_y2038.py -p pytest_timefault -q
```

Expected: `PASS` (exit code 0). At 2038-01-19T03:14:07Z the timestamp fits;
one virtual second later `pack_i32` raises `struct.error`/`OverflowError`,
`pack_i64` keeps working, and the environment clock reports timestamp
2147483648 with monotonic 1s.

## Demo E — Deterministic replay

Run the same scenario three times and compare event digests:

```bash
for i in 1 2 3; do
  timefault run --scenario scenarios/scheduler/scheduler-retry.yaml --no-store --json \
    | python -c "import sys,json; d=json.load(sys.stdin); print(d['status'], d['event_digest'])"
done

# Recorded run + deterministic replay
timefault run --scenario scenarios/scheduler/scheduler-retry.yaml
timefault replay latest
timefault replay latest --step 5
timefault replay latest --from 3 --to 8
```

Expected: identical digests across the three runs; `replay latest` prints
`event stream : MATCH (deterministic)` and the original/replayed digests are
equal.

## Demo F — Cluster clock skew, drift and NTP resync

```bash
timefault run --scenario scenarios/distributed/clock-skew-cluster.yaml
timefault run --scenario scenarios/distributed/ntp-resync-after-jump.yaml
timefault report latest --format markdown | sed -n '/Cluster Simulation/,/^$/p'
timefault dashboard --output dashboard.html   # open dashboard.html in a browser
```

Expected: both scenarios `PASS` (18 and 14 assertions). The worker starts 5s
fast with +10% drift and reaches 65s skew after 10 real minutes; NTP sync
steps its wall clock back to true time without moving monotonic time, and a
final cluster-wide sync brings max skew to zero. The Markdown report and the
static dashboard show the final node table (wall, skew, monotonic, frozen).

## GitHub Actions

See `.github/workflows/ci.yml` for the full test matrix and
`examples/github-actions-timefault.yml` for a workflow template. The repository
root contains a composite action (`action.yml`) that builds and exposes the
`timefault` binary; until a tagged release is published, reference it with
`uses: ./` (after checkout) or run the build steps directly.
