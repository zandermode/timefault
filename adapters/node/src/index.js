/**
 * timefault-node — TimeFault Node.js adapter.
 *
 * Deterministic virtual clock with independent wall and monotonic domains,
 * plus a virtual timer queue that drives `setTimeout`, `setInterval` and
 * `setImmediate`.
 *
 * Honest scope
 * ------------
 * - Patches global `Date` (including `Date()` without `new`), `performance.now`,
 *   `process.hrtime` and the global timer functions.
 * - `node --import timefault-node/register` additionally redirects
 *   `node:timers/promises` to the virtual clock (Node.js >= 22.15).
 * - Does NOT intercept native addons calling the OS clock directly, or worker
 *   threads.
 * - All faults are process-local and virtual; the host clock is never changed.
 *
 * Environment protocol (set by `timefault run -- <cmd>`):
 *   TIMEFAULT_WALL_TIME, TIMEFAULT_START_WALL_TIME, TIMEFAULT_TIMEZONE,
 *   TIMEFAULT_MONOTONIC_NS, TIMEFAULT_SEED, TIMEFAULT_SCENARIO_ID,
 *   TIMEFAULT_PROTOCOL_FILE
 */

import { readFileSync } from "node:fs";

const NS_PER_MS = 1_000_000n;
const NS_PER_SECOND = 1_000_000_000n;
const INT32_MAX = 2147483647;
const INT32_MIN = -2147483648;

const RealDate = globalThis.Date;

let activeClock = null;

/** The clock most recently installed with `installVirtualClock`, or null. */
export function activeClockOrNull() {
  return activeClock;
}

/** Parse an RFC 3339 instant into nanoseconds since the Unix epoch (BigInt). */
export function parseRfc3339ToNanos(value) {
  const ms = RealDate.parse(value);
  if (Number.isNaN(ms)) {
    throw new Error(`invalid RFC 3339 instant: ${value}`);
  }
  return BigInt(ms) * NS_PER_MS;
}

function nanosToDate(ns) {
  // Date has millisecond precision; truncate toward -Infinity for negatives.
  const ms = Number(ns / NS_PER_MS);
  return new RealDate(ms);
}

function toNanos(durationMs) {
  if (typeof durationMs === "bigint") return durationMs;
  if (typeof durationMs !== "number" || Number.isNaN(durationMs)) {
    throw new TypeError("duration must be a number of milliseconds or a bigint of nanoseconds");
  }
  return BigInt(Math.round(durationMs * 1e6));
}

/**
 * Deterministic virtual clock.
 *
 * Wall-clock rollback actions (rewindWall, setWall, negative jumpWall) never
 * move the monotonic clock backwards.
 */
export class VirtualClock {
  constructor({ wall, monotonicStartNs = 0n, timezone = "UTC", seed = 0 } = {}) {
    if (wall === undefined) {
      throw new Error("VirtualClock requires a `wall` Date or RFC 3339 string");
    }
    this._wallNs = typeof wall === "string" ? parseRfc3339ToNanos(wall) : BigInt(wall.getTime()) * NS_PER_MS;
    this._monoNs = BigInt(monotonicStartNs);
    if (this._monoNs < 0n) throw new RangeError("monotonic start must be >= 0");
    this._rate = 1.0;
    this._driftPpm = 0;
    this._frozen = false;
    this._seq = 0;
    this.history = [];
    this.timezone = timezone;
    this.seed = seed;
    this._timers = new Map();
    this._nextTimerId = 1;
    this._nowNs = () => process.hrtime.bigint();
  }

  /** Build a clock from TIMEFAULT_* environment variables, or null if absent. */
  static fromEnvironment(env = process.env) {
    if (!env.TIMEFAULT_WALL_TIME) return null;
    return new VirtualClock({
      wall: env.TIMEFAULT_WALL_TIME,
      monotonicStartNs: BigInt(env.TIMEFAULT_MONOTONIC_NS ?? "0"),
      timezone: env.TIMEFAULT_TIMEZONE ?? "UTC",
      seed: Number(env.TIMEFAULT_SEED ?? "0"),
    });
  }

