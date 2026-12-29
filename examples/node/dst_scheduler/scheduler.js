/**
 * Demo B: a daily 02:00 America/New_York job scheduler.
 *
 * `nextDailyRun(now, hour, timeZone)` computes the next local wall time that
 * actually exists in the zone. On the DST spring-forward day 02:00 does not
 * exist, so the job must not fire at a nonexistent local time and must not
 * fire twice; it moves to the next valid day.
 *
 * `naiveNextDailyRun` uses a fixed -05:00 offset, which is the classic bug
 * that TimeFault's dst-spring-forward scenario exposes.
 */

import { VirtualClock } from "../../../adapters/node/src/index.js";

const formatterCache = new Map();

function partsFormatter(timeZone) {
  if (!formatterCache.has(timeZone)) {
    formatterCache.set(
      timeZone,
      new Intl.DateTimeFormat("en-US", {
        timeZone,
        hourCycle: "h23",
        year: "numeric",
        month: "2-digit",
        day: "2-digit",
        hour: "2-digit",
        minute: "2-digit",
        second: "2-digit",
      }),
    );
  }
  return formatterCache.get(timeZone);
}

/** Wall-clock parts of a UTC instant in `timeZone`. */
export function zonedParts(instant, timeZone) {
  const out = {};
  for (const p of partsFormatter(timeZone).formatToParts(instant)) {
    if (p.type !== "literal") out[p.type] = Number(p.value);
  }
  return out;
}

/** Offset of `timeZone` from UTC at `instant`, in minutes (east positive). */
export function offsetMinutes(instant, timeZone) {
  const p = zonedParts(instant, timeZone);
  const asUtc = Date.UTC(p.year, p.month - 1, p.day, p.hour, p.minute, p.second);
  return Math.round((asUtc - instant.getTime()) / 60000);
}

/** UTC instant for a local wall time in `timeZone`, or null if it does not exist. */
export function localToUtc(year, month, day, hour, minute, timeZone) {
  const guess = Date.UTC(year, month - 1, day, hour, minute, 0);
  // Try both plausible offsets (before/after a DST transition) and keep only
  // candidates whose local representation matches the requested wall time.
  const candidates = new Set();
  for (const probe of [guess - 12 * 3600_000, guess, guess + 12 * 3600_000]) {
    const off = offsetMinutes(new Date(probe), timeZone);
    candidates.add(guess - off * 60000);
  }
  const valid = [];
  for (const ts of candidates) {
    const p = zonedParts(new Date(ts), timeZone);
    if (p.year === year && p.month === month && p.day === day && p.hour === hour && p.minute === minute) {
      valid.push(ts);
    }
  }
  if (valid.length === 0) return null; // nonexistent local time (DST gap)
  return new Date(Math.min(...valid)); // earliest occurrence on a fold
}

/**
 * Next UTC instant strictly after `now` whose local time in `timeZone` is
 * `hour`:00. Nonexistent local times are skipped; folds fire once.
 */
export function nextDailyRun(now, hour, timeZone) {
  const p = zonedParts(now, timeZone);
  let y = p.year;
  let m = p.month;
  let d = p.day;
  for (let i = 0; i < 370; i++) {
    const candidate = localToUtc(y, m, d, hour, 0, timeZone);
    if (candidate !== null && candidate.getTime() > now.getTime()) {
      return candidate;
    }
    const nextDate = new Date(Date.UTC(y, m - 1, d + 1));
    y = nextDate.getUTCFullYear();
    m = nextDate.getUTCMonth() + 1;
    d = nextDate.getUTCDate();
  }
  throw new Error("no valid run within a year");
}

/** Buggy variant: assumes EST (-05:00) all year round. */
export function naiveNextDailyRun(now, hour) {
  const p = zonedParts(now, "America/New_York");
  let ts = Date.UTC(p.year, p.month - 1, p.day, hour, 0, 0) + 5 * 3600_000;
  if (ts <= now.getTime()) ts += 24 * 3600_000;
  return new Date(ts);
}

/**
 * Schedule `job` on a virtual clock: it fires once per valid local day at
 * `hour`:00. Returns a handle with `firedAt` (wall instants observed by the
 * callback) and `stop()`.
 */
export function scheduleDailyJob(clock, hour, timeZone, job) {
  const firedAt = [];
  let timer = null;
  let stopped = false;

  const arm = () => {
    if (stopped) return;
    const next = nextDailyRun(clock.now(), hour, timeZone);
    const delayMs = next.getTime() - clock.now().getTime();
    timer = clock.scheduleTimeout(() => {
      if (stopped) return;
      firedAt.push(clock.now());
      job(clock.now());
      arm();
    }, delayMs);
  };
  arm();
  return {
    firedAt,
    stop() {
      stopped = true;
      if (timer !== null) clock.clearTimer(timer);
    },
  };
}

export { VirtualClock };
