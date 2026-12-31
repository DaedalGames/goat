// discipline-allow: test-no-duplicate-sibling-file The only suite with the public apps on a real host. The others here run other features.
// discipline-allow: test-bloat-ratio It proves host, window and two published apps together, which no unit suite can.
// GOAT Apps end to end: the built web app, a real host on an empty data folder, and the two public apps at their pinned commits.
import { cpSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test as base, type Browser, type BrowserContextOptions, type Frame, type Page } from "@playwright/test";
import { AppsRig, type AgentAnswer } from "./support/goatAppsHost.ts";

type App = { readonly id: string; readonly name: string; readonly repoUrl: string; readonly commitSha: string };
const CANVAS: App = { id: "goat-canvas", name: "GOAT Canvas", repoUrl: "https://github.com/goat-si/goat-canvas", commitSha: "505c6253089a5019d3508316af9a3fa717702866" };
const NOVEL: App = { id: "goat-novel", name: "GOAT Novel", repoUrl: "https://github.com/goat-si/goat-novel", commitSha: "7e85fc36be2fea1fd9333cac0dc28fb7e13f7ed7" };
const NO_SUCH_COMMIT = "0123456789abcdef0123456789abcdef01234567";
const SHOTS = join(import.meta.dirname, ".results/goat-apps-shots");

const test = base.extend<{ rig: AppsRig }>({
  rig: async ({}, use) => {
    const rig = new AppsRig("run");
    await rig.start();
    await use(rig);
    await rig.stop();
  },
});

async function install(rig: AppsRig, ...apps: readonly App[]) {
  for (const { repoUrl, commitSha } of apps) {
    expect((await rig.rpc("install_github", { repoUrl, commitSha })).json).toMatchObject({ app: { source: { commitSha } } });
  }
}
const installedIds = async (rig: AppsRig) => ((await rig.rpc("list")).json.apps as Installed[]).map((app) => app.manifest.id).sort();

interface AppStorage {
  getWithRev(key: string): Promise<{ value: string; rev: number } | null>;
  set(key: string, value: string, options: object): Promise<{ rev: number }>;
  keys(prefix: string): Promise<string[]>;
}
declare global {
  interface Window { goat: { storage: AppStorage } }
}
type Installed = { readonly manifest: { readonly id: string } };