  // ---- readers ------------------------------------------------------------

  now() {
    return nanosToDate(this._wallNs);
  }

  nowMs() {
    return Number(this._wallNs / NS_PER_MS);
  }

  time() {
    return Number(this._wallNs) / 1e9;
  }

  monotonicNs() {
    return this._monoNs;
  }

  monotonicMs() {
    return Number(this._monoNs) / 1e6;
  }

  /** High-resolution monotonic time as [seconds, nanoseconds]. */
  hrtime() {
    return [Number(this._monoNs / NS_PER_SECOND), Number(this._monoNs % NS_PER_SECOND)];
  }

  unixTimestamp() {
    return Number(this._wallNs / NS_PER_SECOND);
  }

  fitsInt32() {
    const ts = this.unixTimestamp();
    return ts >= INT32_MIN && ts <= INT32_MAX;
  }

  overflowsInt32() {
    return !this.fitsInt32();
  }

  get frozen() {
    return this._frozen;
  }

  get rate() {
    return this._rate;
  }

  get driftPpm() {
    return this._driftPpm;
  }

  snapshot() {
    return {
      wall: this.now().toISOString(),
      wallUnixNs: this._wallNs.toString(),
      monotonicNs: this._monoNs.toString(),
      rate: this._rate,
      driftPpm: this._driftPpm,
      frozen: this._frozen,
      timersPending: this._timers.size,
    };
  }

  // ---- mutations ----------------------------------------------------------

  _record(kind, wallBefore, monoBefore, note = null) {
    this._seq += 1;
    this.history.push({
      seq: this._seq,
      kind,
      wallBefore: new RealDate(Number(wallBefore / NS_PER_MS)),
      wallAfter: this.now(),
      monotonicBeforeNs: monoBefore,
      monotonicAfterNs: this._monoNs,
      note,
    });
  }

  /**
   * Advance real time: wall and monotonic move together. Timers fire at their
   * exact due instants (callbacks observe the clock at the due time).
   */
  advance(durationMs) {
    const delta = toNanos(durationMs);
    if (delta < 0n) throw new RangeError("advance duration must not be negative; use rewindWall");
    const wb = this._wallNs;
    const mb = this._monoNs;
    this._stepTo(mb + delta, true);
    this._record("advance", wb, mb);
  }

  /** Move wall time backwards. Monotonic time and timers are untouched. */
  rewindWall(durationMs) {
    const delta = toNanos(durationMs);
    if (delta < 0n) throw new RangeError("rewind duration must not be negative");
    const wb = this._wallNs;
    const mb = this._monoNs;
    this._wallNs -= delta;
    this._record("rewind", wb, mb);
  }

  /** Set wall time to an absolute Date/string. Monotonic time is untouched. */
  setWall(instant) {
    const target = typeof instant === "string" ? parseRfc3339ToNanos(instant) : BigInt(instant.getTime()) * NS_PER_MS;
    const wb = this._wallNs;
    const mb = this._monoNs;
    this._wallNs = target;
    this._record("set", wb, mb);
  }

  /** Instantaneous signed jump of wall time. Monotonic time is untouched. */
  jumpWall(durationMs) {
    const delta = toNanos(durationMs);
    const wb = this._wallNs;
    const mb = this._monoNs;
    this._wallNs += delta;
    this._record("jump", wb, mb);
  }

  advanceMonotonic(durationMs) {
    const delta = toNanos(durationMs);
    if (delta < 0n) throw new RangeError("monotonic advance must not be negative");
    const wb = this._wallNs;
    const mb = this._monoNs;
    this._stepTo(mb + delta, false);
    this._record("advance_monotonic", wb, mb);
  }

  freeze() {
    const wb = this._wallNs;
    const mb = this._monoNs;
    this._frozen = true;
    this._record("freeze", wb, mb);
  }

  unfreeze() {
    const wb = this._wallNs;
    const mb = this._monoNs;
    this._frozen = false;
    this._record("unfreeze", wb, mb);
  }

