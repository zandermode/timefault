package com.timefault;

import java.time.Clock;
import java.time.Instant;
import java.time.OffsetDateTime;
import java.time.ZoneId;
import java.time.ZoneOffset;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.List;
import java.util.Map;
import java.util.PriorityQueue;
import java.util.concurrent.atomic.AtomicLong;

/**
 * Deterministic virtual clock with independent wall and monotonic domains.
 *
 * <p>Wall-clock rollback actions ({@link #rewindWall}, {@link #setWall},
 * negative {@link #jumpWall}) never move the monotonic clock backwards.
 * Timers are bound to the monotonic domain and fire at their exact due
 * instants during {@link #advance} / {@link #advanceMonotonic} / {@link #tick}.
 *
 * <p>The host clock is never modified. Use {@code VirtualClock} via dependency
 * injection ({@code Clock} is the JDK abstraction) or pass it to code that
 * accepts a {@link Clock}.
 */
public final class VirtualClock extends Clock {
    public static final long NS_PER_SECOND = 1_000_000_000L;
    private static final AtomicLong SEQ = new AtomicLong();

    /** One audit entry describing a clock mutation. */
    public record Event(long seq, String kind, Instant wallBefore, Instant wallAfter,
                        long monotonicBeforeNs, long monotonicAfterNs) {}

    private static final class VirtualTimer {
        final long id;
        final long dueMonoNs;
        final long periodNs; // 0 for one-shot
        final Runnable task;

        VirtualTimer(long id, long dueMonoNs, long periodNs, Runnable task) {
            this.id = id;
            this.dueMonoNs = dueMonoNs;
            this.periodNs = periodNs;
            this.task = task;
        }
    }

    private long wallNs;
    private long monoNs;
    private double rate = 1.0;
    private int driftPpm = 0;
    private boolean frozen = false;
    private long eventSeq = 0;
    private final List<Event> history = new ArrayList<>();
    private final PriorityQueue<VirtualTimer> timers =
            new PriorityQueue<>(Comparator.comparingLong((VirtualTimer t) -> t.dueMonoNs).thenComparingLong(t -> t.id));
    private final AtomicLong nextTimerId = new AtomicLong(1);
    private ZoneId zone;

    public VirtualClock(Instant start) {
        this(start, 0L, ZoneOffset.UTC);
    }

    public VirtualClock(Instant start, long monotonicStartNs, ZoneId zone) {
        if (start == null) throw new IllegalArgumentException("start instant is required");
        if (monotonicStartNs < 0) throw new IllegalArgumentException("monotonicStartNs must be >= 0");
        this.wallNs = toNanos(start);
        this.monoNs = monotonicStartNs;
        this.zone = zone == null ? ZoneOffset.UTC : zone;
    }

    public static VirtualClock fromRfc3339(String instant) {
        return new VirtualClock(parseInstant(instant));
    }

    /** Build a clock from the TIMEFAULT_* environment set by the runner, or null. */
    public static VirtualClock fromEnvironment(Map<String, String> env) {
        String wall = env.get("TIMEFAULT_WALL_TIME");
        if (wall == null || wall.isEmpty()) return null;
        long mono = Long.parseLong(env.getOrDefault("TIMEFAULT_MONOTONIC_NS", "0"));
        String tz = env.getOrDefault("TIMEFAULT_TIMEZONE", "UTC");
        return new VirtualClock(parseInstant(wall), mono, ZoneId.of(tz));
    }

    public static VirtualClock fromEnvironment() {
        return fromEnvironment(System.getenv());
    }

    static Instant parseInstant(String value) {
        String text = value.trim();
        return OffsetDateTime.parse(text).toInstant();
    }

    static long toNanos(Instant instant) {
        return Math.addExact(Math.multiplyExact(instant.getEpochSecond(), NS_PER_SECOND), instant.getNano());
    }

