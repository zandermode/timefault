package com.timefault;

import java.time.Clock;
import java.time.Instant;
import java.time.ZoneId;
import java.time.ZoneOffset;
import java.time.ZonedDateTime;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/** Dependency-free test runner for the Java adapter (run with run-tests.sh). */
public final class VirtualClockTest {
    private static int passed = 0;
    private static final List<String> failures = new ArrayList<>();

    interface Check {
        void run() throws Exception;
    }

    static void test(String name, Check check) {
        try {
            check.run();
            passed++;
            System.out.println("ok   - " + name);
        } catch (Throwable t) {
            failures.add(name + ": " + t);
            System.out.println("FAIL - " + name + ": " + t);
        }
    }

    static void eq(Object expected, Object actual, String what) {
        if (expected == null ? actual != null : !expected.equals(actual)) {
            throw new AssertionError(what + ": expected " + expected + " but got " + actual);
        }
    }

    public static void main(String[] args) {
        test("advance moves wall and monotonic together", () -> {
            VirtualClock c = VirtualClock.fromRfc3339("2027-01-01T00:00:00Z");
            c.advanceSeconds(300);
            eq("2027-01-01T00:05:00Z", c.instant().toString(), "instant");
            eq(300_000_000_000L, c.monotonicNanos(), "monotonic");
        });

        test("wall rollback never moves monotonic backwards", () -> {
            VirtualClock c = VirtualClock.fromRfc3339("2027-01-01T01:00:00Z");
            c.advanceSeconds(60);
            long mono = c.monotonicNanos();
            c.rewindWall(2 * VirtualClock.NS_PER_SECOND * 3600L);
            eq("2026-12-31T23:01:00Z", c.instant().toString(), "wall after rewind");
            eq(mono, c.monotonicNanos(), "monotonic unchanged");
            c.jumpWall(-3600L * VirtualClock.NS_PER_SECOND);
            eq(mono, c.monotonicNanos(), "monotonic unchanged after jump");
            c.setWall(Instant.parse("2027-01-01T00:00:00Z"));
            eq(mono, c.monotonicNanos(), "monotonic unchanged after set");
        });

        test("java.time.Clock polymorphism and timezone conversion", () -> {
            VirtualClock c = new VirtualClock(Instant.parse("2027-03-14T06:30:00Z"), 0L, ZoneId.of("America/New_York"));
            Clock asClock = c;
            eq(Instant.parse("2027-03-14T06:30:00Z"), asClock.instant(), "instant");
            eq(1805005800000L, asClock.millis(), "millis");
            ZonedDateTime zdt = ZonedDateTime.now(asClock);
            eq("2027-03-14T01:30-05:00", zdt.toOffsetDateTime().toString(), "local in New York");
            Clock utcView = asClock.withZone(ZoneOffset.UTC);
            eq("2027-03-14T06:30Z", ZonedDateTime.now(utcView).toOffsetDateTime().toString(), "UTC view");
            eq("2027-03-14T06:30Z", ZonedDateTime.now(asClock).withZoneSameInstant(ZoneOffset.UTC).toOffsetDateTime().toString(), "convert");
        });

        test("freeze blocks tick; unfreeze resumes; rate and drift scale tick", () -> {
            VirtualClock c = VirtualClock.fromRfc3339("2027-01-01T00:00:00Z");
            c.freeze();
            c.tick(10.0);
            eq(0L, c.monotonicNanos(), "frozen tick ignored");
            c.unfreeze();
            c.setRate(2.0);
            c.tick(10.0);
            eq(20_000_000_000L, c.monotonicNanos(), "2x rate");
            c.setRate(1.0);
            c.setDriftPpm(-100_000);
            c.tick(10.0);
            eq(29_000_000_000L, c.monotonicNanos(), "90% effective");
        });

        test("timers fire at exact due instants in order", () -> {
            VirtualClock c = VirtualClock.fromRfc3339("2027-01-01T00:00:00Z");
            List<String> log = new ArrayList<>();
            c.scheduleAfter(5_000_000_000L, () -> log.add("t5@" + c.monotonicNanos()));
            c.scheduleAfter(1_000_000_000L, () -> log.add("t1@" + c.monotonicNanos()));
            c.scheduleAfter(1_000_000_000L, () -> log.add("t1b@" + c.monotonicNanos()));
            c.advanceSeconds(10);
            eq(List.of("t1@1000000000", "t1b@1000000000", "t5@5000000000"), log, "timer log");
            eq(10_000_000_000L, c.monotonicNanos(), "final monotonic");
        });

        test("interval timer repeats and can be cancelled", () -> {
            VirtualClock c = VirtualClock.fromRfc3339("2027-01-01T00:00:00Z");
            List<Long> ticks = new ArrayList<>();
            long[] id = new long[1];
            id[0] = c.scheduleEvery(1_000_000_000L, () -> {
                ticks.add(c.monotonicNanos());
                if (ticks.size() == 3) c.cancelTimer(id[0]);
            });
            c.advanceSeconds(10);
            eq(List.of(1_000_000_000L, 2_000_000_000L, 3_000_000_000L), ticks, "ticks");
            eq(0, c.pendingTimers(), "no pending timers");
        });

        test("2038 helpers and negative timestamps", () -> {
            VirtualClock c = VirtualClock.fromRfc3339("2038-01-19T03:14:07Z");
            eq(true, c.fitsInt32(), "fits at boundary");
            c.advanceSeconds(1);
            eq(2147483648L, c.unixTimestamp(), "timestamp after boundary");
            eq(true, c.overflowsInt32(), "overflows");
            VirtualClock pre = VirtualClock.fromRfc3339("1969-12-31T23:59:59Z");
            eq(-1L, pre.unixTimestamp(), "negative timestamp");
            eq("1969-12-31T23:59:59Z", pre.instant().toString(), "negative instant");
        });

        test("environment protocol builds a clock", () -> {
            Map<String, String> env = new HashMap<>();
            env.put("TIMEFAULT_WALL_TIME", "2027-01-01T00:30:00+00:00");
            env.put("TIMEFAULT_MONOTONIC_NS", "3600000000000");
            env.put("TIMEFAULT_TIMEZONE", "Europe/Berlin");
            VirtualClock c = VirtualClock.fromEnvironment(env);
            eq("2027-01-01T01:30+01:00", ZonedDateTime.now(c).toOffsetDateTime().toString(), "local");
            eq(3600_000_000_000L, c.monotonicNanos(), "monotonic");
            eq(null, VirtualClock.fromEnvironment(new HashMap<>()), "absent env");
        });

        test("audit history records every mutation", () -> {
            VirtualClock c = VirtualClock.fromRfc3339("2027-01-01T00:00:00Z");
            c.advanceSeconds(1);
            c.rewindWall(500_000_000L);
            eq(2, c.history().size(), "history size");
            eq("advance", c.history().get(0).kind(), "first kind");
            eq("rewind", c.history().get(1).kind(), "second kind");
        });

        System.out.println();
        System.out.println(passed + " passed, " + failures.size() + " failed");
        if (!failures.isEmpty()) {
            System.exit(1);
        }
    }
}
