import test from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { fileURLToPath, pathToFileURL } from "node:url";
import path from "node:path";

import { VirtualClock, installVirtualClock } from "../src/index.js";
import * as timersPromises from "../src/timers-promises.js";

const here = path.dirname(fileURLToPath(import.meta.url));
const registerPath = path.resolve(here, "../src/register.js");

test("timers/promises setTimeout resolves when the virtual clock reaches the delay", async () => {
  const clock = new VirtualClock({ wall: "2027-01-01T00:00:00Z" });
  const handle = installVirtualClock(clock);
  try {
    let resolved = false;
    const p = timersPromises.setTimeout(5000, "tick").then((v) => {
      resolved = true;
      return v;
    });
    clock.advance(4999);
    await Promise.resolve();
    assert.equal(resolved, false);
    clock.advance(1);
    assert.equal(await p, "tick");
  } finally {
    handle.uninstall();
  }
});

test("timers/promises setTimeout rejects with AbortError on abort signal", async () => {
  const clock = new VirtualClock({ wall: "2027-01-01T00:00:00Z" });
  const handle = installVirtualClock(clock);
  try {
    const ac = new AbortController();
    const p = timersPromises.setTimeout(1000, "never", { signal: ac.signal });
    ac.abort();
    await assert.rejects(p, (err) => err.name === "AbortError" && err.code === "ABORT_ERR");
    assert.equal(clock.pendingTimers(), 0);
  } finally {
    handle.uninstall();
  }
});

test("timers/promises setInterval yields each interval in virtual time", async () => {
  const clock = new VirtualClock({ wall: "2027-01-01T00:00:00Z" });
  const handle = installVirtualClock(clock);
  try {
    const iterator = timersPromises.setInterval(1000, "x");
    const seen = [];
    const consume = (async () => {
      for await (const v of iterator) {
        seen.push(`${v}@${clock.monotonicMs()}`);
        if (seen.length === 3) break;
      }
    })();
    clock.advance(1000);
    await Promise.resolve();
    clock.advance(1000);
    await Promise.resolve();
    clock.advance(1000);
    await consume;
    assert.deepEqual(seen, ["x@1000", "x@2000", "x@3000"]);
    assert.equal(clock.pendingTimers(), 0);
  } finally {
    handle.uninstall();
  }
});

test("timers/promises setImmediate and scheduler helpers run on the virtual clock", async () => {
  const clock = new VirtualClock({ wall: "2027-01-01T00:00:00Z" });
  const handle = installVirtualClock(clock);
  try {
    const imm = timersPromises.setImmediate("now");
    clock.advance(0);
    assert.equal(await imm, "now");
    const waited = timersPromises.scheduler.wait(250, {});
    clock.advance(250);
    await waited;
    const yielded = timersPromises.scheduler.yield();
    clock.advance(0);
    await yielded;
  } finally {
    handle.uninstall();
  }
});

test("timers/promises functions throw without an installed clock", () => {
  assert.throws(() => timersPromises.setTimeout(10, "x"), /no virtual clock is installed/);
});

test("register loader redirects node:timers/promises to the virtual implementation", () => {
  const script = `
    import { setTimeout as delay, setInterval as every, scheduler } from "node:timers/promises";
    import { getInstalledClock } from ${JSON.stringify(pathToFileURL(registerPath).href)};
    const clock = getInstalledClock();
    let fired = null;
    const p = delay(60000, "fired").then((v) => { fired = v; });
    if (fired !== null) throw new Error("fired too early");
    clock.advance(60000);
    await p;
    if (fired !== "fired") throw new Error("not fired");
    let count = 0;
    const it = every(1000, "iv");
    const loop = (async () => { for await (const v of it) { count++; if (count === 2) break; } })();
    clock.advance(1000); await Promise.resolve();
    clock.advance(1000); await loop;
    if (count !== 2) throw new Error("interval count " + count);
    const w = scheduler.wait(5);
    clock.advance(5);
    await w;
    console.log("VIRTUAL_TIMERS_OK", Date.now());
  `;
  const out = execFileSync(
    process.execPath,
    ["--import", pathToFileURL(registerPath).href, "--input-type=module", "-e", script],
    {
      env: { ...process.env, TIMEFAULT_WALL_TIME: "2027-01-01T00:00:00Z", TIMEFAULT_MONOTONIC_NS: "0" },
      encoding: "utf8",
    },
  );
  // 60000 + 2000 + 5 ms after 2027-01-01T00:00:00Z
  const expected = Date.parse("2027-01-01T00:01:02.005Z");
  assert.match(out, new RegExp(`VIRTUAL_TIMERS_OK ${expected}`));
});
