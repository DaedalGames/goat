// What a person does at the window, for the cases about who has the keyboard. Playwright sends its input over CDP, which
// moves no focus between the window and the view of an app, just like an agent's. With views it therefore comes from the
// X server, and a composition goes to the contents that have the keyboard by then.
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import type { ElectronApplication, Locator, Page } from "@playwright/test";

const xdotool = (...args: string[]) => promisify(execFile)("xdotool", args);
const KEYS: Record<string, string> = { ControlOrMeta: "ctrl", Shift: "shift" };

/** Where the contents of a page are on the screen. */
function placeOf(desktop: ElectronApplication, url: string) {
  return desktop.evaluate(({ BrowserWindow }, address) => {
    for (const win of BrowserWindow.getAllWindows()) {
      const { x, y } = win.getContentBounds();
      if (win.webContents.getURL() === address) return { x, y };
      for (const child of win.contentView.children) {
        const view = child as Electron.WebContentsView;
        if (view.webContents?.getURL() === address) return { x: x + view.getBounds().x, y: y + view.getBounds().y };
      }
    }
    return null;
  }, url);
}

export interface Person {
  /** In the middle, or that far from its corner. */
  press(target: Locator, at?: { x: number; y: number }): Promise<void>;
  /** Looks where something is, to press there later without asking the app, which may be busy by then. */
  aim(target: Locator): Promise<() => Promise<void>>;
  key(name: string): Promise<void>;
  type(text: string): Promise<void>;
  /** Hangul as an input method gives it, one state after the other, and then the text. */
  compose(states: readonly string[], text: string): Promise<void>;
}

/** With `desktop`, whose apps have views, the input is real. */
export function personAt(page: Page, desktop?: ElectronApplication): Person {
  const composeIn = async (target: Page, states: readonly string[], text: string) => {
    const keys = await target.context().newCDPSession(target);
    for (const state of states) {
      await keys.send("Input.imeSetComposition", { text: state, selectionStart: state.length, selectionEnd: state.length });
      await page.waitForTimeout(12);
    }
    await keys.send("Input.insertText", { text });
    await keys.detach();
  };
  if (!desktop) return {
    press: (target, position) => target.click(position && { position }),
    async aim(target) {
      const box = await target.boundingBox();
      if (!box) throw new Error("nothing to press there");
      return () => page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
    },
    key: (name) => page.keyboard.press(name),
    async type(text) { for (const letter of text) { await page.keyboard.type(letter); await page.waitForTimeout(8); } },
    compose: (states, text) => composeIn(page, states, text),
  };
  const aim = async (target: Locator, at?: { x: number; y: number }) => {
    const box = await target.boundingBox(), place = await placeOf(desktop, target.page().url());
    if (!box || !place) throw new Error("nothing to press there");
    const x = place.x + box.x + (at?.x ?? box.width / 2), y = place.y + box.y + (at?.y ?? box.height / 2);
    return async () => { await xdotool("mousemove", String(Math.round(x)), String(Math.round(y)), "click", "1"); };
  };
  return {
    press: async (target, at) => { await (await aim(target, at))(); },
    aim,
    key: async (name) => { await xdotool("key", name.split("+").map((part) => KEYS[part] ?? part).join("+")); },
    type: async (text) => { await xdotool("type", "--delay", "12", text); },
    async compose(states, text) {
      const url = await desktop.evaluate(({ webContents }) => webContents.getAllWebContents().find((contents) => contents.isFocused())?.getURL());
      const target = desktop.context().pages().find((each) => each.url() === url);
      if (!target) throw new Error("nothing has the keyboard");
      await composeIn(target, states, text);
    },
  };
}
