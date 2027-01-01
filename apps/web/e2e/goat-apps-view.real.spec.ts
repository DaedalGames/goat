// discipline-allow: test-no-duplicate-sibling-file goat-apps.real.spec.ts runs in Chromium, and what this covers exists only in Electron
// discipline-allow: test-bloat-ratio It drives apps/desktop/src/appPages, crates/goat2-host and apps/web together.
// Agents in the page of an app beside a person who types, in the real window of the desktop app. The person's keys come from
// xdotool, because Playwright gives a page no real focus. Needs an X server, a window manager and GOAT2_E2E_DESKTOP=1.
import { execFile } from "node:child_process";
import { randomUUID } from "node:crypto";
import { createRequire } from "node:module";
import { join } from "node:path";
import { promisify } from "node:util";
import { _electron, expect, test, type ElectronApplication, type Frame, type Page } from "@playwright/test";
import { HostSocket } from "../../../scripts/lib/mobile-e2e/host-client.ts";
import { AppsRig } from "./support/goatAppsHost.ts";
import { CANVAS, canvasSaved, hub } from "./support/goatApps.ts";

const desktop = join(import.meta.dirname, "../../desktop");
const xdotool = (...args: string[]) => promisify(execFile)("xdotool", args);

/** The pages of the app, without GOAT's own document around each. */
async function pagesOf(app: ElectronApplication, count: number): Promise<Frame[]> {
  let found: Frame[] = [];
  await expect.poll(async () => {
    found = app.context().pages().filter((page) => page.url().includes("/app-page?")).flatMap((page) => page.frames()).filter((frame) => frame.parentFrame() !== null);
    found = (await Promise.all(found.map(async (frame) => ((await frame.locator('[data-layer-id="demo-hero"]').count().catch(() => 0)) > 0 ? [frame] : [])))).flat();
    return found.length;
  }).toBe(count);
  return found;
}
/** Which contents have the keyboard, and which views are drawn. */
const keyboardAt = (app: ElectronApplication) => app.evaluate(({ webContents }) => webContents.getAllWebContents().find((contents) => contents.isFocused())?.getURL() ?? "");
const drawn = (app: ElectronApplication) => app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows().flatMap((win) => win.contentView.children).filter((view) => view.getVisible()).map((view) => view.getBounds()));
const layer = (frame: Frame, text: RegExp) => frame.locator("[data-layer-id]", { hasText: text });
/** The middle of a layer, as an agent names it. */
async function middle(frame: Frame, text: RegExp) {
  const box = (await layer(frame, text).last().boundingBox())!;
  return JSON.stringify({ x: Math.round(box.x + box.width / 2), y: Math.round(box.y + box.height / 2) });
}
const pressAt = async (app: ElectronApplication, x: number, y: number) => {
  const at = await app.evaluate(({ BrowserWindow }) => BrowserWindow.getAllWindows().find((win) => win.isVisible())!.getContentBounds());
  await xdotool("mousemove", String(Math.round(at.x + x)), String(Math.round(at.y + y)), "click", "1");
};

