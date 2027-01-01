// PROTOTYPE run: the app page in a view of its own, in the real desktop app on a real host.
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import { _electron, expect, type ElectronApplication, type Frame, type Page } from "@playwright/test";
import { HostSocket } from "../../../scripts/lib/mobile-e2e/host-client.ts";
import { AppsRig } from "./support/goatAppsHost.ts";
import { CANVAS, canvasSaved, hub, ready, said, show, test } from "./support/goatApps.ts";

const SHOTS = join(import.meta.dirname, ".results/goat-app-view");
const desktop = join(import.meta.dirname, "../../desktop");
/** The screen itself: a page's own screenshot does not have the views above it. */
function screen(name: string) {
  mkdirSync(SHOTS, { recursive: true });
  execFileSync("ffmpeg", ["-y", "-loglevel", "error", "-f", "x11grab", "-video_size", "1600x1000", "-i", process.env.DISPLAY!, "-frames:v", "1", join(SHOTS, name + ".png")]);
}
async function appFrame(app: ElectronApplication): Promise<Frame> {
  let found: Frame | undefined;
  await expect.poll(async () => {
    for (const page of app.context().pages()) for (const frame of page.frames()) {
      if (page.url().includes("/app-page?") && frame.parentFrame() && await frame.evaluate(() => "goat" in window).catch(() => false)) found = frame;
    }
    return found !== undefined;
  }).toBe(true);
  return found!;
}
const views = (app: ElectronApplication) => app.evaluate(() => [...((globalThis as any).goat2AppPageViews?.pages.values() ?? [])].map((page: any) => ({ id: page.request.page, shown: page.shown, visible: page.view.getVisible(), bounds: page.view.getBounds(), pid: page.view.webContents.getOSProcessId() })));
const shownNow = async (app: ElectronApplication) => (await views(app)).some((view) => view.visible);

test("an app runs in a view of its own @desktop", async ({}) => {
  test.setTimeout(300_000);
  const rig = new AppsRig("view");
  await rig.prepare();
  const app = await _electron.launch({ executablePath: createRequire(join(desktop, "package.json"))("electron") as string, args: [desktop], env: { ...rig.desktopEnv(), GOAT2_APP_PAGE_VIEWS: "1", DISPLAY: process.env.DISPLAY! } });
  const log: string[] = [];
  app.process().stderr?.on("data", (data) => log.push(String(data)));
  app.process().stdout?.on("data", (data) => log.push(String(data)));
  try {
    const page = await app.firstWindow();
    page.on("console", (message) => { if (message.type() === "error") log.push("window: " + message.text() + " " + message.location().url + "\n"); });
    page.on("pageerror", (error) => log.push("window threw: " + error.stack + "\n"));
    page.on("response", (answer) => { if (answer.status() >= 400) log.push("window got " + answer.status() + " " + answer.url() + "\n"); });
    app.context().on("page", (opened) => {
      opened.on("console", (message) => log.push("view " + message.type() + ": " + message.text() + "\n"));
      opened.on("pageerror", (error) => log.push("view threw: " + error.stack + "\n"));
      opened.on("requestfailed", (request) => log.push("view not loaded: " + request.url().slice(0, 150) + " " + request.failure()?.errorText + "\n"));
    });
    await page.getByRole("button", { name: /Continue without signing in|로그인 없이/ }).click();
    await page.locator("[data-goat2-welcome-popup]").getByRole("button", { name: /Close|닫기/ }).click();
    await hub(page);
    await page.locator('[data-catalog-install="' + CANVAS.id + '"]').click();
    await page.locator('[data-sidebar-app="' + CANVAS.id + '"]').click();
    await page.locator('.goat-app-view[data-shown="true"]').waitFor();
    const frame = await appFrame(app);
    const canvas = await ready(frame, CANVAS);
    await canvasSaved(canvas);
    if (process.env.HOLD) {
      test.setTimeout(0);
      const { existsSync, readFileSync, rmSync, writeFileSync } = await import("node:fs");
      for (;;) {
        await new Promise((done) => setTimeout(done, 100));
        if (existsSync(process.env.HOLD + ".stop")) { rmSync(process.env.HOLD + ".stop"); return; }
        if (!existsSync(process.env.HOLD)) continue;
        const code = readFileSync(process.env.HOLD, "utf8"); rmSync(process.env.HOLD);
        const ask = new Function("page", "app", "canvas", "views", "screen", "rig", "HostSocket", "log", "return (async () => {" + code + "})()");
        const answer = await Promise.race([new Promise((done) => setTimeout(() => done("gave up after 24 s"), 24_000)), Promise.resolve().then(() => ask(page, app, canvas, views, screen, rig, HostSocket, log)).catch((error: unknown) => "threw " + String(error))]);
        writeFileSync(process.env.HOLD + ".out", typeof answer === "string" ? answer : JSON.stringify(answer, null, 1) ?? "undefined");
      }
    }
    await expect.poll(() => shownNow(app)).toBe(true);
    console.log("VIEWS", JSON.stringify(await views(app)));
    screen("1-open");
    // Any overlay of GOAT: the account menu and the command palette.
    await page.keyboard.press("ControlOrMeta+k");
    await expect.poll(() => shownNow(app)).toBe(false);
    await page.waitForTimeout(600);
    screen("2-palette");
    await page.keyboard.press("Escape");
    await expect.poll(() => shownNow(app)).toBe(true);
    screen("3-back");
  } finally {
    console.log("LOG", log.join("").slice(-3000));
    try { screen("end"); } catch {}
    await app.close();
  }
});
