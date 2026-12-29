# timefault-node

Zero-dependency ESM virtual clock adapter for Node.js (18+ for the base
adapter; Node.js 22.15+ for `node:timers/promises` interception).

```js
import { VirtualClock, installVirtualClock } from 'timefault-node';

const clock = new VirtualClock({ wall: '2027-03-14T01:00:00-05:00' });
const uninstall = installVirtualClock(clock); // patches Date, performance.now, process.hrtime, global timers

setTimeout(() => console.log('fires at virtual due time'), 3_600_000);
clock.advance(3_600_000); // fires timers at exact due instants, in (due, insertion) order

uninstall();
```

## API

- `new VirtualClock({ wall, monotonicStartNs, timezone, seed })` — `wall` is a
  `Date` or RFC 3339 string; `monotonicStartNs` is a BigInt (default `0n`).
  `VirtualClock.fromEnvironment()` builds a clock from `TIMEFAULT_*`.
- `now()` (Date) / `nowMs()` / `time()` (Unix seconds) / `monotonicNs()` /
  `monotonicMs()` / `hrtime()` / `unixTimestamp()`
- `advance(ms)` — advances wall and monotonic together (milliseconds).
- `rewindWall(ms)` / `setWall(Date|string)` / `jumpWall(ms)` — wall only;
  monotonic never decreases.
- `advanceMonotonic(ms)`
- `freeze()` / `unfreeze()` / `setRate(rate)` / `setDriftPpm(ppm)` / `tick(realMs)`
- `scheduleTimeout(fn, delayMs, ...args)`, `scheduleInterval(fn, ms, ...args)`,
  `scheduleImmediate(fn, ...args)`, `clearTimer(id)`, `pendingTimers()`
- `fitsInt32()` / `overflowsInt32()` — 2038 helpers.
- `installVirtualClock(clock)` returns an `uninstall()` function. The patched
  `Date` is a Proxy: `new Date(...)` constructs normally, `Date()` without
  `new` returns the virtual time string, and `instanceof Date` still holds.

## `node:timers/promises` interception

Node.js 22.15+ ships `module.registerHooks`, which lets an ESM loader hook
redirect the builtin `node:timers/promises` (and `timers/promises`) module to a
virtual-clock implementation. Register the hook before your entry point:

```bash
node --import timefault-node/register app.js
```

When `TIMEFAULT_WALL_TIME` is set in the environment (as the TimeFault runner
does), the hook also installs a `VirtualClock` at that wall time so
`setTimeout`, `setInterval`, `setImmediate`, `scheduler.wait` and
`scheduler.yield` from `node:timers/promises` resolve on virtual time:

```js
import { setTimeout as sleep } from 'node:timers/promises';
import { VirtualClock, installVirtualClock } from 'timefault-node';

const clock = new VirtualClock({ wall: '2027-01-01T00:00:00Z' });
installVirtualClock(clock);
const p = sleep(1000, 'done');
clock.advance(1000);          // resolves the promise at the virtual due instant
console.log(await p);         // 'done'
```

Without the loader hook the builtin module is untouched. The hook requires
Node.js >= 22.15; on older versions `register.js` throws a clear error.

## Honest limitations

- `node:timers/promises` interception requires `--import timefault-node/register`
  and Node.js >= 22.15; it is not active by default.
- Worker threads, native addons and `process.hrtime` internals in other
  modules are not intercepted.
- `Date()` called without `new` returns the virtual time string through a
  Proxy wrapper; static helpers (`Date.now`, `Date.parse`, `Date.UTC`) are
  patched as well.
- `Intl` uses the host's ICU timezone data.

## Test

```bash
npm test   # node --test
```
