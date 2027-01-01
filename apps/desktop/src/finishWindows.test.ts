import assert from "node:assert/strict";
import { it } from "node:test";
import { closeWhenStored, finishWindows, putWindowsAway } from "./finishWindows.ts";

it("does not wait for good for a window that never answers", async (test) => {
  test.mock.timers.enable({ apis: ["setTimeout"] });
  const window = { isDestroyed: () => false, executeJavaScript: () => new Promise<never>(() => {}) };
  let isDone = false;
  let asked = 0;
  const healthy = { isDestroyed: () => false, executeJavaScript: async () => { asked += 1; } };
  const done = finishWindows([window, healthy]).then(() => { isDone = true; });
  test.mock.timers.tick(4_499);
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(isDone, false);
  test.mock.timers.tick(1);
  await done;
  // Right after it only the window that answers is asked again.
  await finishWindows([window, healthy]);
  assert.equal(asked, 2);
});

type Listener = (event: { preventDefault(): void }) => void;
function fakeWindow({ isFullScreen = false } = {}) {
  const did: string[] = [], listeners = new Map<string, Listener[]>();
  const on = (name: string, listener: Listener) => { listeners.set(name, [...(listeners.get(name) ?? []), listener]); };
  const stored = Promise.withResolvers<void>();
  const at = { isVisible: true, isFullScreen };
  const emit = (name: string) => {
    let isPrevented = false;
    for (const listener of listeners.get(name) ?? []) listener({ preventDefault: () => { isPrevented = true; } });
    return isPrevented;
  };
  const win = {
    on, once: on, isDestroyed: () => false, isVisible: () => at.isVisible, isFullScreen: () => at.isFullScreen,
    setFullScreen: (full: boolean) => { at.isFullScreen = full; did.push("leaves full screen"); emit("leave-full-screen"); },
    hide: () => { at.isVisible = false; did.push("hides"); }, show: () => { at.isVisible = true; did.push("shows"); },
    close: () => { if (!emit("close")) did.push("ends"); },
    webContents: {
      once: on, isDestroyed: () => false, setBackgroundThrottling: () => {},
      executeJavaScript: (script: string) => {
        did.push(/goat2:[a-z-]+/.exec(script)![0]);
        return script.includes("before-close") ? stored.promise : Promise.resolve();
      },
    },
  };
  return { win: win as unknown as Parameters<typeof closeWhenStored>[0], did, at, stored };
}
const turn = () => new Promise((resolve) => setImmediate(resolve));

it("takes a closed window away at once, and ends it when its apps are done", async () => {
  const { win, did, stored } = fakeWindow({ isFullScreen: true });
  let isQuitting = false, popouts = 0;
  closeWhenStored(win, { isQuitting: () => isQuitting, onAway: () => { popouts += 1; } });
  win.close();
  win.close();
  await turn();
  assert.deepEqual([did, popouts], [["leaves full screen", "hides", "goat2:before-close"], 1]);
  stored.resolve();
  await turn();
  assert.equal(did.at(-1), "ends");
  // A quit has waited already.
  const quits = fakeWindow();
  closeWhenStored(quits.win, { isQuitting: () => isQuitting, onAway: () => {} });
  isQuitting = true;
  quits.win.close();
  assert.deepEqual(quits.did, ["ends"]);
});

it("keeps a window that is shown again before it ended, also when the system says nothing of it", async (test) => {
  test.mock.timers.enable({ apis: ["setInterval"] });
  const { win, did, at, stored } = fakeWindow();
  closeWhenStored(win, { isQuitting: () => false, onAway: () => {} });
  win.close();
  at.isVisible = true;
  test.mock.timers.tick(50);
  await turn();
  assert.deepEqual(did, ["hides", "goat2:before-close", "goat2:shown-again"]);
  stored.resolve();
  await turn();
  assert.equal(did.length, 3);
  win.close();
  await turn();
  assert.equal(did.at(-1), "ends");
});

it("brings the windows back when a quit fails, and only those that were there", async () => {
  const [seen, unseen] = [fakeWindow(), fakeWindow()];
  unseen.at.isVisible = false;
  for (const { stored } of [seen, unseen]) stored.resolve();
  const back = await putWindowsAway([seen.win, unseen.win]);
  assert.equal(seen.at.isVisible, false);
  back();
  assert.deepEqual([seen, unseen].map(({ at, did }) => [at.isVisible, did.at(-1)]), [[true, "goat2:shown-again"], [false, "goat2:shown-again"]]);
});