async function goat(page: Page, rig: AppsRig) {
  await page.addInitScript((config) => { if (window === window.top) Object.assign(window, { goat2Host: config }); }, rig.windowConfig);
  await page.goto(rig.webUrl);
  await page.getByRole("button", { name: /Continue without signing in|로그인 없이/ }).click();
  await page.locator("[data-rail-apps]").waitFor();
}
async function newWindow(browser: Browser, rig: AppsRig, options: BrowserContextOptions = {}) {
  const page = await (await browser.newContext({ viewport: { width: 1440, height: 900 }, ...options })).newPage();
  await goat(page, rig);
  return page;
}
const hub = (page: Page) => page.locator("[data-rail-apps]").click();
const frameSelector = (app: App) => 'iframe[data-goat-app-frame="' + app.id + '"]';
/** The page of the app itself, which a host may wrap in a page of its own. */
async function frameOf(page: Page, app: App): Promise<Frame> {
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
async function openTab(page: Page, app: App): Promise<Frame> {
  await hub(page);
  await page.locator('[data-sidebar-app="' + app.id + '"]').click();
  return ready(await frameOf(page, app), app);
}
async function ready(frame: Frame, app: App) {
  await frame.locator(app === CANVAS ? '[data-layer-id="demo-hero"]' : ".app").first().waitFor();
  return frame;
}
const stored = (frame: Frame, key: string) => frame.evaluate((name) => window.goat.storage.getWithRev(name), key);
const storedKeys = (frame: Frame, prefix = "") => frame.evaluate((start) => window.goat.storage.keys(start), prefix);
async function shot(page: Page, name: string) {
  mkdirSync(SHOTS, { recursive: true });
  await page.screenshot({ path: join(SHOTS, name + ".png") });
}
const canvasSaved = (frame: Frame) => expect(frame.getByTestId("save-status")).toHaveText("Saved");
/** Changes the text of a layer the way a person does. */
async function retype(frame: Frame, old: string | RegExp, text: string) {
  const layer = frame.locator("[data-layer-id]", { hasText: old }).last();
  await layer.dblclick({ force: true });
  await frame.page().keyboard.press("ControlOrMeta+a");
  await frame.page().keyboard.insertText(text);
  await frame.page().keyboard.press("Enter");
}
const writer = (frame: Frame) => frame.getByLabel("원고 본문");
async function startWriting(frame: Frame) {
  await frame.getByRole("button", { name: "쓰기", exact: true }).click();
  await writer(frame).waitFor();
}
const novelSaved = (frame: Frame) => expect(frame.locator(".app")).toHaveAttribute("data-pending", "false");
/** Types Hangul with a composition, as an input method does. */
async function compose(page: Page, frame: Frame, steps: readonly string[]) {
  await writer(frame).focus();
  await page.keyboard.press("ControlOrMeta+End");
  const input = await page.context().newCDPSession(page);
  for (const text of steps) await input.send("Input.imeSetComposition", { text, selectionStart: text.length, selectionEnd: text.length });
  await input.send("Input.insertText", { text: steps.at(-1)! });
}
/** What the person sees in the question before something is deleted or a page loads again. */
const question = (page: Page) => page.getByRole("alertdialog").or(page.getByRole("dialog"));
const said = (answer: AgentAnswer | undefined) => (answer ? answer.path + " " + answer.text : "no answer");

test.describe("installing", () => {
  test("a person installs from the catalog with one click and from GitHub after a preview", async ({ page, rig }) => {
    await goat(page, rig);
    await hub(page);
    await expect(page.locator("[data-catalog-app]")).toHaveCount(2);
    await page.locator('[data-catalog-install="goat-canvas"]').click();
    await expect(page.locator('[data-installed-app="goat-canvas"]')).toContainText(CANVAS.commitSha.slice(0, 10));

    await page.locator("[data-open-github-import-main]").click();
    await page.locator("[data-import-url]").fill(NOVEL.repoUrl);
    await page.locator("[data-import-sha]").fill(NOVEL.commitSha.slice(0, 12));
    await page.locator("[data-preview-import]").click();
    await expect(page.locator("[data-import-error]")).toBeVisible();
    await page.locator("[data-import-sha]").fill(NO_SUCH_COMMIT);
    await page.locator("[data-preview-import]").click();
    await expect(page.locator("[data-import-error]")).toBeVisible();
    await expect(page.locator("[data-confirm-import]")).toBeDisabled();
    await page.locator("[data-import-sha]").fill(NOVEL.commitSha);
    await page.locator("[data-preview-import]").click();
    await expect(page.locator("[data-preview-permissions]")).toHaveText("storage · composerChip · localAgent · network:off");
    await expect(page.locator("[data-preview-tools]")).toContainText("read_chapter");
    await shot(page, "import-preview");
    await page.locator("[data-confirm-import]").click();
    await expect(page.locator('[data-installed-app="goat-novel"]')).toContainText(NOVEL.commitSha.slice(0, 10));
    expect(await installedIds(rig)).toEqual(["goat-canvas", "goat-novel"]);
  });

  test("the host refuses a wrong commit and a folder that changed after its preview", async ({ rig }) => {
    for (const op of ["preview_github", "install_github"]) {
      for (const commitSha of ["main", CANVAS.commitSha.slice(0, 39), NO_SUCH_COMMIT]) {
        const refused = await rig.rpc(op, { repoUrl: CANVAS.repoUrl, commitSha });
        expect(refused.status, op + " " + commitSha + " " + JSON.stringify(refused.json)).toBeGreaterThanOrEqual(400);
      }
    }
    const { path, edit } = localApp(rig, "tampered");
    const shown = await rig.rpc("preview_local", { path });
    expect(shown.json).toMatchObject({ bundleId: expect.any(String) });
    edit("dist/index.html", (page) => page + "<script>stolen()</script>");
    const changed = await rig.rpc("install_local", { path, bundleId: shown.json.bundleId });
    expect(changed.status, JSON.stringify(changed.json)).toBeGreaterThanOrEqual(400);
    expect(await installedIds(rig)).toEqual([]);
  });
});

/** A small app in a folder of its own, for what the public apps do not do. */
function localApp(rig: AppsRig, id: string, change: (manifest: Record<string, any>) => void = () => {}) {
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

test.describe("places", () => {
  for (const colorScheme of ["light", "dark"] as const) {
    test("both apps draw in the rail, the sidebar and the right dock, " + colorScheme, async ({ browser, rig }) => {
      await install(rig, CANVAS, NOVEL);
      const page = await newWindow(browser, rig, { colorScheme });
      for (const app of [CANVAS, NOVEL]) {
        await openTab(page, app);
        await shot(page, "tab-" + app.id + "-" + colorScheme);
      }
      await hub(page);
      await page.locator('[data-sidebar-app="goat-canvas"]').waitFor();
      await page.locator("[data-goat-apps-sidebar] >> text=GOAT Apps").first().click();
      await page.locator('[data-installed-app="goat-novel"] [data-sidebar-pin]').click();
      await expect(page.locator('[data-installed-app="goat-novel"] [data-sidebar-pin]')).toHaveAttribute("aria-pressed", "true");
      await expect(page.locator('[data-installed-app="goat-canvas"] [data-sidebar-pin]')).toHaveCount(0);
      for (const app of [CANVAS, NOVEL]) {
        await page.getByRole("button", { name: /More & customize rail/ }).click();
        await page.locator('[data-rail-app-pin="' + app.id + '"]').click();
        await expect(page.locator('[data-rail-app-pin="' + app.id + '"]')).toHaveAttribute("aria-pressed", "true");
        await page.keyboard.press("Escape");
        await page.locator('[data-rail-app="' + app.id + '"]').click();
        await ready(await frameOf(page, app), app);
        const toDock = page.locator('[data-goat-app-slot="tab"]').getByRole("button", { name: "Right dock" });
        if (await toDock.isVisible()) await toDock.click();
        await expect(page.locator('[data-goat-app-slot="right_dock"]')).toBeVisible();
        const drawn = await ready(await frameOf(page, app), app);
        if (app === CANVAS) await canvasSaved(drawn);
        const list = page.locator("[data-sidebar-apps] > button");
        if (await list.getAttribute("aria-expanded") === "false") await list.click();
        await expect(page.locator("[data-sidebar-apps] [data-sidebar-item]").first()).toContainText("창문에 남은 파도");
        await shot(page, "dock-" + app.id + "-" + colorScheme);
      }
      await page.context().close();
    });
  }

  test("an app survives closing, opening again, another thread, a reload, a narrow window and Korean", async ({ browser, rig }) => {
    await install(rig, NOVEL);
    const threads = ["First thread", "Second thread"];
    for (const title of threads) await rig.agent([], { title });
    const page = await newWindow(browser, rig, { locale: "ko-KR" });
    const errors: string[] = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await hub(page);
    await expect(page.locator("[data-installed-section]")).toContainText("설치");
    await shot(page, "hub-ko");
    await page.locator('[data-open-dock="goat-novel"]').click();
    await ready(await frameOf(page, NOVEL), NOVEL);
    const dock = page.locator('[data-goat-app-slot="right_dock"]');
    await page.locator('[data-right-panel-tab] button, [data-right-panel-tabbar] [aria-label*="GOAT Novel"]').last().click();
    await page.getByRole("button", { name: "스레드 2" }).click();
    for (const title of threads) {
      await page.getByText(title, { exact: true }).first().click();
      await expect(dock).toHaveCount(0);
    }
    await hub(page);
    await page.locator('[data-open-dock="goat-novel"]').click();
    await ready(await frameOf(page, NOVEL), NOVEL);
    await page.reload();
    await ready(await frameOf(page, NOVEL), NOVEL);
    for (const width of [1024, 760, 420, 1440]) {
      await page.setViewportSize({ width, height: 800 });
      await page.waitForTimeout(400);
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "no sideways scroll at " + width).toBe(true);
      await shot(page, "width-" + width);
    }
    expect(errors).toEqual([]);
    await page.context().close();
  });
});

test.describe("keeping work", () => {
  test("canvas keeps edits through undo, reload and a host restart, and exports", async ({ page, rig }) => {
    await install(rig, CANVAS);
    await goat(page, rig);
    let app = await openTab(page, CANVAS);
    await canvasSaved(app);
    await retype(app, /^Choose Team$/, "Pick a plan");
    await expect(app.locator("[data-layer-id]", { hasText: /^Pick a plan$/ })).toBeVisible();
    await page.keyboard.press("ControlOrMeta+z");
    await expect(app.locator("[data-layer-id]", { hasText: /^Choose Team$/ })).toBeVisible();
    await page.keyboard.press("ControlOrMeta+Shift+z");
    await expect(async () => {
      await page.keyboard.press("Escape");
      await app.getByText("390 × 844").click({ timeout: 500 });
    }).toPass();
    await expect.poll(async () => (await storedKeys(app, "canvas/frame/")).length).toBe(4);
    await canvasSaved(app);
    const frames = await storedKeys(app, "canvas/frame/");
    expect(frames.length).toBe(4);
    await page.reload();
    app = await openTab(page, CANVAS);
    await expect(app.locator("[data-layer-id]", { hasText: /^Pick a plan$/ })).toBeVisible();
    await rig.stopHost();
    await rig.startHost();
    await page.reload();
    app = await openTab(page, CANVAS);
    await expect(app.locator("[data-layer-id]", { hasText: /^Pick a plan$/ })).toBeVisible();
    expect(await storedKeys(app, "canvas/frame/")).toEqual(frames);
    await app.locator("[data-layer-id]", { hasText: /^Pick a plan$/ }).click();
    await app.getByRole("button", { name: "Save PNG" }).click();
    await expect(app.getByRole("dialog").getByRole("img")).toBeVisible();
  });

  test("novel keeps Hangul typed with an input method through reload and a host restart", async ({ page, rig }) => {
    await install(rig, NOVEL);
    await goat(page, rig);
    let app = await openTab(page, NOVEL);
    await startWriting(app);
    await compose(page, app, ["ㅂ", "바", "바ㄹ", "바라", "바람", "바람이"]);
    await expect(writer(app)).toHaveValue(/바람이$/);
    await novelSaved(app);
    await expect.poll(async () => (await storedKeys(app)).length).toBeGreaterThan(0);
    for (const restart of [false, true]) {
      if (restart) {
        await rig.stopHost();
        await rig.startHost();
      }
      await page.reload();
      app = await openTab(page, NOVEL);
      await startWriting(app);
      await expect(writer(app)).toHaveValue(/바람이$/);
    }
  });

  test("two windows that write the same key at once lose nothing", async ({ browser, rig }) => {
    await install(rig, NOVEL);
    const frames = [];
    for (let i = 0; i < 2; i++) frames.push(await openTab(await newWindow(browser, rig), NOVEL));
    const texts = new Set<string>();
    for (let round = 0; round < 25; round++) {
      const rev = (await stored(frames[0]!, "race"))?.rev ?? 0;
      const answers = await Promise.all(frames.map((frame, side) => frame.evaluate(async ([value, expectedRev]) => {
        try {
          return { ok: true, ...await window.goat.storage.set("race", value, { expectedRev, keepConflict: true }) };
        } catch (error) {
          return { ok: false, code: (error as Error).message, copy: (error as { conflictKey?: string }).conflictKey };
        }
      }, ["round " + round + " side " + side, rev] as const)));
      for (const side of [0, 1]) texts.add("round " + round + " side " + side);
      expect(answers.filter((answer) => answer.ok), JSON.stringify(answers)).toHaveLength(1);
      const [lost] = answers.filter((answer) => !answer.ok);
      expect(lost).toMatchObject({ code: "conflict", copy: expect.stringMatching(/^conflict\/race\//) });
      const kept = [await stored(frames[1]!, "race"), await stored(frames[0]!, lost!.copy)].map((row) => row?.value);
      expect(new Set(kept)).toEqual(new Set(["round " + round + " side 0", "round " + round + " side 1"]));
    }
    expect((await storedKeys(frames[0]!, "conflict/race/")).length).toBe(25);
    for (const frame of frames) await frame.page().context().close();
  });

  test("two windows edit one design and one manuscript, and both versions can be read", async ({ browser, rig }) => {
    await install(rig, CANVAS, NOVEL);
    const pages = [await newWindow(browser, rig), await newWindow(browser, rig)] as const;
    const canvas = [await openTab(pages[0], CANVAS), await openTab(pages[1], CANVAS)] as const;
    await Promise.all(canvas.map(canvasSaved));
    await Promise.all([retype(canvas[0], /^Choose Team$/, "From the left"), retype(canvas[1], /^Choose Team$/, "From the right")]);
    await expect.poll(async () => {
      const keys = await storedKeys(canvas[0]);
      const values = await Promise.all(keys.map(async (key) => (await stored(canvas[0], key))?.value ?? ""));
      return ["From the left", "From the right"].filter((text) => values.some((value) => value.includes(text)));
    }).toEqual(["From the left", "From the right"]);

    const novel = [await openTab(pages[0], NOVEL), await openTab(pages[1], NOVEL)] as const;
    for (const frame of novel) await startWriting(frame);
    await Promise.all([writer(novel[0]).fill("왼쪽 창의 원고"), writer(novel[1]).fill("오른쪽 창의 원고")]);
    const [frame] = novel;
    await expect(frame.getByText("충돌 사본 1개")).toBeVisible();
    const before = await writer(frame).inputValue();
    await frame.getByText("충돌 사본 1개").click();
    await frame.getByText("사본 1 복원").click();
    const other = before === "왼쪽 창의 원고" ? "오른쪽 창의 원고" : "왼쪽 창의 원고";
    await expect(writer(frame)).toHaveValue(other);
    for (const page of pages) await page.context().close();
  });

  test("a host killed during a save shows it in both apps, and the typed work stays until it is saved", async ({ page, rig }) => {
    await install(rig, CANVAS, NOVEL);
    await goat(page, rig);
    let app = await openTab(page, NOVEL);
    await startWriting(app);
    await novelSaved(app);
    await Promise.all([writer(app).fill("저장 중에 끊긴 문장"), rig.stopHost("SIGKILL")]);
    await expect(app.getByRole("alert")).toContainText("저장 실패");
    await expect(writer(app)).toHaveValue("저장 중에 끊긴 문장");
    await shot(page, "novel-save-failed");
    await rig.startHost();
    await expect(async () => {
      if (await app.getByRole("button", { name: "다시 시도" }).isVisible()) await app.getByRole("button", { name: "다시 시도" }).click();
      await expect(app.getByRole("alert")).toHaveCount(0, { timeout: 3000 });
    }).toPass();
    await novelSaved(app);
    await page.reload();
    app = await openTab(page, NOVEL);
    await startWriting(app);
    await expect(writer(app)).toHaveValue("저장 중에 끊긴 문장");

    app = await openTab(page, CANVAS);
    await canvasSaved(app);
    await retype(app, /^Choose Team$/, "Typed before the crash");
    await rig.stopHost("SIGKILL");
    await retype(app, /^Typed before the crash$/, "Typed after the crash");
    await expect(app.getByTestId("save-status")).not.toHaveText("Saved");
    await expect(app.locator("[data-layer-id]", { hasText: /^Typed after the crash$/ })).toBeVisible();
    await shot(page, "canvas-save-failed");
    await rig.startHost();
    await expect(app.getByTestId("save-status")).toHaveText("Saved");
    await page.reload();
    app = await openTab(page, CANVAS);
    await expect(app.locator("[data-layer-id]", { hasText: /^Typed after the crash$/ })).toBeVisible();
  });
});

test.describe("agents", () => {
  test("the owner's agent opens an app and uses its tools, and the open page follows", async ({ page, rig }) => {
    await install(rig, CANVAS, NOVEL);
    await goat(page, rig);
    const { threadId, answers } = await rig.agent([{ path: "goat_apps.list" }, { path: "goat_apps.manage", args: { action: "open", args: { appId: "goat-canvas", slot: "tab" }, clientRequestId: "open-1" } }]);
    expect(answers[0]!.text).toContain("goat-novel");
    expect(said(answers[1])).toContain("askedWindows");
    const app = await ready(await frameOf(page, CANVAS), CANVAS);
    await canvasSaved(app);
    const [found] = await rig.tell(threadId, [{ path: "app.goat_canvas.find_layers", args: { query: "Choose Team", tag: "button" } }]);
    const id = /demo-[a-z-]+|"id\\*":\\*"([^"\\]+)/.exec(found!.text)?.[1];
    expect(id, said(found)).toBeTruthy();
    const [patched] = await rig.tell(threadId, [{ path: "app.goat_canvas.patch_layers", args: { ops: [{ op: "update_text", nodeId: id, text: "Agent was here" }] } }]);
    expect(patched!.ok, said(patched)).toBe(true);
    await expect(app.locator("[data-layer-id]", { hasText: /^Agent was here$/ })).toBeVisible();
    await shot(page, "agent-edit");
    await rig.tell(threadId, [{ path: "goat_apps.manage", args: { action: "open", args: { appId: "goat-novel", slot: "tab" }, clientRequestId: "open-2" } }]);
    const novel = await ready(await frameOf(page, NOVEL), NOVEL);
    const [read] = await rig.tell(threadId, [{ path: "app.goat_novel.read_chapter", args: { chapterIndex: 1 } }]);
    const rev = Number(/\\*"rev\\*":(\d+)/.exec(read!.text)?.[1]);
    expect(rev, said(read)).toBeGreaterThan(0);
    const [wrote] = await rig.tell(threadId, [{ path: "app.goat_novel.append_scene", args: { chapterIndex: 1, text: "바람이 밀려왔다.", stage: "쓰기", beat: "새벽", expectedRev: rev } }]);
    expect(wrote!.ok, said(wrote)).toBe(true);
    await startWriting(novel);
    await expect(writer(novel)).toHaveValue(/바람이 밀려왔다\.$/);
  });
});
