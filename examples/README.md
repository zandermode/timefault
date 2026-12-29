# Examples

| Demo | Path | Scenario | Expected result |
| --- | --- | --- | --- |
| A | `python/leap_year_demo` | `scenarios/calendar/leap-year.yaml` | exit 1 — two leap-year bugs detected |
| B | `node/dst_scheduler` | `scenarios/timezone/dst-spring-forward.yaml` | exit 0 — 4 Node tests pass |
| C | `python/token_demo` | `scenarios/security/token-expiration.yaml` | exit 1 — naive token service bug detected |
| D | `python/y2038_demo` | `scenarios/system/unix-2038-boundary.yaml` | exit 0 — 4 tests pass |
| E | (engine) | `scenarios/scheduler/scheduler-retry.yaml` | identical digests; replay MATCH |
| F | (engine, distributed) | `scenarios/distributed/clock-skew-cluster.yaml`, `ntp-resync-after-jump.yaml` | exit 0 — 18 and 14 assertions pass; dashboard shows node table |

Run everything: `bash examples/run_all_demos.sh`.
Details: [docs/DEMOS.md](../docs/DEMOS.md).

`github-actions-timefault.yml` is a workflow template showing how to run a
scenario in CI. It references the composite action in this repository root
(`action.yml`); when copying the template into another repository, check out
TimeFault first and use `uses: ./timefault` (or the build steps from
`action.yml`) until a tagged release is published.
