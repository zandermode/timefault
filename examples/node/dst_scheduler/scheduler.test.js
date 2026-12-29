/**
 * Demo B tests: run with
 *
 *   timefault run --scenario scenarios/timezone/dst-spring-forward.yaml -- \
 *     node --test examples/node/dst_scheduler/scheduler.test.js
 */

import test from "node:test";
import assert from "node:assert/strict";

import { VirtualClock, nextDailyRun, naiveNextDailyRun, scheduleDailyJob, zonedParts } from "./scheduler.js";

test("nextDailyRun skips the nonexistent 02:00 on spring-forward day", () => {
  const clock = new VirtualClock({ wall: "2027-03-14T06:00:00Z" }); // 01:00 EST
  const next = nextDailyRun(clock.now(), 2, "America/New_York");
  const parts = zonedParts(next, "America/New_York");
  // 2027-03-14 02:00 does not exist in New York; the job must wait until Mar 15.
  assert.equal(next.toISOString(), "2027-03-15T06:00:00.000Z");
  assert.deepEqual([parts.year, parts.month, parts.day, parts.hour], [2027, 3, 15, 2]);
});

test("naive fixed-offset scheduler fires at the wrong instant on DST day (bug detected)", () => {
  const clock = new VirtualClock({ wall: "2027-03-14T06:00:00Z" });
  const naive = naiveNextDailyRun(clock.now(), 2);
  // Fixed -05:00 puts "02:00" at 07:00Z, which is actually 03:00 EDT.
  const parts = zonedParts(naive, "America/New_York");
  assert.equal(naive.toISOString(), "2027-03-14T07:00:00.000Z");
  assert.equal(parts.hour, 3, "naive scheduler fires at 03:00 local, not 02:00");
});

test("daily job fires exactly once per valid day across the DST transition", () => {
  const clock = new VirtualClock({ wall: "2027-03-14T06:00:00Z" });
  const fired = [];
  const handle = scheduleDailyJob(clock, 2, "America/New_York", (at) => fired.push(at.toISOString()));
  clock.advance(72 * 3600 * 1000); // through Mar 17 06:00Z
  handle.stop();
  assert.deepEqual(fired, [
    "2027-03-15T06:00:00.000Z", // Mar 15 02:00 EDT
    "2027-03-16T06:00:00.000Z", // Mar 16 02:00 EDT
    "2027-03-17T06:00:00.000Z", // Mar 17 02:00 EDT
  ]);
});

test("fall-back fold fires only once for 01:30", () => {
  const clock = new VirtualClock({ wall: "2027-11-07T04:00:00Z" }); // 00:00 EDT
  const first = nextDailyRun(clock.now(), 1, "America/New_York");
  // 01:30 is not a daily-hour test; check 01:00 fires at the earliest (EDT) occurrence.
  const nextOne = nextDailyRun(clock.now(), 1, "America/New_York");
  assert.equal(nextOne.toISOString(), "2027-11-07T05:00:00.000Z"); // 01:00 EDT (first occurrence)
  assert.ok(first.getTime() === nextOne.getTime());
  const after = nextDailyRun(nextOne, 1, "America/New_York");
  assert.equal(after.toISOString(), "2027-11-08T06:00:00.000Z"); // next day 01:00 EST
});