    static Instant fromNanos(long nanos) {
        long secs = Math.floorDiv(nanos, NS_PER_SECOND);
        long rem = Math.floorMod(nanos, NS_PER_SECOND);
        return Instant.ofEpochSecond(secs, rem);
    }

    // ---- Clock (java.time.Clock) -------------------------------------------

    @Override
    public synchronized ZoneId getZone() {
        return zone;
    }

    @Override
    public Clock withZone(ZoneId newZone) {
        VirtualClock self = this;
        return new Clock() {
            @Override
            public ZoneId getZone() {
                return newZone;
            }

            @Override
            public Clock withZone(ZoneId z) {
                return self.withZone(z);
            }

            @Override
            public Instant instant() {
                return self.instant();
            }

            @Override
            public long millis() {
                return self.millis();
            }
        };
    }

    @Override
    public synchronized Instant instant() {
        return fromNanos(wallNs);
    }

    @Override
    public synchronized long millis() {
        return Math.floorDiv(wallNs, 1_000_000L);
    }

    // ---- readers ------------------------------------------------------------

    public synchronized long wallUnixNanos() {
        return wallNs;
    }

    public synchronized long monotonicNanos() {
        return monoNs;
    }

    public synchronized double monotonicSeconds() {
        return monoNs / 1e9;
    }

    public synchronized boolean isFrozen() {
        return frozen;
    }

    public synchronized double rate() {
        return rate;
    }

    public synchronized int driftPpm() {
        return driftPpm;
    }

    public synchronized int pendingTimers() {
        return timers.size();
    }

    public synchronized List<Event> history() {
        return List.copyOf(history);
    }

    public synchronized long unixTimestamp() {
        return Math.floorDiv(wallNs, NS_PER_SECOND);
    }

    public synchronized boolean fitsInt32() {
        long ts = unixTimestamp();
        return ts >= Integer.MIN_VALUE && ts <= Integer.MAX_VALUE;
    }

    public synchronized boolean overflowsInt32() {
        return !fitsInt32();
    }

    // ---- mutations ----------------------------------------------------------

    private void record(String kind, long wallBefore, long monoBefore) {
        eventSeq += 1;
        history.add(new Event(eventSeq, kind, fromNanos(wallBefore), fromNanos(wallNs), monoBefore, monoNs));
    }

    /** Advance real time: wall and monotonic move together; timers fire at due instants. */
    public synchronized void advance(long durationNs) {
        if (durationNs < 0) throw new IllegalArgumentException("advance duration must not be negative; use rewindWall");
        long wb = wallNs, mb = monoNs;
        stepTo(Math.addExact(monoNs, durationNs), true);
        record("advance", wb, mb);
    }

    public void advanceSeconds(double seconds) {
        advance(Math.round(seconds * NS_PER_SECOND));
    }

    /** Move wall time backwards. Monotonic time and timers are untouched. */
    public synchronized void rewindWall(long durationNs) {
        if (durationNs < 0) throw new IllegalArgumentException("rewind duration must not be negative");
        long wb = wallNs, mb = monoNs;
        wallNs = Math.subtractExact(wallNs, durationNs);
        record("rewind", wb, mb);
    }

    public synchronized void setWall(Instant instant) {
        long wb = wallNs, mb = monoNs;
        wallNs = toNanos(instant);
        record("set", wb, mb);
    }

    public synchronized void jumpWall(long signedDurationNs) {
        long wb = wallNs, mb = monoNs;
        wallNs = Math.addExact(wallNs, signedDurationNs);
        record("jump", wb, mb);
    }

    public synchronized void advanceMonotonic(long durationNs) {
        if (durationNs < 0) throw new IllegalArgumentException("monotonic advance must not be negative");
        long wb = wallNs, mb = monoNs;
        stepTo(Math.addExact(monoNs, durationNs), false);
        record("advance_monotonic", wb, mb);
    }

    public synchronized void freeze() {
        long wb = wallNs, mb = monoNs;
        frozen = true;
        record("freeze", wb, mb);
    }

