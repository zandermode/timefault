# Benchmarks

Micro-benchmarks for the TimeFault engine. No external benchmark framework is
used; the binary prints measured nanoseconds/ops and totals.

```bash
cargo run --release -p timefault-benchmarks
```

Measured results are recorded in [`docs/PERFORMANCE.md`](../docs/PERFORMANCE.md).
Benchmarks cover:

- `VirtualClock` advance (uncontended and shared `Arc`), `wall_now`,
  `monotonic_now`, `rewind_wall`;
- `TimerQueue` scheduling and firing 100,000 timers;
- scenario parse + validate;
- engine-only execution of all built-in scenarios (22 at the time of writing).
