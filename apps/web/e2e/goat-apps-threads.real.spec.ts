// discipline-allow: test-no-duplicate-sibling-file The cases of two threads. The other suite of apps is at its size limit.
// discipline-allow: test-bloat-ratio It proves host, window, agents and a published app together, which no unit suite can.
// An app belongs to the thread it was opened in, on a real host with two threads and GOAT Canvas at its pinned commit.
import { expect, type Frame, type Page } from "@playwright/test";
import type { AgentAnswer, AppsRig } from "./support/goatAppsHost.ts";
import { type App, CANVAS, canvasSaved, frameOf, frameSelector, goat, hub, install, localApp, ready, said, shot, stored, storedKeys, test } from "./support/goatAppsPages.ts";

test.describe("threads", () => {
  const DRAWING = "Drawing thread", OTHER = "Other thread";
  const PAD: App = { id: "scratchpad", name: "Notes scratchpad", repoUrl: "", commitSha: "" };
  /** Chooses a thread in the list, where those without news are in a section that starts folded. */
  async function show(page: Page, title: string) {
    const list = page.getByRole("region", { name: "Threads", exact: true });
    const row = list.getByText(title, { exact: true }).first(), folded = list.getByRole("button", { name: /^Threads \d+$/, expanded: false });
    await row.or(folded).first().waitFor();
    if (!await row.isVisible()) await folded.click();
    await row.click();
  }
  const dock = (page: Page) => page.locator("[data-goat-app-dock]");
  const layer = (frame: Frame, text: string) => frame.locator("[data-layer-id]", { hasText: new RegExp("^" + text + "$") });
  const find = (query: string) => ({ path: "app.goat_canvas.find_layers", args: { query } });
  const rename = (nodeId: string, text: string) => ({ path: "app.goat_canvas.patch_layers", args: { ops: [{ op: "update_text", nodeId, text }] } });
  const open = (appId: string) => ({ path: "goat_apps.manage", args: { action: "open", args: { appId }, clientRequestId: "open-" + appId } });
  const idOf = (answer: AgentAnswer | undefined) => {
    const id = /\\*"id\\*":\\*"([^"\\]+)/.exec(answer?.text ?? "")?.[1];
    expect(id, said(answer)).toBeTruthy();
    return id!;
  };
  /** Two threads of the owner, and a window that shows the second one. */
  async function twoThreads(page: Page, rig: AppsRig) {
    const [drawing, other] = [await rig.agent([], { title: DRAWING }), await rig.agent([], { title: OTHER })].map(({ threadId }) => threadId);
    await goat(page, rig);
    await page.getByRole("button", { name: "Threads" }).first().click();
    await show(page, OTHER);
    return { drawing: drawing!, other: other! };
  }
  async function scratchpad(rig: AppsRig) {
    const { path, edit } = localApp(rig, PAD.id);
    edit("dist/index.html", (text) => text.replace("Notes</main>", "<textarea aria-label='Draft'></textarea></main>"));
    await rig.rpc("install_local", { path, bundleId: (await rig.rpc("preview_local", { path })).json.bundleId });
  }

  test("an agent opens an app in its own thread, and nothing changes where the person is", async ({ page, rig }) => {
    await install(rig, CANVAS);
    const { drawing } = await twoThreads(page, rig);
    const composer = page.getByRole("textbox", { name: "Message" });
    await composer.click();
    const opened = rig.tell(drawing, [open(CANVAS.id), find("Choose Team")]);
    for (const word of "typed while the other thread opens its canvas".split(" ")) {
      await page.keyboard.type(word + " ");
      await page.waitForTimeout(150);
    }
    const answers = await opened;
    expect(answers.map((answer) => answer.ok), JSON.stringify(answers)).toEqual([true, true]);
    expect(said(answers[0])).toMatch(/isOpenNow\W+true/);
    await expect(composer).toContainText("typed while the other thread opens its canvas");
    await expect(composer).toBeFocused();
    await expect(dock(page)).toHaveCount(0);
    await show(page, DRAWING);
    await ready(await frameOf(page, CANVAS), CANVAS);
    await show(page, OTHER);
    await expect(dock(page)).toHaveCount(0);
  });

  test("an app goes on while the person is elsewhere, and is there again with what was typed", async ({ page, rig }) => {
    await scratchpad(rig);
    const { drawing } = await twoThreads(page, rig);
    await show(page, DRAWING);
    await hub(page);
    await page.locator('[data-open-dock="scratchpad"]').click();
    const pad = await ready(await frameOf(page, PAD), PAD);
    await pad.getByLabel("Draft").fill("typed and never saved");
    for (const leave of [() => show(page, OTHER), () => hub(page), () => page.getByRole("button", { name: "Account and settings" }).click().then(() => page.getByRole("menuitem", { name: /settings/i }).first().click())]) {
      await leave();
      const [said_] = await rig.tell(drawing, [{ path: "app.scratchpad.echo", args: { text: "still here" } }]);
      expect(said_!.text, said(said_)).toContain("still here");
      await page.getByRole("button", { name: "Threads" }).first().click();
      await show(page, DRAWING);
      expect(await pad.getByLabel("Draft").inputValue()).toBe("typed and never saved");
      await expect(page.locator(frameSelector(PAD))).toBeVisible();
    }
  });

  test("a tool call opens the page of its own thread by itself and uses no other", async ({ page, rig }) => {
    await install(rig, CANVAS);
    const { drawing, other } = await twoThreads(page, rig);
    const [first, twin] = await rig.tell(other, [find("Choose Team"), find("Connect a repository")]);
    expect([first!.ok, twin!.ok], said(first)).toEqual([true, true]);
    await expect(dock(page)).toHaveCount(0);
    const [mine] = await rig.tell(drawing, [find("Choose Team")]);
    expect(mine!.ok, said(mine)).toBe(true);
    await expect(page.locator('iframe[data-goat-app-frame="goat-canvas"]')).toHaveCount(2);
    await expect(dock(page)).toHaveCount(0);
  });

  for (const colorScheme of ["light", "dark"] as const) {
    test("two threads draw in one design while the person goes back and forth, " + colorScheme, async ({ page, rig }) => {
      await install(rig, CANVAS);
      await page.emulateMedia({ colorScheme });
      const { drawing, other } = await twoThreads(page, rig);
      const [, team, repository] = await rig.tell(drawing, [open(CANVAS.id), find("Choose Team"), find("Connect a repository")]);
      const calls = (async () => {
        const answers: AgentAnswer[] = [];
        for (let n = 1; n <= 10; n++) answers.push(...await rig.tell(drawing, [rename(idOf(team), "Drawn " + n)]));
        return answers;
      })();
      let switches = 0;
      for (const done = calls.then(() => true); switches < 20 || !await Promise.race([done, page.waitForTimeout(0)]); switches++) {
        await show(page, switches % 2 ? OTHER : DRAWING);
        await expect(dock(page)).toHaveCount(switches % 2 ? 0 : 1);
      }
      const answers = await calls;
      expect(answers.map((answer) => answer.ok), JSON.stringify(answers)).toEqual(Array(10).fill(true));
      expect(switches).toBeGreaterThanOrEqual(20);

      // Both agents at once, each in the page of its own thread, on the same stored design.
      await rig.tell(other, [open(CANVAS.id)]);
      const both = await Promise.all([rig.tell(drawing, [rename(idOf(team), "From the drawing thread")]), rig.tell(other, [rename(idOf(repository), "From the other thread")])]);
      expect(both.flat().map((answer) => answer.ok), JSON.stringify(both)).toEqual([true, true]);
      for (const title of [DRAWING, OTHER]) {
        await show(page, title);
        const frame = await ready(await frameOf(page, CANVAS), CANVAS);
        await canvasSaved(frame);
        const values = await Promise.all((await storedKeys(frame)).map(async (key) => (await stored(frame, key))?.value ?? ""));
        expect(["From the drawing thread", "From the other thread"].filter((text) => values.some((value) => value.includes(text)))).toHaveLength(2);
        await expect(layer(frame, "From the drawing thread")).toBeVisible();
        await expect(layer(frame, "From the other thread")).toBeVisible();
        await shot(page, "thread-" + title.split(" ")[0]!.toLowerCase() + "-" + colorScheme);
      }
    });
  }
});
