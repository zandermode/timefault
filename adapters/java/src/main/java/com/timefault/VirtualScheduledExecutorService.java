package com.timefault;

import java.util.ArrayList;
import java.util.Collection;
import java.util.List;
import java.util.Map;
import java.util.concurrent.Callable;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.Delayed;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Future;
import java.util.concurrent.FutureTask;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.ScheduledFuture;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;
import java.util.concurrent.atomic.AtomicLong;

/**
 * A deterministic {@link ScheduledExecutorService} driven by a
 * {@link VirtualClock}.
 *
 * <p>Tasks are not run by real threads: they execute synchronously on the
 * thread that advances the virtual clock, at their exact virtual due instants.
 * Immediate tasks ({@code execute}, {@code submit}) run inline on the calling
 * thread. This makes scheduled work deterministic in tests without real
 * sleeps or scheduler threads.
 *
 * <p>Usage:
 * <pre>{@code
 * VirtualClock clock = VirtualClock.fromRfc3339("2027-01-01T00:00:00Z");
 * ScheduledExecutorService pool = new VirtualScheduledExecutorService(clock);
 * pool.schedule(() -> System.out.println("tick"), 5, TimeUnit.SECONDS);
 * clock.advanceSeconds(5); // prints "tick"
 * }</pre>
 *
 * <p>Honest limitations: this is an explicit alternative to
 * {@code Executors.newScheduledThreadPool}; it does not intercept
 * {@code CompletableFuture.delayedExecutor}, {@code CompletableFuture.delayed}
 * or third-party schedulers.
 */
public final class VirtualScheduledExecutorService implements ScheduledExecutorService {
    private final VirtualClock clock;
    private final AtomicLong ids = new AtomicLong();
    private final Map<Long, Task<?>> tasks = new ConcurrentHashMap<>();
    private final Object lifecycle = new Object();
    private volatile boolean shutdown = false;

    public VirtualScheduledExecutorService(VirtualClock clock) {
        if (clock == null) throw new IllegalArgumentException("clock is required");
        this.clock = clock;
    }

    private void ensureOpen() {
        if (shutdown) throw new RejectedExecutionException("virtual executor is shut down");
    }

    private long nextId() {
        return ids.incrementAndGet();
    }

    private <T> Task<T> createTask(Callable<T> callable, long delayNs, long periodNs,
                                   boolean fixedRate, boolean fixedDelay) {
        long id = nextId();
        Task<T> task = new Task<>(id, callable, periodNs, fixedRate, fixedDelay);
        tasks.put(id, task);
        task.arm(Math.max(0L, delayNs));
        return task;
    }

    @Override
    public ScheduledFuture<?> schedule(Runnable command, long delay, TimeUnit unit) {
        if (command == null || unit == null) throw new NullPointerException();
        ensureOpen();
        return createTask(() -> {
            command.run();
            return null;
        }, unit.toNanos(delay), 0L, false, false);
    }

    @Override
    public <V> ScheduledFuture<V> schedule(Callable<V> callable, long delay, TimeUnit unit) {
        if (callable == null || unit == null) throw new NullPointerException();
        ensureOpen();
        return createTask(callable, unit.toNanos(delay), 0L, false, false);
    }

    @Override
    public ScheduledFuture<?> scheduleAtFixedRate(Runnable command, long initialDelay,
                                                  long period, TimeUnit unit) {
        if (command == null || unit == null) throw new NullPointerException();
        if (period <= 0) throw new IllegalArgumentException("period must be > 0");
        ensureOpen();
        return createTask(() -> {
            command.run();
            return null;
        }, unit.toNanos(initialDelay), unit.toNanos(period), true, false);
    }

    @Override
    public ScheduledFuture<?> scheduleWithFixedDelay(Runnable command, long initialDelay,
                                                     long delay, TimeUnit unit) {
        if (command == null || unit == null) throw new NullPointerException();
        if (delay <= 0) throw new IllegalArgumentException("delay must be > 0");
        ensureOpen();
        return createTask(() -> {
            command.run();
            return null;
        }, unit.toNanos(initialDelay), unit.toNanos(delay), false, true);
    }

