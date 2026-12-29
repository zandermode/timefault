/**
 * Virtual `node:timers/promises` backed by the active timefault-node clock.
 *
 * Load it via the loader hook:
 *   node --import timefault-node/register app.mjs
 * or import it directly after calling `installVirtualClock()`.
 */

import { activeClockOrNull } from "./index.js";

function requireClock() {
  const clock = activeClockOrNull();
  if (!clock) {
    throw new Error(
      "timefault-node: no virtual clock is installed; call installVirtualClock() (or run with --import timefault-node/register and TIMEFAULT_WALL_TIME) first",
    );
  }
  return clock;
}

function abortError() {
  const err = new Error("The operation was aborted");
  err.name = "AbortError";
  err.code = "ABORT_ERR";
  return err;
}

export function setTimeout(delay = 1, value, options = {}) {
  const clock = requireClock();
  const { signal } = options;
  return new Promise((resolve, reject) => {
    if (signal?.aborted) {
      reject(abortError());
      return;
    }
    let id = null;
    const onAbort = () => {
      if (id !== null) clock.clearTimer(id);
      reject(abortError());
    };
    if (signal) signal.addEventListener("abort", onAbort, { once: true });
    id = clock.scheduleTimeout(() => {
      if (signal) signal.removeEventListener("abort", onAbort);
      resolve(value);
    }, delay);
  });
}

export function setImmediate(value, options = {}) {
  const clock = requireClock();
  const { signal } = options;
  return new Promise((resolve, reject) => {
    if (signal?.aborted) {
      reject(abortError());
      return;
    }
    let id = null;
    const onAbort = () => {
      if (id !== null) clock.clearTimer(id);
      reject(abortError());
    };
    if (signal) signal.addEventListener("abort", onAbort, { once: true });
    id = clock.scheduleImmediate(() => {
      if (signal) signal.removeEventListener("abort", onAbort);
      resolve(value);
    });
  });
}

export function setInterval(delay = 1, value, options = {}) {
  const clock = requireClock();
  const { signal } = options;
  const queue = [];
  let waiter = null;
  let done = false;
  let error = null;
  let timerId = null;

  const settleWaiter = () => {
    if (!waiter) return;
    const w = waiter;
    waiter = null;
    if (error) w.reject(error);
    else if (queue.length > 0) w.resolve({ value: queue.shift(), done: false });
    else if (done) w.resolve({ value: undefined, done: true });
    else waiter = w;
  };

  const stop = (err = null) => {
    if (done) return;
    done = true;
    if (err && !error) error = err;
    if (timerId !== null) {
      clock.clearTimer(timerId);
      timerId = null;
    }
    if (signal) signal.removeEventListener("abort", onAbort);
    settleWaiter();
  };

  const onAbort = () => stop(abortError());

  if (signal?.aborted) {
    stop(abortError());
  } else {
    if (signal) signal.addEventListener("abort", onAbort, { once: true });
    timerId = clock.scheduleInterval(() => {
      if (done) return;
      if (waiter) {
        const w = waiter;
        waiter = null;
        w.resolve({ value, done: false });
      } else {
        queue.push(value);
      }
    }, delay);
  }

  return {
    [Symbol.asyncIterator]() {
      return this;
    },
    next() {
      if (error) {
        const err = error;
        error = null;
        return Promise.reject(err);
      }
      if (queue.length > 0) {
        return Promise.resolve({ value: queue.shift(), done: false });
      }
      if (done) {
        return Promise.resolve({ value: undefined, done: true });
      }
      return new Promise((resolve, reject) => {
        waiter = { resolve, reject };
      });
    },
    return() {
      stop();
      return Promise.resolve({ value: undefined, done: true });
    },
    throw(err) {
      stop();
      return Promise.reject(err);
    },
    async [Symbol.asyncDispose]() {
      stop();
    },
  };
}

export const scheduler = {
  wait(delay = 1, options = {}) {
    return setTimeout(delay, undefined, options);
  },
  yield() {
    return setImmediate(undefined);
  },
};

export default {
  setTimeout,
  setInterval,
  setImmediate,
  scheduler,
};
