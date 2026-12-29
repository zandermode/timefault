import test from "node:test";
import assert from "node:assert/strict";

import {
  VirtualClock,
  installVirtualClock,
  loadProtocol,
  parseRfc3339ToNanos,
} from "../src/index.js";

test("advance moves wall and monotonic together", () => {
  const clock = new VirtualClock({ wall: "2027-01-01T00:00:00Z" });
  clock.advance(5 * 60 * 1000);
  assert.equal(clock.now().toISOString(), "2027-01-01T00:05:00.000Z");
  assert.equal(clock.monotonicMs(), 300_000);
});

test("wall rollback never moves monotonic backwards", () => {
  const clock = new VirtualClock({ wall: "2027-01-01T00:00:00Z" });
  clock.advance(60 * 60 * 1000);
  const mono = clock.monotonicNs();
  clock.rewindWall(2 * 60 * 60 * 1000);
  assert.ok(clock.now().toISOString() < "2027-01-01T00:00:00.000Z");
  assert.equal(clock.monotonicNs(), mono);
  const last = clock.history.at(-1);
  assert.equal(last.kind, "rewind");
  assert.ok(last.monotonicAfterNs === last.monotonicBeforeNs);
  assert.ok(last.wallAfter < last.wallBefore);
});

test("setWall to the past keeps monotonic", () => {
  const clock = new VirtualClock({ wall: "2030-01-01T00:00:00Z" });
  clock.advance(10_000);
  const mono = clock.monotonicNs();
  clock.setWall("2020-01-01T00:00:00Z");
  assert.equal(clock.now().toISOString(), "2020-01-01T00:00:00.000Z");
  assert.equal(clock.monotonicNs(), mono);
});

test("monotonic rejects negative advance", () => {
  const clock = new VirtualClock({ wall: "2027-01-01T00:00:00Z" });
  assert.throws(() => clock.advanceMonotonic(-1), RangeError);
});

test("freeze blocks tick, unfreeze resumes", () => {
  const clock = new VirtualClock({ wall: "2027-06-15T12:00:00Z" });
  clock.freeze();
  clock.tick(600_000);
  assert.equal(clock.now().toISOString(), "2027-06-15T12:00:00.000Z");
  assert.equal(clock.monotonicNs(), 0n);
  clock.unfreeze();
  clock.tick(5_000);
  assert.equal(clock.now().toISOString(), "2027-06-15T12:00:05.000Z");
});

test("drift slows the clock and rate accelerates it", () => {
  const clock = new VirtualClock({ wall: "2027-06-15T12:00:00Z" });
  clock.setDriftPpm(-100_000);
  clock.tick(10_000);
  assert.equal(clock.monotonicMs(), 9_000);
  clock.setRate(60);
  clock.tick(1_000);
  // 59.9 virtual seconds in one real second
  assert.equal(clock.monotonicNs(), 9_000n * 1_000_000n + 59_900_000_000n);
});

test("2038 boundary helpers", () => {
  const clock = new VirtualClock({ wall: "2038-01-19T03:14:07Z" });
  assert.equal(clock.unixTimestamp(), 2147483647);
  assert.equal(clock.fitsInt32(), true);
  assert.equal(clock.overflowsInt32(), false);
  clock.advance(1000);
  assert.equal(clock.unixTimestamp(), 2147483648);
  assert.equal(clock.overflowsInt32(), true);
  // 64-bit JS timestamps keep working past 2038.
  clock.advance(365 * 24 * 3600 * 1000);
  assert.equal(clock.now().getUTCFullYear(), 2039);
});

test("DST offset changes across spring forward via Intl", () => {
  const clock = new VirtualClock({ wall: "2027-03-14T06:55:00Z", timezone: "America/New_York" });
  const fmt = new Intl.DateTimeFormat("en-US", {
    timeZone: "America/New_York",
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
    timeZoneName: "shortOffset",
  });
  assert.match(fmt.format(clock.now()), /01:55/);
  assert.match;
  clock.advance(5 * 60 * 1000);
  const formatted = fmt.format(clock.now());
  assert.match(formatted, /03:00/);
  assert.match(formatted, /GMT-4/);
});