    @Override
    public void execute(Runnable command) {
        if (command == null) throw new NullPointerException();
        ensureOpen();
        command.run();
    }

    @Override
    public <T> Future<T> submit(Callable<T> task) {
        if (task == null) throw new NullPointerException();
        ensureOpen();
        FutureTask<T> future = new FutureTask<>(task);
        future.run();
        return future;
    }

    @Override
    public <T> Future<T> submit(Runnable task, T result) {
        if (task == null) throw new NullPointerException();
        ensureOpen();
        FutureTask<T> future = new FutureTask<>(task, result);
        future.run();
        return future;
    }

    @Override
    public Future<?> submit(Runnable task) {
        return submit(task, null);
    }

    @Override
    public <T> List<Future<T>> invokeAll(Collection<? extends Callable<T>> callables) {
        if (callables == null) throw new NullPointerException();
        ensureOpen();
        List<Future<T>> out = new ArrayList<>();
        for (Callable<T> c : callables) out.add(submit(c));
        return out;
    }

    @Override
    public <T> List<Future<T>> invokeAll(Collection<? extends Callable<T>> callables,
                                         long timeout, TimeUnit unit) {
        if (callables == null || unit == null) throw new NullPointerException();
        ensureOpen();
        // Tasks run inline, so by the time invokeAll returns they are complete;
        // the timeout is therefore only validated, never exceeded.
        if (unit.toNanos(timeout) < 0) throw new IllegalArgumentException("timeout must be >= 0");
        return invokeAll(callables);
    }

    @Override
    public <T> T invokeAny(Collection<? extends Callable<T>> callables)
            throws InterruptedException, ExecutionException {
        if (callables == null) throw new NullPointerException();
        ensureOpen();
        Throwable last = null;
        for (Callable<T> c : callables) {
            try {
                return c.call();
            } catch (Throwable t) {
                last = t;
            }
        }
        throw new ExecutionException(last == null ? new IllegalStateException("no tasks") : last);
    }

    @Override
    public <T> T invokeAny(Collection<? extends Callable<T>> callables, long timeout, TimeUnit unit)
            throws InterruptedException, ExecutionException, TimeoutException {
        return invokeAny(callables);
    }

    @Override
    public void shutdown() {
        synchronized (lifecycle) {
            shutdown = true;
            lifecycle.notifyAll();
        }
    }

    @Override
    public List<Runnable> shutdownNow() {
        synchronized (lifecycle) {
            shutdown = true;
            lifecycle.notifyAll();
        }
        for (Task<?> task : tasks.values()) {
            task.cancel(false);
        }
        return new ArrayList<>();
    }

    @Override
    public boolean isShutdown() {
        return shutdown;
    }

    @Override
    public boolean isTerminated() {
        return shutdown && tasks.isEmpty();
    }

    @Override
    public boolean awaitTermination(long timeout, TimeUnit unit) throws InterruptedException {
        long deadline = System.nanoTime() + unit.toNanos(timeout);
        synchronized (lifecycle) {
            while (!isTerminated()) {
                long remaining = deadline - System.nanoTime();
                if (remaining <= 0) return false;
                TimeUnit.NANOSECONDS.timedWait(lifecycle, remaining);
            }
            return true;
        }
    }

    private void remove(Task<?> task) {
        tasks.remove(task.id, task);
        synchronized (lifecycle) {
            lifecycle.notifyAll();
        }
    }

    /** One scheduled task. All mutable state is guarded by {@code this}. */
    private final class Task<T> implements ScheduledFuture<T>, Runnable {
        final long id;
        final Callable<T> callable;
        final long periodNs;
        final boolean fixedRate;
        final boolean fixedDelay;
        private long dueMonoNs;
        private long timerId;
        private boolean hasTimer = false;
        private boolean cancelled = false;
        private boolean done = false;
        private T result;
        private Throwable failure;

