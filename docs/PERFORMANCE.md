# Performance

All numbers below are measured with the bundled benchmark binary
(`cargo run --release -p timefault-benchmarks`) on the development machine
(Windows 11 x64). They are single-host measurements, not guarantees; rerun on
your hardware.

```bash
cargo run --release -p timefault-benchmarks
```

## Measured results (v0.1.0)

| Benchmark | Result | Notes |
| --- | --- | --- |
| `VirtualClock::advance_wall` (uncontended) | ~108 ns/op | integer ns arithmetic + audit event |
| `VirtualClock::advance_wall` (shared `Arc`, uncontended) | ~114 ns/op | mutex-protected |
| `wall_now` snapshot | ~17 ns/op | |
| `monotonic_now` snapshot | ~9 ns/op | |
| `rewind_wall` | ~99 ns/op | wall only; monotonic untouched |
| `TimerQueue` schedule + fire, 100 000 timers | ~840 ns/timer (~1.19M timers/s) | O(log n) dual `BTreeMap` + index map |
| Parse + validate `leap-year.yaml` | ~45 µs | YAML parse + semantic validation |
| All 20 built-in scenarios, engine-only | ~37 µs/run (~27k runs/s) | includes parse, validate, execute, event digest |

## Notes

- The timer queue was originally O(n²) (77 µs/timer for 100k timers) and was
  refactored to ordered maps keyed by `(deadline, sequence)` per clock domain
  with a `HashMap` index for cancellation.
- Scenario runs without a user command never spawn processes and never touch
  the host clock; most cost is YAML parsing.
- Command execution time is dominated by the child process (Python/Node
  startup) and is reported separately in the run record (`command.duration_ms`).
- Release profile uses thin LTO, `codegen-units = 1`, and symbol stripping.
