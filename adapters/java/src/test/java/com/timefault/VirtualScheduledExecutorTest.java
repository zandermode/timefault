package com.timefault;

import java.time.Instant;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.Callable;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.ScheduledFuture;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;

/** Dependency-free tests for {@link VirtualScheduledExecutorService}. */
public final class VirtualScheduledExecutorTest {
    private static int passed = 0;
    private static int failed = 0;

    private static void check(boolean cond, String message) {
        if (!cond) throw new AssertionError(message);
    }

    private static void test(String name, Runnable body) {
        try {
            body.run();
            passed++;
            System.out.println("ok   - " + name);
        } catch (Throwable t) {
            failed++;
            System.out.println("FAIL - " + name + ": " + t);
        }
    }

    public static void main(String[] args) throws Exception {
        test("schedule fires at exact virtual due instant", () -> {
            VirtualClock clock = VirtualClock.fromRfc3339("2027-01-01T00:00:00Z");
            ScheduledExecutorService pool = new VirtualScheduledExecutorService(clock);
            List<Instant> fired = new ArrayList<>();
            ScheduledFuture<?> f = pool.schedule(() -> fired.add(clock.instant()), 5, TimeUnit.SECONDS);
            clock.advanceSeconds(4.999);
            check(fired.isEmpty(), "fired early");
            check(!f.isDone(), "future done early");
            check(f.getDelay(TimeUnit.MILLISECONDS) == 1, "getDelay should be 1ms, got " + f.getDelay(TimeUnit.MILLISECONDS));
            clock.advanceSeconds(0.001);
            check(fired.size() == 1, "expected one fire, got " + fired.size());
            check(fired.get(0).equals(Instant.parse("2027-01-01T00:00:05Z")), "wrong fire instant " + fired.get(0));
            check(f.isDone() && !f.isCancelled(), "future should be done");
            pool.shutdown();
        });

        test("callable schedule returns result and propagates exceptions", () -> {
            VirtualClock clock = VirtualClock.fromRfc3339("2027-01-01T00:00:00Z");
            ScheduledExecutorService pool = new VirtualScheduledExecutorService(clock);
            ScheduledFuture<Integer> ok = pool.schedule(() -> 42, 1, TimeUnit.SECONDS);
            ScheduledFuture<Integer> bad = pool.schedule((Callable<Integer>) () -> {
                throw new IllegalStateException("boom");
            }, 1, TimeUnit.SECONDS);
            clock.advanceSeconds(1);
            try {
                check(ok.get() == 42, "wrong result");
            } catch (Exception e) {
                throw new AssertionError(e);
            }
            try {
                bad.get();
                throw new AssertionError("expected ExecutionException");
            } catch (ExecutionException e) {
                check(e.getCause() instanceof IllegalStateException, "wrong cause " + e.getCause());
            } catch (Exception e) {
                throw new AssertionError(e);
            }
        });

        test("cancel prevents execution", () -> {
            VirtualClock clock = VirtualClock.fromRfc3339("2027-01-01T00:00:00Z");
            ScheduledExecutorService pool = new VirtualScheduledExecutorService(clock);
            AtomicInteger count = new AtomicInteger();
            ScheduledFuture<?> f = pool.schedule(count::incrementAndGet, 10, TimeUnit.SECONDS);
            check(f.cancel(false), "cancel should return true");
            check(f.isCancelled(), "isCancelled");
            check(!f.cancel(false), "second cancel should return false");
            clock.advanceSeconds(30);
            check(count.get() == 0, "cancelled task ran");
            check(clock.pendingTimers() == 0, "timer not removed");
        });

        test("scheduleAtFixedRate repeats on virtual time until cancelled", () -> {
            VirtualClock clock = VirtualClock.fromRfc3339("2027-01-01T00:00:00Z");
            ScheduledExecutorService pool = new VirtualScheduledExecutorService(clock);
            List<String> stamps = new ArrayList<>();
            ScheduledFuture<?> f = pool.scheduleAtFixedRate(
                    () -> stamps.add(clock.instant().toString()), 1, 2, TimeUnit.SECONDS);
            clock.advanceSeconds(5);
            check(stamps.equals(List.of(
                    "2027-01-01T00:00:01Z", "2027-01-01T00:00:03Z", "2027-01-01T00:00:05Z")),
                    "unexpected stamps " + stamps);
            check(f.cancel(false), "cancel periodic");
            clock.advanceSeconds(10);
            check(stamps.size() == 3, "periodic task kept running after cancel: " + stamps);
        });

        test("scheduleWithFixedDelay repeats relative to completion", () -> {
            VirtualClock clock = VirtualClock.fromRfc3339("2027-01-01T00:00:00Z");
            ScheduledExecutorService pool = new VirtualScheduledExecutorService(clock);
            List<String> stamps = new ArrayList<>();
            ScheduledFuture<?> f = pool.scheduleWithFixedDelay(() -> {
                stamps.add(clock.instant().toString());
                clock.advanceSeconds(1); // simulated work advances virtual time
            }, 1, 3, TimeUnit.SECONDS);
            clock.advanceSeconds(10);
            // fires at 1s, then 1s work -> next due 1+3=5s; 5s + 1s work -> 9s; 9s+1s work -> next 13s
            check(stamps.equals(List.of(
                    "2027-01-01T00:00:01Z", "2027-01-01T00:00:05Z", "2027-01-01T00:00:09Z")),
                    "unexpected stamps " + stamps);
            f.cancel(false);
        });

        test("immediate execute and submit run inline", () -> {
            VirtualClock clock = VirtualClock.fromRfc3339("2027-01-01T00:00:00Z");
            ScheduledExecutorService pool = new VirtualScheduledExecutorService(clock);
            AtomicInteger ran = new AtomicInteger();
            pool.execute(ran::incrementAndGet);
            check(ran.get() == 1, "execute did not run");
            try {
                check(pool.submit(() -> "x").get().equals("x"), "submit result");
                check(pool.submit(ran::incrementAndGet, "r").get().equals("r"), "submit runnable result");
            } catch (Exception e) {
                throw new AssertionError(e);
            }
            check(ran.get() == 2, "submit runnable did not run");
            try {
                pool.invokeAll(List.of(() -> 1, () -> 2));
            } catch (InterruptedException e) {
                throw new AssertionError(e);
            }
        });

        test("shutdown rejects new tasks and terminates", () -> {
            VirtualClock clock = VirtualClock.fromRfc3339("2027-01-01T00:00:00Z");
            ScheduledExecutorService pool = new VirtualScheduledExecutorService(clock);
            AtomicInteger count = new AtomicInteger();
            pool.schedule(count::incrementAndGet, 5, TimeUnit.SECONDS);
            pool.shutdown();
            check(pool.isShutdown(), "isShutdown");
            check(!pool.isTerminated(), "not terminated while task pending");
            try {
                pool.execute(() -> { });
                throw new AssertionError("expected RejectedExecutionException");
            } catch (RejectedExecutionException expected) {
                // expected
            }
            clock.advanceSeconds(5);
            check(count.get() == 1, "scheduled task should still run after shutdown");
            check(pool.isTerminated(), "terminated after task finished");
        });

        test("shutdownNow cancels pending tasks", () -> {
            VirtualClock clock = VirtualClock.fromRfc3339("2027-01-01T00:00:00Z");
            ScheduledExecutorService pool = new VirtualScheduledExecutorService(clock);
            AtomicInteger count = new AtomicInteger();
            pool.schedule(count::incrementAndGet, 5, TimeUnit.SECONDS);
            pool.shutdownNow();
            clock.advanceSeconds(10);
            check(count.get() == 0, "task ran after shutdownNow");
            check(pool.isTerminated(), "terminated after shutdownNow");
            try {
                check(pool.awaitTermination(1, TimeUnit.MILLISECONDS), "awaitTermination");
            } catch (InterruptedException e) {
                throw new AssertionError(e);
            }
        });

        test("fixed rate reschedules even when task throws once", () -> {
            VirtualClock clock = VirtualClock.fromRfc3339("2027-01-01T00:00:00Z");
            ScheduledExecutorService pool = new VirtualScheduledExecutorService(clock);
            AtomicInteger runs = new AtomicInteger();
            ScheduledFuture<?> f = pool.scheduleAtFixedRate(() -> {
                if (runs.incrementAndGet() == 2) throw new RuntimeException("boom");
            }, 1, 1, TimeUnit.SECONDS);
            clock.advanceSeconds(3);
            check(runs.get() == 2, "expected 2 runs before failure, got " + runs.get());
            check(f.isDone() && f.isCancelled(), "future should be cancelled after exception");
            clock.advanceSeconds(5);
            check(runs.get() == 2, "task kept running after exception");
        });

        test("cancel from inside task stops periodic schedule", () -> {
            VirtualClock clock = VirtualClock.fromRfc3339("2027-01-01T00:00:00Z");
            ScheduledExecutorService pool = new VirtualScheduledExecutorService(clock);
            AtomicInteger runs = new AtomicInteger();
            ScheduledFuture<?>[] holder = new ScheduledFuture<?>[1];
            holder[0] = pool.scheduleAtFixedRate(() -> {
                if (runs.incrementAndGet() == 2) holder[0].cancel(false);
            }, 1, 1, TimeUnit.SECONDS);
            clock.advanceSeconds(10);
            check(runs.get() == 2, "expected exactly 2 runs, got " + runs.get());
            check(clock.pendingTimers() == 0, "timer leaked: " + clock.pendingTimers());
        });

        test("period validation", () -> {
            VirtualClock clock = VirtualClock.fromRfc3339("2027-01-01T00:00:00Z");
            ScheduledExecutorService pool = new VirtualScheduledExecutorService(clock);
            try {
                pool.scheduleAtFixedRate(() -> { }, 0, 0, TimeUnit.SECONDS);
                throw new AssertionError("expected IllegalArgumentException");
            } catch (IllegalArgumentException expected) {
                // expected
            }
            try {
                pool.scheduleWithFixedDelay(() -> { }, 0, -1, TimeUnit.SECONDS);
                throw new AssertionError("expected IllegalArgumentException");
            } catch (IllegalArgumentException expected) {
                // expected
            }
        });

        System.out.println();
        System.out.println(passed + " passed, " + failed + " failed");
        if (failed > 0) System.exit(1);
    }
}