    public synchronized void unfreeze() {
        long wb = wallNs, mb = monoNs;
        frozen = false;
        record("unfreeze", wb, mb);
    }

    public synchronized void setRate(double newRate) {
        if (Double.isNaN(newRate) || Double.isInfinite(newRate) || newRate < 0) {
            throw new IllegalArgumentException("rate must be a finite number >= 0");
        }
        long wb = wallNs, mb = monoNs;
        rate = newRate;
        record("rate", wb, mb);
    }

    public synchronized void setDriftPpm(int ppm) {
        if (ppm < -999_999 || ppm > 1_000_000) {
            throw new IllegalArgumentException("drift_ppm must be within -999999..=1000000");
        }
        long wb = wallNs, mb = monoNs;
        driftPpm = ppm;
        record("drift", wb, mb);
    }

    /** Let {@code realSeconds} of host time elapse, scaled by rate + drift; skipped if frozen. */
    public synchronized void tick(double realSeconds) {
        if (realSeconds < 0) throw new IllegalArgumentException("realSeconds must not be negative");
        if (frozen) return;
        long wb = wallNs, mb = monoNs;
        double effective = Math.max(rate + driftPpm / 1_000_000.0, 0.0);
        long delta = Math.round(realSeconds * NS_PER_SECOND * effective);
        stepTo(Math.addExact(monoNs, delta), true);
        record("tick", wb, mb);
    }

    /** Virtual sleep: advances the clock instead of blocking the thread. */
    public void sleepSeconds(double seconds) {
        if (seconds < 0) throw new IllegalArgumentException("sleep length must not be negative");
        tick(seconds);
    }

    // ---- virtual timers (monotonic domain) ---------------------------------

    /** Schedule a one-shot task after {@code delayNs} of monotonic virtual time. */
    public synchronized long scheduleAfter(long delayNs, Runnable task) {
        if (delayNs < 0) throw new IllegalArgumentException("delayNs must not be negative");
        long id = nextTimerId.getAndIncrement();
        timers.add(new VirtualTimer(id, Math.addExact(monoNs, delayNs), 0L, task));
        return id;
    }

    /** Schedule a repeating task every {@code periodNs} of monotonic virtual time. */
    public synchronized long scheduleEvery(long periodNs, Runnable task) {
        if (periodNs <= 0) throw new IllegalArgumentException("periodNs must be > 0");
        long id = nextTimerId.getAndIncrement();
        timers.add(new VirtualTimer(id, Math.addExact(monoNs, periodNs), periodNs, task));
        return id;
    }

    public synchronized boolean cancelTimer(long id) {
        return timers.removeIf(t -> t.id == id);
    }

    /**
     * Move the monotonic clock to {@code targetMonoNs} (and wall time by the
     * same delta when {@code moveWall}), firing timers at their exact due
     * instants in (due, id) order.
     */
    private void stepTo(long targetMonoNs, boolean moveWall) {
        int guard = 0;
        while (true) {
            VirtualTimer next = timers.peek();
            if (next == null || next.dueMonoNs > targetMonoNs) break;
            if (++guard > 1_000_000) throw new IllegalStateException("timer loop exceeded 1,000,000 iterations");
            timers.poll();
            if (next.dueMonoNs > monoNs) {
                long step = next.dueMonoNs - monoNs;
                monoNs = next.dueMonoNs;
                if (moveWall) wallNs = Math.addExact(wallNs, step);
            }
            if (next.periodNs > 0) {
                timers.add(new VirtualTimer(next.id, Math.addExact(next.dueMonoNs, next.periodNs), next.periodNs, next.task));
            }
            next.task.run();
        }
        if (targetMonoNs > monoNs) {
            long step = targetMonoNs - monoNs;
            monoNs = targetMonoNs;
            if (moveWall) wallNs = Math.addExact(wallNs, step);
        }
    }
}