        Task(long id, Callable<T> callable, long periodNs, boolean fixedRate, boolean fixedDelay) {
            this.id = id;
            this.callable = callable;
            this.periodNs = periodNs;
            this.fixedRate = fixedRate;
            this.fixedDelay = fixedDelay;
        }

        synchronized void arm(long delayNs) {
            if (cancelled || done) return;
            dueMonoNs = Math.addExact(clock.monotonicNanos(), delayNs);
            hasTimer = true;
            timerId = clock.scheduleAfter(delayNs, this);
        }

        @Override
        public void run() {
            boolean periodic;
            synchronized (this) {
                if (cancelled || done) return;
                hasTimer = false;
                periodic = periodNs > 0;
                if (periodic && fixedRate) {
                    // Fixed rate: next due instant is anchored to the schedule,
                    // not to when this run happens to execute.
                    long now = clock.monotonicNanos();
                    long next = Math.addExact(dueMonoNs, periodNs);
                    long delay = Math.max(0L, next - now);
                    dueMonoNs = next;
                    timerId = clock.scheduleAfter(delay, this);
                    hasTimer = true;
                }
            }
            T value = null;
            Throwable error = null;
            try {
                value = callable.call();
            } catch (Throwable t) {
                error = t;
            }
            boolean finished = false;
            synchronized (this) {
                if (error != null) {
                    failure = error;
                    cancelled = true;
                    done = true;
                    if (hasTimer) {
                        clock.cancelTimer(timerId);
                        hasTimer = false;
                    }
                    finished = true;
                } else if (!periodic) {
                    result = value;
                    done = true;
                    finished = true;
                } else if (fixedDelay && !cancelled) {
                    // Fixed delay: the next run starts periodNs after this one
                    // completes (the task may have advanced virtual time).
                    long now = clock.monotonicNanos();
                    dueMonoNs = Math.addExact(now, periodNs);
                    timerId = clock.scheduleAfter(periodNs, this);
                    hasTimer = true;
                }
                notifyAll();
            }
            if (finished) remove(this);
        }

        @Override
        public synchronized boolean cancel(boolean mayInterruptIfRunning) {
            if (done || cancelled) return false;
            cancelled = true;
            done = true;
            if (hasTimer) {
                clock.cancelTimer(timerId);
                hasTimer = false;
            }
            notifyAll();
            remove(this);
            return true;
        }

        @Override
        public synchronized boolean isCancelled() {
            return cancelled;
        }

        @Override
        public synchronized boolean isDone() {
            return done;
        }

        @Override
        public synchronized T get() throws InterruptedException, ExecutionException {
            while (!done) {
                wait();
            }
            return report();
        }

        @Override
        public synchronized T get(long timeout, TimeUnit unit)
                throws InterruptedException, ExecutionException, TimeoutException {
            long deadline = System.nanoTime() + unit.toNanos(timeout);
            while (!done) {
                long remaining = deadline - System.nanoTime();
                if (remaining <= 0) throw new TimeoutException();
                TimeUnit.NANOSECONDS.timedWait(this, remaining);
            }
            return report();
        }

        private T report() throws ExecutionException {
            if (failure != null) throw new ExecutionException(failure);
            if (cancelled) throw new java.util.concurrent.CancellationException();
            return result;
        }

        @Override
        public synchronized long getDelay(TimeUnit unit) {
            long remaining = dueMonoNs - clock.monotonicNanos();
            return unit.convert(remaining, TimeUnit.NANOSECONDS);
        }

        @Override
        public int compareTo(Delayed other) {
            if (other == this) return 0;
            long otherDue = other instanceof Task<?> t ? t.dueMonoSnapshot() : 0L;
            return Long.compare(dueMonoSnapshot(), otherDue);
        }

        synchronized long dueMonoSnapshot() {
            return dueMonoNs;
        }
    }
}
