# timefault-node

Zero-dependency ESM virtual clock adapter for Node.js (18+).

```js
import { VirtualClock, installVirtualClock } from 'timefault-node';

const clock = new VirtualClock({ wallTime: Date.parse('2027-03-14T01:00:00-05:00') });
const uninstall = installVirtualClock(clock); // patches Date, performance.now, process.hrtime, global timers

setTimeout(() => console.log('fires at virtual due time'), 3_600_000);
clock.advance(3_600_000); // fires timers at exact due instants, in (due, insertion) order

uninstall();
```

## API

- `new VirtualClock({ wallTime, monotonicNs })` — `wallTime` is epoch
  milliseconds (number) or nanoseconds (BigInt); both domains use BigInt ns.
- `now()` / `wallNanos` / `monotonicNanos` / `monotonic()`
- `advance(deltaNsOrMs)` — advances wall and monotonic together.
- `rewindWall(ns)` / `setWall(ns)` / `jumpWall(ns)` — wall only; monotonic
  never decreases.
- `advanceMonotonic(ns)`
- `freeze()` / `unfreeze()` / `setRate(rate)` / `setDriftPpm(ppm)` / `tick(realNs)`
- `scheduleTimeout(fn, delayMs, args)`, `scheduleInterval(fn, ms)`,
  `scheduleImmediate(fn)`, `clearTimer(id)`
- `fitsInt32(ns)` / `overflowsInt32(ns)` — 2038 helpers.
- `installVirtualClock(clock)` returns an `uninstall()` function.

## Honest limitations

- `node:timers/promises` is not intercepted.
- Worker threads, native addons and `process.hrtime` internals in other
  modules are not intercepted.
- `Date()` called without `new` is not supported (returns a real-time string).
- `Intl` uses the host's ICU timezone data.

## Test

```bash
npm test   # node --test
```