test("agents work in the page of an app while the person types, and the person goes first @desktop", async ({}) => {
  const rig = new AppsRig("view");
  await rig.prepare();
  const app = await _electron.launch({ executablePath: createRequire(join(desktop, "package.json"))("electron") as string, args: [desktop], env: { ...rig.desktopEnv(), GOAT2_APP_PAGE_VIEWS: "1", DISPLAY: process.env.DISPLAY! } });
  try {
    const page = await app.firstWindow();
    await page.getByRole("button", { name: /Continue without signing in|로그인 없이/ }).click();
    await page.locator("[data-goat2-welcome-popup]").getByRole("button", { name: /Close|닫기/ }).click();
    await hub(page);
    await page.locator('[data-catalog-install="' + CANVAS.id + '"]').click();
    await page.locator('[data-sidebar-app="' + CANVAS.id + '"]').click();
    const [mine] = await pagesOf(app, 1);
    await canvasSaved(mine!);

    const endpoint = await page.evaluate(async () => { const host = window.goat2Host as unknown as { getHostEndpoint?: () => Promise<{ wsUrl: string; token: string }>; wsUrl: string; token: string }; return (await host.getHostEndpoint?.()) ?? { wsUrl: host.wsUrl, token: host.token }; });
    const port = Number(new URL(endpoint.wsUrl).port);
    rig.ws = await HostSocket.connect(port, endpoint.token);
    const agentWithPage = async (title: string) => (await rig.agent([{ path: "goat_apps.open", args: { appId: CANVAS.id, clientRequestId: randomUUID() } }], { title, runtimeMode: "full-access" })).threadId;
    const a = await agentWithPage("Agent A"), b = await agentWithPage("Agent B");
    const [, ofA, ofB] = await pagesOf(app, 3);
    const cell = async (thread: string, code: string) => (await rig.tell(thread, [{ path: "screen.run", args: { code: 'const t = await screen.openTab({ app: "' + CANVAS.id + '" });\n' + code } }]))[0]!.text;
    /** As an agent that looks before it types: the editor opens a moment after the press, and a busy app takes longer. */
    const retype = async (thread: string, frame: Frame, from: RegExp, to: string) => {
      await cell(thread, "await t.observe(); await t.click(" + await middle(frame, from) + ", { count: 2 });");
      await expect(frame.locator("[data-layer-id][contenteditable]", { hasText: from })).toBeFocused();
      return cell(thread, 'await t.press("Ctrl+a"); await t.type("' + to + '"); await t.press("Enter");');
    };

    /** A batch of an agent, once its first steps are in the page. A cell makes at most 64 calls. */
    const atWork = async (thread: string, frame: Frame, event: "keydown" | "mousedown" = "keydown") => {
      await frame.evaluate((name) => {
        const heard = window as unknown as { steps: number };
        heard.steps = 0;
        window.addEventListener(name, () => { heard.steps += 1; }, true);
      }, event);
      const step = event === "keydown" ? 't.press("Shift")' : "t.click({ x: 8, y: 320 })";
      const answer = cell(thread, "await t.observe(); for (let n = 0; n < 55; n += 1) await " + step + '; return "went on";');
      await expect.poll(() => frame.evaluate(() => (window as unknown as { steps: number }).steps), { intervals: [50] }).toBeGreaterThan(2);
      return { answer };
    };

    // The thread of agent A, with its app on screen beside the message box.
    await page.locator("[data-rail-threads], button").filter({ hasText: /^(Threads|스레드)$/ }).or(page.getByRole("button", { name: /^(Threads|스레드)$/ })).first().click();
    await page.getByText("Agent A", { exact: true }).first().click();
    await expect.poll(async () => (await drawn(app)).length).toBe(1);
    const message = page.locator('[contenteditable="true"][role="textbox"], [contenteditable="true"][aria-label]').last();
    const box = (await message.boundingBox())!;
    await pressAt(app, box.x + 40, box.y + box.height / 2);
    await expect.poll(() => keyboardAt(app)).toBe(page.url());

    const words = Array.from({ length: 90 }, (_, n) => "w" + n + "qz").join(" ");
    let typing = true;
    const person = xdotool("type", "--delay", "28", words).finally(() => { typing = false; });
    const keyboard = new Set<string>();
    const watch = (async () => { while (typing) keyboard.add(await keyboardAt(app)); })();
    let left = /^Choose Team$/, right = /^Connect a repository$/, edits = 0;
    while (typing) {
      const [first, second] = ["팀으로 시작 " + edits, "저장소 연결 " + edits];
      const answers = await Promise.all([retype(a, ofA!, left, first), retype(b, ofB!, right, second)]);
      for (const answer of answers) expect(answer, "edit " + edits).toMatch(/status\W+completed/);
      for (const frame of [ofA!, ofB!]) for (const text of [first, second]) await expect(layer(frame, new RegExp("^" + text + "$")).last()).toBeAttached();
      [left, right] = [new RegExp("^" + first + "$"), new RegExp("^" + second + "$")];
      edits += 1;
    }
    await Promise.all([person, watch]);
    await expect(message).toHaveText(words);
    expect([...keyboard], "the keyboard stayed with the message box").toEqual([page.url()]);
    expect(edits).toBeGreaterThan(1);
    for (const text of [left, right]) await expect(layer(mine!, text).last(), "and the third page has both").toBeAttached();

    // An agent's Tab over the edge of the app leaves the keyboard where it is.
    await cell(a, 'for (let n = 0; n < 40; n += 1) await t.press("Tab"); return 1;');
    expect(await keyboardAt(app)).toBe(page.url());

    // Nothing that leaves the page.
    for (const code of ['await t.navigate("https://example.com")', "await t.reload()", 'await t.evaluate("1")', "await t.close()"]) expect(await cell(a, code), code).toContain("unsupported_op");

    // Whatever GOAT draws over the app, the app goes away for it.
    await page.keyboard.press("ControlOrMeta+k");
    await expect.poll(async () => (await drawn(app)).length).toBe(0);
    await page.keyboard.press("Escape");
    await expect.poll(async () => (await drawn(app)).length).toBe(1);

    // What the person does in the app ends what its agent does there, whatever that is.
    await ofA!.evaluate(() => {
      const field = document.createElement("input");
      field.id = "of-the-person";
      field.style.cssText = "position:fixed;left:40px;top:120px;width:300px;height:40px;z-index:99999";
      document.body.append(field);
    });
    const field = ofA!.locator("#of-the-person");
    const [view] = await drawn(app);
    const intoField = () => pressAt(app, view!.x + 120, view!.y + 140);
    for (const step of ["keydown", "mousedown"] as const) {
      const interrupted = await atWork(a, ofA!, step);
      await intoField();
      expect(await interrupted.answer, step).toContain("user_in_control");
      await expect.poll(() => keyboardAt(app)).toContain("/app-page?");
      // The person pauses, and the agent may come back.
      await expect.poll(() => cell(a, 'return "let in";'), { intervals: [500] }).toContain("let in");
    }
    // The keyboard is still in the app. The next words of the person arrive there, and end the agent's work as well.
    await intoField();
    await expect.poll(() => cell(a, 'return "let in";'), { intervals: [500] }).toContain("let in");
    const overtaken = await atWork(a, ofA!);
    await xdotool("type", "--delay", "28", "the person goes on");
    expect(await overtaken.answer).toContain("user_in_control");
    await expect(field).toHaveValue("the person goes on");

    // A notice over the app hides it, and the person goes on typing there.
    await page.evaluate(() => {
      const notice = document.createElement("div");
      notice.id = "notice-of-goat";
      notice.style.cssText = "position:fixed;inset:0;z-index:99999;background:#888";
      document.body.append(notice);
    });
    await expect.poll(async () => (await drawn(app)).length).toBe(0);
    await xdotool("type", "--delay", "28", " behind a notice");
    await expect(field).toHaveValue("the person goes on behind a notice");
    await page.evaluate(() => document.getElementById("notice-of-goat")!.remove());
    await expect.poll(async () => (await drawn(app)).length).toBe(1);

    // A dialog of GOAT that waits for the keyboard gets it out of the app.
    await page.keyboard.press("ControlOrMeta+k");
    await expect.poll(() => keyboardAt(app)).toBe(page.url());
    await page.keyboard.press("Escape");
    await expect.poll(async () => (await drawn(app)).length).toBe(1);

    // The switch of the app for agents ends a batch in the middle, and lets nobody in again.
    const switched = await atWork(b, ofB!);
    await fetch("http://127.0.0.1:" + port + "/api/apps/rpc/set_permissions", { method: "POST", headers: { authorization: "Bearer " + endpoint.token, "content-type": "application/json" }, body: JSON.stringify({ appId: CANVAS.id, permissions: { localAgent: false, bots: false } }) });
    expect(await switched.answer).toContain("app_not_available");
    expect(await cell(b, "return 1;")).toContain("app_not_available");
  } finally {
    rig.ws?.close();
    // A window that is asked to close waits for the person while an agent is still at work.
    await app.evaluate(({ app }) => app.exit(0)).catch(() => undefined);
    rig.killDesktopHost();
  }
});
