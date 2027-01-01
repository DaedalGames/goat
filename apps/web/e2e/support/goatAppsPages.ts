// discipline-allow: test-bloat-ratio What the real-host suites of GOAT Apps do in a window. It drives apps/web and the two public apps together.
// The window side of the GOAT Apps suites: the two public apps at their pinned commits, and how a person gets to them.
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test as base, type Browser, type BrowserContextOptions, type Frame, type Page } from "@playwright/test";
import { AppsRig, type AgentAnswer } from "./goatAppsHost.ts";

export type App = { readonly id: string; readonly name: string; readonly repoUrl: string; readonly commitSha: string };
export const CANVAS: App = { id: "goat-canvas", name: "GOAT Canvas", repoUrl: "https://github.com/goat-si/goat-canvas", commitSha: "9559ecbf28202a21d410ec4f3f15d07d703df015" };
export const OLDER_CANVAS = "505c6253089a5019d3508316af9a3fa717702866";
export const NOVEL: App = { id: "goat-novel", name: "GOAT Novel", repoUrl: "https://github.com/goat-si/goat-novel", commitSha: "d2d4cca43c3be7733287c5f9def7b25bfa4e17ba" };
export const NO_SUCH_COMMIT = "0123456789abcdef0123456789abcdef01234567";
export const SHOTS = join(import.meta.dirname, "../.results/goat-apps-shots");

export const test = base.extend<{ rig: AppsRig }>({
  rig: async ({}, use) => {
    const rig = new AppsRig(process.env.GOAT2_E2E_BESIDE ? "beside" : "run");
    await rig.start();
    await use(rig);
    await rig.stop();
  },
});

export async function install(rig: AppsRig, ...apps: readonly App[]) {
  for (const { repoUrl, commitSha } of apps) {
    expect((await rig.rpc("install_github", { repoUrl, commitSha })).json).toMatchObject({ app: { source: { commitSha } } });
  }
}
export const installedIds = async (rig: AppsRig) => ((await rig.rpc("list")).json.apps as Installed[]).map((app) => app.manifest.id).sort();

export interface AppStorage {
  getWithRev(key: string): Promise<{ value: string; rev: number } | null>;
  set(key: string, value: string, options: object): Promise<{ rev: number }>;
  keys(prefix: string): Promise<string[]>;
}
declare global {
  interface Window { goat: { storage: AppStorage } }
}
export type Installed = { readonly manifest: { readonly id: string } };

