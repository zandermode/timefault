# timefault-python

Python adapter for [TimeFault](https://github.com/zandermode/timefault).

```python
from datetime import timedelta
from timefault_python import Clock

clock = Clock.from_rfc3339("2027-03-14T01:55:00-05:00", timezone_name="America/New_York")
clock.advance(timedelta(minutes=5))
assert clock.now_in().strftime("%H:%M %Z") == "03:00 EDT"
```

## What it controls

| Area | Status | Notes |
| --- | --- | --- |
| Wall clock | yes | explicit `Clock` API |
| Wall rollback | yes | `rewind_wall`, `set_wall`, negative `jump_wall` |
| Monotonic clock | yes | `Clock.monotonic()` — never goes backwards |
| Timers | partial | `Clock.sleep()`; stdlib `time.sleep` only with the optional `time-machine` backend |
| asyncio timers | no | not intercepted |
| Timezones | yes | stdlib `zoneinfo` (system IANA tzdata) |
| Clock rate / drift | yes | `set_rate`, `set_drift_ppm`, `tick` |

Transparent patching of `time.time` / `datetime.now` is available only when the
optional [`time-machine`](https://pypi.org/project/time-machine/) package is
installed; `install()` returns `None` and patches nothing when it is missing.