test("installVirtualClock patches Date, performance.now, hrtime and timers", () => {
  const realDateNow = Date.now;
  const clock = new VirtualClock({ wall: "2027-01-01T00:00:00Z" });
  const handle = installVirtualClock(clock);
  try {
    assert.equal(Date.now(), Date.UTC(2027, 0, 1));
    assert.ok(new Date() instanceof Date);
    assert.equal(new Date().toISOString(), "2027-01-01T00:00:00.000Z");
    assert.equal(new Date(2028, 0, 1).getFullYear(), 2028);
    assert.equal(new Date("2027-01-01T00:00:00Z").toISOString(), "2027-01-01T00:00:00.000Z");
    assert.equal(performance.now(), 0);
    assert.deepEqual(process.hrtime(), [0, 0]);
    assert.equal(process.hrtime.bigint(), 0n);

    const fired = [];
    setTimeout(() => fired.push("t10"), 10_000);
    setTimeout((label) => fired.push(label), 5_000, "t5");
    const cancelled = setTimeout(() => fired.push("never"), 1_000);
    clearTimeout(cancelled);
    const interval = setInterval(() => fired.push("iv"), 2_000);
    setImmediate(() => fired.push("imm"));

    clock.advance(0);
    assert.deepEqual(fired, ["imm"]);

    // Interval ticks fire at their exact due instants before the later t5.
    clock.advance(5_000);
    assert.deepEqual(fired, ["imm", "iv", "iv", "t5"]);

    // At t=10s: t10 (id 1) fires before the interval tick with the same due time.
    clock.advance(5_000);
    assert.deepEqual(fired, ["imm", "iv", "iv", "t5", "iv", "iv", "t10", "iv"]);
    clearInterval(interval);
    clock.advance(10_000);
    assert.equal(fired.filter((x) => x === "iv").length, 5);
    assert.equal(clock.pendingTimers(), 0);

    // Wall rollback does not fire timers (monotonic domain).
    let late = false;
    setTimeout(() => {
      late = true;
    }, 1_000);
    clock.rewindWall(24 * 3600 * 1000);
    assert.equal(late, false);
    clock.advance(1_000);
    assert.equal(late, true);
  } finally {
    handle.uninstall();
  }
  assert.equal(Date.now, realDateNow);
});

test("timer callbacks observe the clock at their exact due time", () => {
  const clock = new VirtualClock({ wall: "2027-01-01T00:00:00Z" });
  const seen = [];
  clock.scheduleTimeout(() => seen.push(clock.now().toISOString()), 2_000);
  clock.scheduleTimeout(() => seen.push(clock.now().toISOString()), 5_000);
  clock.advance(10_000);
  assert.deepEqual(seen, ["2027-01-01T00:00:02.000Z", "2027-01-01T00:00:05.000Z"]);
  assert.equal(clock.now().toISOString(), "2027-01-01T00:00:10.000Z");
});

test("installed Date reflects rollback while monotonic keeps moving", () => {
  const clock = new VirtualClock({ wall: "2027-06-15T12:00:00Z" });
  const handle = installVirtualClock(clock);
  try {
    clock.advance(3_600_000);
    const before = Date.now();
    const monoBefore = performance.now();
    clock.rewindWall(2 * 3_600_000);
    assert.ok(Date.now() < before);
    assert.ok(performance.now() >= monoBefore);
    assert.equal(performance.now() - monoBefore, 0);
  } finally {
    handle.uninstall();
  }
});

test("fromEnvironment reads TIMEFAULT_* variables", () => {
  assert.equal(VirtualClock.fromEnvironment({}), null);
  const clock = VirtualClock.fromEnvironment({
    TIMEFAULT_WALL_TIME: "2027-01-01T00:30:00+00:00",
    TIMEFAULT_MONOTONIC_NS: "3600000000000",
    TIMEFAULT_TIMEZONE: "UTC",
    TIMEFAULT_SEED: "19",
  });
  assert.equal(clock.now().toISOString(), "2027-01-01T00:30:00.000Z");
  assert.equal(clock.monotonicNs(), 3_600_000_000_000n);
  assert.equal(clock.seed, 19);
});

test("parseRfc3339ToNanos handles fractional and offsets", () => {
  assert.equal(parseRfc3339ToNanos("1970-01-01T00:00:00Z"), 0n);
  assert.equal(parseRfc3339ToNanos("1970-01-01T00:00:00.500Z"), 500_000_000n);
  assert.equal(parseRfc3339ToNanos("2027-03-14T01:55:00-05:00"), BigInt(Date.UTC(2027, 2, 14, 6, 55)) * 1_000_000n);
  assert.throws(() => parseRfc3339ToNanos("not-a-date"));
});

test("loadProtocol returns null without env", () => {
  assert.equal(loadProtocol({}), null);
});

test("Date() called without new returns the virtual time string", () => {
  const clock = new VirtualClock({ wall: "2027-03-14T06:30:00Z" });
  const handle = installVirtualClock(clock);
  try {
    const asString = Date();
    assert.equal(typeof asString, "string");
    const constructed = new Date();
    assert.ok(constructed instanceof Date);
    assert.equal(constructed.toISOString(), "2027-03-14T06:30:00.000Z");
    assert.equal(asString, constructed.toString());
    clock.advance(3600_000);
    assert.equal(Date(), new Date(clock.nowMs()).toString());
    assert.ok(Date().includes("2027"));
    // Subclassing the patched Date still works.
    class SubDate extends Date {}
    const sub = new SubDate();
    assert.ok(sub instanceof SubDate);
    assert.equal(sub.getTime(), clock.nowMs());
    // Explicit-argument construction is unaffected.
    assert.equal(new Date(0).toISOString(), "1970-01-01T00:00:00.000Z");
    assert.equal(Date.parse("2027-03-14T06:30:00Z"), 1805005800000);
    assert.equal(Date.UTC(2027, 2, 14, 6, 30, 0), 1805005800000);
    assert.equal(Date.parse(new Date().toISOString()), clock.nowMs());
  } finally {
    handle.uninstall();
  }
  assert.equal(typeof Date(), "string");
  assert.ok(Date().includes(String(new Date().getFullYear())));
});
