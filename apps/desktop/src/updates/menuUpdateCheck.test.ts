import assert from "node:assert/strict";
import { test } from "node:test";
import { DesktopUpdates } from "./DesktopUpdates.ts";
import { FakeUpdateFeed } from "./FakeUpdateFeed.ts";
import { FakeUpdateStorage } from "./FakeUpdateStorage.ts";
import { checkForUpdatesFromMenu, type UpdateMenuNotice } from "./menuUpdateCheck.ts";
import { registerUpdateReadinessSources } from "./updateReadinessGate.ts";

test("only a fresh menu check of an already downloaded version can offer that restart", async (t) => {
  const feed = new FakeUpdateFeed();
  const updates = new DesktopUpdates({
    currentVersion: "1.0.0", channel: "latest", updater: feed, storage: new FakeUpdateStorage(),
    runningWork: { count: () => 0, subscribe: () => () => {} }, askInstall: async () => "now",
  });
  updates.configure();
  feed.check = async () => feed.emit("update-available", { version: "1.1.0" });
  feed.download = async () => feed.emit("update-downloaded", { version: "1.1.0", downloadedFile: "/update.zip" });
  t.after(() => { updates.dispose(); registerUpdateReadinessSources({}); });
  const results: UpdateMenuNotice[] = [];
  const check = () => checkForUpdatesFromMenu({
    displayName: "GOAT", updates,
    showInAppUpdateWindow: async notice => { results.push(notice); return true; },
    showMessageBox: async () => assert.fail("menu was delivered"),
  });
  await check();
  await new Promise<void>(resolve => setImmediate(resolve));
  assert.equal(updates.getState().status, "downloaded");
  assert.equal(results[0]?.title, "Update available");
  assert.equal(results[0]?.ready, undefined);
  await check();
  const { epoch, seq } = updates.getState();
  const expectedReady = { epoch, seq, version: "1.1.0" };
  assert.deepEqual(results[1]?.ready, expectedReady);
  assert.equal(results[1]?.detail, undefined);
  t.mock.timers.enable({ apis: ["setTimeout"] });
  registerUpdateReadinessSources({ permissionGuideOpen: () => true });
  assert.equal((await updates.install({ expectedReady })).accepted, false);
  registerUpdateReadinessSources({});
  updates.setInstallPolicy("paused");
  t.mock.timers.tick(600_000);
  await new Promise<void>(resolve => setImmediate(resolve));
  assert.ok(!feed.calls.includes("install"));
  updates.setInstallPolicy("install-on-quit");
  assert.equal((await updates.install({ expectedReady })).accepted, false);
  feed.check = async () => feed.emit("update-available", { version: "1.2.0" });
  const next = { ...expectedReady, seq: updates.getState().seq };
  assert.equal((await updates.install({ expectedReady: next })).accepted, false);
  assert.equal(updates.getState().availableVersion, "1.2.0");
  assert.equal(feed.calls.filter(c => c === "download").length, 1);
});
