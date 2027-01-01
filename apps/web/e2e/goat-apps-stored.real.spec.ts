// discipline-allow: test-no-duplicate-sibling-file What happens between the answer to an agent and the store. The suite of threads is at its size.
// discipline-allow: test-bloat-ratio It proves host, window, agent and the page of an app together. No unit suite can.
// An edit that an agent was told is done has to be there again, whatever ends the page right after the answer. GOAT Canvas at
// its pinned commit, in the window of the desktop app (GOAT2_E2E_WINDOW=electron). On Linux it needs an X server (DISPLAY).
import { expect, type Frame, type Page } from "@playwright/test";
import type { AgentAnswer, AppsRig } from "./support/goatAppsHost.ts";
import { CANVAS, frameOf, goat, install, ready, said, show, stored, storedKeys, test } from "./support/goatApps.ts";

const FIRST = "First thread", SECOND = "Second thread";
const open = { path: "goat_apps.manage", args: { action: "open", args: { appId: CANVAS.id }, clientRequestId: "open-canvas" } };
const find = (query: string) => ({ path: "app.goat_canvas.find_layers", args: { query } });
const rename = (nodeId: string, text: string) => ({ path: "app.goat_canvas.patch_layers", args: { ops: [{ op: "update_text", nodeId, text }] } });
const isOk = (answer: AgentAnswer | undefined) => { expect(answer?.ok, said(answer)).toBe(true); };
const inStore = async (frame: Frame, text: string) => {
  const values = await Promise.all((await storedKeys(frame)).map(async (key) => (await stored(frame, key))?.value ?? ""));
  return values.some((value) => value.includes(text));
};
const canvasOnScreen = async (page: Page) => ready(await frameOf(page, CANVAS), CANVAS);

/** Two threads with the same design. The agent of the second one changes it, in a page that is on screen or not. */
async function twoThreads(page: Page, rig: AppsRig, where: string) {
  await install(rig, CANVAS);
  const [first, second] = [await rig.agent([], { title: FIRST }), await rig.agent([], { title: SECOND })].map(({ threadId }) => threadId);
  await goat(page, rig);
  await page.getByRole("button", { name: "Threads" }).first().click();
  await rig.tell(first!, [open]);
  const [, found] = await rig.tell(second!, [open, find("Connect a repository")]);
  const layer = /\\*"id\\*":\\*"([^"\\]+)/.exec(found?.text ?? "")?.[1];
  expect(layer, said(found)).toBeTruthy();
  const shown = where === "on screen" ? SECOND : FIRST;
  await show(page, shown);
  return { first: first!, second: second!, layer: layer!, shown };
}

for (const where of ["on screen", "out of sight"]) {
  test("an edit of an agent reaches the store soon after the answer, in a page " + where, async ({ page, rig }) => {
    const { second, layer } = await twoThreads(page, rig, where);
    const frame = await canvasOnScreen(page), times: number[] = [];
    for (let n = 0; n < 8; n++) {
      const [answer] = await rig.tell(second, [rename(layer, "Edit " + n)]);
      const answered = Date.now();
      isOk(answer);
      await expect.poll(() => inStore(frame, "Edit " + n), { intervals: [25] }).toBe(true);
      times.push(Date.now() - answered);
    }
    console.log("STORED " + where + ", ms after the answer: " + times.join(" "));
  });

  for (const wait of [0, 5_000]) {
    test("an edit that was answered with ok is kept when the window loads again " + wait + " ms later, in a page " + where, async ({ page, rig }) => {
      const { first, second, layer, shown } = await twoThreads(page, rig, where);
      const kept: boolean[] = [];
      for (let n = 0; n < 3; n++) {
        await canvasOnScreen(page);
        const [answer] = await rig.tell(second, [rename(layer, "Kept " + n)]);
        isOk(answer);
        await page.waitForTimeout(wait);
        await page.reload();
        const start = page.getByRole("button", { name: /Continue without signing in|로그인 없이/ });
        await start.or(page.locator("[data-rail-apps]")).first().waitFor();
        if (await start.isVisible()) await start.click();
        await page.getByRole("button", { name: "Threads" }).first().click();
        // Both agents ask for their page, which opens them again.
        for (const thread of [first, second]) await rig.tell(thread, [open, find("Choose Team")]);
        await show(page, shown);
        const frame = await canvasOnScreen(page);
        // Long enough for whatever still writes, as an edit takes up to two seconds to get there.
        for (let tries = 0; tries < 20 && !await inStore(frame, "Kept " + n); tries++) await page.waitForTimeout(200);
        kept.push(await inStore(frame, "Kept " + n));
      }
      console.log("KEPT " + where + ", window loaded again after " + wait + " ms: " + kept.join(" "));
      expect(kept).toEqual([true, true, true]);
    });
  }
}