  setRate(rate) {
    if (!Number.isFinite(rate) || rate < 0) throw new RangeError("rate must be a finite number >= 0");
    const wb = this._wallNs;
    const mb = this._monoNs;
    this._rate = rate;
    this._record("rate", wb, mb, `rate=${rate}`);
  }

  setDriftPpm(ppm) {
    if (!Number.isInteger(ppm) || ppm < -999999 || ppm > 1000000) {
      throw new RangeError("drift_ppm must be within -999999..=1000000");
    }
    const wb = this._wallNs;
    const mb = this._monoNs;
    this._driftPpm = ppm;
    this._record("drift", wb, mb, `drift_ppm=${ppm}`);
  }

  /** Let `realMs` of host time elapse, scaled by rate + drift; skipped if frozen. */
  tick(realMs) {
    if (realMs < 0) throw new RangeError("realMs must not be negative");
    if (this._frozen) return;
    const effective = Math.max(this._rate + this._driftPpm / 1_000_000, 0);
    const delta = BigInt(Math.round(realMs * 1e6 * effective));
    const wb = this._wallNs;
    const mb = this._monoNs;
    this._stepTo(mb + delta, true);
    this._record("tick", wb, mb, `real_ns=${Math.round(realMs * 1e6)}`);
  }

  // ---- timers (monotonic domain) -----------------------------------------

  _schedule(fn, delayMs, args, intervalMs, immediate) {
    const id = this._nextTimerId++;
    const delay = immediate ? 0 : Math.max(0, Number(delayMs) || 0);
    const due = this._monoNs + BigInt(Math.round(delay * 1e6));
    this._timers.set(id, {
      id,
      fn,
      args,
      dueNs: due,
      intervalNs: intervalMs === null ? null : BigInt(Math.round(Math.max(0, Number(intervalMs) || 0) * 1e6)),
    });
    return id;
  }

  scheduleTimeout(fn, delayMs, ...args) {
    return this._schedule(fn, delayMs, args, null, false);
  }

  scheduleInterval(fn, delayMs, ...args) {
    return this._schedule(fn, delayMs, args, Math.max(1, Number(delayMs) || 1), false);
  }

  scheduleImmediate(fn, ...args) {
    return this._schedule(fn, 0, args, null, true);
  }

  clearTimer(id) {
    this._timers.delete(Number(id));
  }

  pendingTimers() {
    return this._timers.size;
  }

  _nextDueTimer(targetMonoNs) {
    let next = null;
    for (const t of this._timers.values()) {
      if (t.dueNs <= targetMonoNs) {
        if (next === null || t.dueNs < next.dueNs || (t.dueNs === next.dueNs && t.id < next.id)) {
          next = t;
        }
      }
    }
    return next;
  }

  /**
   * Move the monotonic clock to `targetMonoNs` (and wall time by the same
   * amount when `moveWall` is true), firing timers in (dueNs, id) order at
   * their exact due instants. Callbacks may schedule new timers; those due
   * within the window run in the same pass.
   */
  _stepTo(targetMonoNs, moveWall) {
    let guard = 0;
    for (;;) {
      const next = this._nextDueTimer(targetMonoNs);
      if (next === null) break;
      if (++guard > 1_000_000) throw new Error("timer loop exceeded 1,000,000 iterations");
      if (next.dueNs > this._monoNs) {
        const step = next.dueNs - this._monoNs;
        this._monoNs = next.dueNs;
        if (moveWall) this._wallNs += step;
      }
      if (next.intervalNs !== null) {
        next.dueNs += next.intervalNs > 0n ? next.intervalNs : 1n;
      } else {
        this._timers.delete(next.id);
      }
      if (typeof next.fn === "function") {
        next.fn(...next.args);
      }
    }
    if (targetMonoNs > this._monoNs) {
      const step = targetMonoNs - this._monoNs;
      this._monoNs = targetMonoNs;
      if (moveWall) this._wallNs += step;
    }
  }
}

