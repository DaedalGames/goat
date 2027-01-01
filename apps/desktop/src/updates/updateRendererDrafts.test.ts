import assert from "node:assert/strict";
import test from "node:test";
import { runInNewContext } from "node:vm";
import type { WebContents } from "electron";
import { cancelRendererRestart, prepareRendererRestart } from "./updateRendererDrafts.ts";

function renderer(ready: boolean, volatile = false) {
  const window = new EventTarget(), heard: string[] = [];
  const document = { documentElement: { inert: false } };
  window.addEventListener("goat2:before-update-restart", (event) => {
    (event as CustomEvent<{ ready: boolean }>).detail.ready = ready;
    if (volatile) event.preventDefault();
  });
  for (const name of ["goat2:before-close", "goat2:shown-again"]) window.addEventListener(name, () => heard.push(name));
  const contents = {
    isDestroyed: () => false,
    executeJavaScript: async (script: string) => runInNewContext(script, { window, document, CustomEvent, Event }),
  } satisfies Pick<WebContents, "isDestroyed" | "executeJavaScript">;
  return { contents, heard, root: document.documentElement };
}

test("an unready window or RAM-only draft aborts the handoff and releases every frozen window", async () => {
  for (const blocked of [renderer(false), renderer(true, true)]) {
    const safe = renderer(true);
    assert.equal(await prepareRendererRestart([safe.contents]), true);
    assert.equal(safe.root.inert, true);
    assert.equal(await prepareRendererRestart([safe.contents, blocked.contents]), false);
    assert.equal(safe.root.inert, false);
    assert.equal(blocked.root.inert, false);
    // The apps hear that their window goes only once nothing can stop the update, and that it stays after all.
    assert.deepEqual([safe.heard, blocked.heard], [["goat2:before-close", "goat2:shown-again"], ["goat2:shown-again"]]);
  }
});

test("rechecking freezes new windows and cancellation restores their previous input state", async () => {
  const first = renderer(true), second = renderer(true);
  second.root.inert = true;
  assert.equal(await prepareRendererRestart([first.contents]), true);
  assert.equal(await prepareRendererRestart([first.contents, second.contents]), true);
  await cancelRendererRestart([]);
  assert.equal(first.root.inert, false);
  assert.equal(second.root.inert, true);
});