export async function goat(page: Page, rig: AppsRig) {
  await page.addInitScript((config) => { if (window === window.top) Object.assign(window, { goat2Host: config }); }, rig.windowConfig);
  await page.goto(rig.webUrl);
  await page.getByRole("button", { name: /Continue without signing in|로그인 없이/ }).click();
  await page.locator("[data-rail-apps]").waitFor();
}
export async function newWindow(browser: Browser, rig: AppsRig, options: BrowserContextOptions = {}) {
  const page = await (await browser.newContext({ viewport: { width: 1440, height: 900 }, ...options })).newPage();
  await goat(page, rig);
  return page;
}
export const hub = (page: Page) => page.locator("[data-rail-apps]").click();
/** The page of the app on screen. GOAT keeps those of other threads, where nobody reaches them. */
export const frameSelector = (app: App) => 'iframe[data-goat-app-frame="' + app.id + '"]:not([inert] *)';
/** The page of the app itself, which a host may wrap in a page of its own. */
export async function frameOf(page: Page, app: App): Promise<Frame> {
  await page.locator(frameSelector(app) + '[data-shown="true"]').waitFor();
  const outer = await (await page.locator(frameSelector(app)).elementHandle())?.contentFrame();
  if (!outer) throw new Error("the app has no frame");
  let found: Frame | undefined;
  await expect.poll(async () => {
    for (const frame of [outer, ...outer.childFrames()]) if (await frame.evaluate(() => "goat" in window)) found = frame;
    return found !== undefined;
  }).toBe(true);
  return found!;
}
export async function openTab(page: Page, app: App): Promise<Frame> {
  await hub(page);
  await page.locator('[data-sidebar-app="' + app.id + '"]').click();
  return ready(await frameOf(page, app), app);
}
export async function ready(frame: Frame, app: App) {
  await frame.locator(app.id === CANVAS.id ? '[data-layer-id="demo-hero"]' : ".app").first().waitFor();
  return frame;
}
export const stored = (frame: Frame, key: string) => frame.evaluate((name) => window.goat.storage.getWithRev(name), key);
export const storedKeys = (frame: Frame, prefix = "") => frame.evaluate((start) => window.goat.storage.keys(start), prefix);
export async function shot(page: Page, name: string) {
  mkdirSync(SHOTS, { recursive: true });
  await page.screenshot({ path: join(SHOTS, name + ".png") });
}
export const canvasSaved = (frame: Frame) => expect(frame.getByTestId("save-status")).toHaveText("Saved");
/** Changes the text of a layer the way a person does. */
export async function retype(frame: Frame, old: string | RegExp, text: string) {
  const layer = frame.locator("[data-layer-id]", { hasText: old }).last();
  await layer.dblclick({ force: true });
  await frame.page().keyboard.press("ControlOrMeta+a");
  await frame.page().keyboard.insertText(text);
  await frame.page().keyboard.press("Enter");
}
export const writer = (frame: Frame) => frame.getByLabel("원고 본문");
export async function startWriting(frame: Frame) {
  await frame.getByRole("button", { name: "쓰기", exact: true }).click();
  await writer(frame).waitFor();
}
export const novelSaved = (frame: Frame) => expect(frame.locator(".app")).toHaveAttribute("data-pending", "false");
/** Types Hangul with a composition, as an input method does. */
export async function compose(page: Page, frame: Frame, steps: readonly string[]) {
  await writer(frame).focus();
  await page.keyboard.press("ControlOrMeta+End");
  const input = await page.context().newCDPSession(page);
  for (const text of steps) {
    const saved = page.waitForResponse((answer) => answer.url().endsWith("/api/artifacts/storage/set") && answer.ok());
    await input.send("Input.imeSetComposition", { text, selectionStart: text.length, selectionEnd: text.length });
    // A save while the syllable is open must neither end nor change it.
    await saved;
    await expect(writer(frame)).toHaveValue(new RegExp(text + "$"));
  }
  await input.send("Input.insertText", { text: steps.at(-1)! });
}
/** What the person sees in the question before something is deleted or a page loads again. */
export const question = (page: Page) => page.getByRole("alertdialog").or(page.getByRole("dialog"));
export const said = (answer: AgentAnswer | undefined) => (answer ? answer.path + " " + answer.text : "no answer");

/** A small app in a folder of its own, for what the public apps do not do. */
export function localApp(rig: AppsRig, id: string, change: (manifest: Record<string, any>) => void = () => {}) {
  const path = join(rig.dir, "apps", id);
  mkdirSync(join(path, "dist"), { recursive: true });
  const manifest: Record<string, any> = {
    schemaVersion: 1, id, slug: id.replaceAll("-", "_"), name: "Notes " + id, description: "Notes of this test.", version: "0.1.0", minGoatVersion: "0.1.5", level: 1,
    runtime: { entry: "dist/index.html", bundleMaxBytes: 1_000_000, wasm: false },
    ui: { slots: ["rail", "sidebar", "right_dock", "tab"], defaultSlot: "right_dock", icon: "apps" },
    permissions: { storage: true, composerChip: true, network: false, localAgent: true, bots: false, externalAcp: false },
    mcp: { namespace: "app." + id.replaceAll("-", "_"), tools: [{ name: "echo", description: "Says it back.", readOnly: true, inputSchema: { type: "object", properties: { text: { type: "string" } }, additionalProperties: false } }] },
  };
  change(manifest);
  writeFileSync(join(path, "goat-app.json"), JSON.stringify(manifest));
  writeFileSync(join(path, "dist/index.html"), "<!doctype html><title>Notes</title><main class='app'>Notes</main><script>goat.tools.handle('echo', args => ({ said: args.text }))</script>");
  return { path, edit: (file: string, next: (text: string) => string) => writeFileSync(join(path, file), next(readFileSync(join(path, file), "utf8"))) };
}
