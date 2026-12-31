// GOAT Apps end to end: the built web app, a real host on an empty data folder, and the two public apps at their pinned commits.
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test as base, type FrameLocator, type Page } from "@playwright/test";
import { AppsRig } from "./support/goatAppsHost.ts";

const CANVAS = { id: "goat-canvas", ns: "app.goat_canvas", repoUrl: "https://github.com/goat-si/goat-canvas", commitSha: "505c6253089a5019d3508316af9a3fa717702866" };
const NOVEL = { id: "goat-novel", ns: "app.goat_novel", repoUrl: "https://github.com/goat-si/goat-novel", commitSha: "7e85fc36be2fea1fd9333cac0dc28fb7e13f7ed7" };
const SHOTS = join(import.meta.dirname, ".results-goat-apps-real/shots");

const test = base.extend<{ rig: AppsRig }>({
  rig: async ({}, use, info) => {
    const rig = new AppsRig("run-" + info.workerIndex);
    await rig.start();
    await use(rig);
    await rig.stop();
  },
});

async function install(rig: AppsRig, ...apps: ReadonlyArray<typeof CANVAS>) {
  for (const { repoUrl, commitSha } of apps) expect((await rig.rpc("install_github", { repoUrl, commitSha })).json).toMatchObject({ app: { source: { commitSha } } });
}

async function openGoat(page: Page, rig: AppsRig, path = "/") {
  await page.goto(rig.webUrl + path);
  await page.getByRole("button", { name: "Continue without signing in" }).click();
  await page.locator("[data-rail-apps]").waitFor();
}

const frameOf = (page: Page, app: typeof CANVAS): FrameLocator => page.frameLocator('[data-goat-app-frame="' + app.id + '"]');
const shot = async (page: Page, name: string) => { mkdirSync(SHOTS, { recursive: true }); await page.screenshot({ path: join(SHOTS, name + ".png") }); };

test("each app mounts in its places", async ({ page, rig }) => {
  page.on("console", m => console.log(m.type(), m.text().slice(0, 300)));
  page.on("pageerror", e => console.log("pageerror", e.message));
  await install(rig, CANVAS, NOVEL);
  await openGoat(page, rig);
  await shot(page, "start");
  await page.locator("[data-rail-apps]").click();
  await shot(page, "hub");
  for (const app of [CANVAS, NOVEL]) {
    await page.locator('[data-sidebar-app="' + app.id + '"]').click();
    await page.waitForTimeout(5000);
    await shot(page, "tab-" + app.id);
    console.log(app.id, (await frameOf(page, app).locator("body").innerText()).slice(0, 500));
  }
});
