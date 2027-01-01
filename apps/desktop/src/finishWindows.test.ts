import assert from "node:assert/strict";
import { it } from "node:test";
import { finishWindows } from "./finishWindows.ts";

it("does not wait for good for a window that never answers", async (test) => {
  test.mock.timers.enable({ apis: ["setTimeout"] });
  const window = { isDestroyed: () => false, executeJavaScript: () => new Promise<never>(() => {}) };
  let isDone = false;
  const done = finishWindows([window]).then(() => { isDone = true; });
  test.mock.timers.tick(4_499);
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(isDone, false);
  test.mock.timers.tick(1);
  await done;
});