/**
 * Install the virtual clock into the current process.
 *
 * @param {VirtualClock} [clock] defaults to `VirtualClock.fromEnvironment()`
 * @param {object} [options]
 * @param {boolean} [options.patchTimers=true]
 * @param {boolean} [options.patchDate=true]
 * @param {boolean} [options.patchPerformance=true]
 * @param {boolean} [options.patchHrtime=true]
 * @returns {{ clock: VirtualClock, uninstall: () => void, restore: () => void }}
 */
export function installVirtualClock(clock = null, options = {}) {
  const active = clock ?? VirtualClock.fromEnvironment();
  if (!active) {
    throw new Error(
      "no TIMEFAULT_WALL_TIME in the environment and no clock given; run inside `timefault run -- <cmd>` or pass new VirtualClock({ wall })",
    );
  }
  const {
    patchTimers = true,
    patchDate = true,
    patchPerformance = true,
    patchHrtime = true,
  } = options;
  activeClock = active;

  const originals = {};
  const saved = (obj, key) => {
    originals[`${key}`] = { obj, key, value: obj[key], had: Object.prototype.hasOwnProperty.call(obj, key) };
  };

  if (patchDate) {
    saved(globalThis, "Date");
    class FakeDate extends RealDate {
      constructor(...args) {
        if (args.length === 0) {
          super(active.nowMs());
        } else {
          super(...args);
        }
      }
      static now() {
        return active.nowMs();
      }
    }
    // Preserve static helpers and prototype identity.
    Object.defineProperty(FakeDate, "name", { value: "Date" });
    FakeDate.parse = RealDate.parse;
    FakeDate.UTC = RealDate.UTC;
    // Calling Date() without `new` must return a string (per spec), using
    // the virtual wall clock; `new Date(...)` keeps the FakeDate behaviour.
    const FakeDateProxy = new Proxy(FakeDate, {
      apply() {
        return new RealDate(active.nowMs()).toString();
      },
      construct(target, args, newTarget) {
        return Reflect.construct(target, args, newTarget === FakeDateProxy ? target : newTarget);
      },
    });
    globalThis.Date = FakeDateProxy;
  }

  if (patchPerformance && globalThis.performance) {
    saved(globalThis.performance, "now");
    globalThis.performance.now = () => active.monotonicMs();
  }

  if (patchHrtime && typeof process !== "undefined" && process.hrtime) {
    saved(process, "hrtime");
    const hrtime = () => active.hrtime();
    hrtime.bigint = () => active.monotonicNs();
    process.hrtime = hrtime;
  }

  if (patchTimers) {
    saved(globalThis, "setTimeout");
    saved(globalThis, "setInterval");
    saved(globalThis, "setImmediate");
    saved(globalThis, "clearTimeout");
    saved(globalThis, "clearInterval");
    saved(globalThis, "clearImmediate");
    globalThisSet(() => {
      globalThis.setTimeout = (fn, delay, ...args) => active.scheduleTimeout(fn, delay, ...args);
      globalThis.setInterval = (fn, delay, ...args) => active.scheduleInterval(fn, delay, ...args);
      globalThis.setImmediate = (fn, ...args) => active.scheduleImmediate(fn, ...args);
      globalThis.clearTimeout = (id) => active.clearTimer(id);
      globalThis.clearInterval = (id) => active.clearTimer(id);
      globalThis.clearImmediate = (id) => active.clearTimer(id);
    });
  }

  function globalThisSet(fn) {
    fn();
  }

  const uninstall = () => {
    for (const { obj, key, value, had } of Object.values(originals)) {
      if (had) {
        obj[key] = value;
      } else {
        delete obj[key];
      }
    }
    active._timers.clear();
    if (activeClock === active) activeClock = null;
  };

  return { clock: active, uninstall, restore: uninstall };
}

/** Load the protocol JSON written by the runner (if TIMEFAULT_PROTOCOL_FILE is set). */
export function loadProtocol(env = process.env) {
  const path = env.TIMEFAULT_PROTOCOL_FILE;
  if (!path) return null;
  return JSON.parse(readFileSync(path, "utf8"));
}

export default {
  VirtualClock,
  installVirtualClock,
  activeClockOrNull,
  loadProtocol,
  parseRfc3339ToNanos,
};
