/**
 * ESM loader hook that redirects `node:timers/promises` to the virtual
 * implementation backed by timefault-node's active clock.
 *
 * Usage (Node.js >= 22.15, which provides `module.registerHooks`):
 *   node --import timefault-node/register app.mjs
 *
 * When `TIMEFAULT_WALL_TIME` is set (inside `timefault run -- node ...`), a
 * virtual clock is installed automatically and patched globals (`Date`,
 * timers, `performance.now`, `process.hrtime`) plus `timers/promises` all use
 * it. Otherwise call `installVirtualClock(clock)` yourself.
 */

import module from "node:module";
import { installVirtualClock } from "./index.js";

const shimUrl = new URL("./timers-promises.js", import.meta.url).href;

let registered = false;

export function register() {
  if (registered) return;
  if (typeof module.registerHooks !== "function") {
    throw new Error(
      "timefault-node/register requires module.registerHooks (Node.js >= 22.15); import timefault-node/timers/promises manually on older versions",
    );
  }
  module.registerHooks({
    resolve(specifier, context, nextResolve) {
      if (specifier === "node:timers/promises" || specifier === "timers/promises") {
        return { url: shimUrl, shortCircuit: true, format: "module" };
      }
      return nextResolve(specifier, context);
    },
  });
  registered = true;
}

register();

let autoInstalled = null;
if (process.env.TIMEFAULT_WALL_TIME) {
  try {
    autoInstalled = installVirtualClock();
  } catch {
    autoInstalled = null;
  }
}

export function getInstalledClock() {
  return autoInstalled?.clock ?? null;
}

export function uninstall() {
  autoInstalled?.uninstall();
  autoInstalled = null;
}
