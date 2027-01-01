// Before GOAT quits or a window closes, the apps in it store what was done in them last (appPages.ts).
import type { BrowserWindow, WebContents } from "electron";

/** Longer than a window waits for its apps. */
const ANSWER_MS = 4_500;

/** An update asks several times. A window that did not answer once is not waited for again right after it. */
const AGAIN_MS = 15_000;
/** macOS takes less to bring a window back from full screen. */
const FULL_SCREEN_MS = 1_500;
type AppContents = Pick<WebContents, "isDestroyed" | "executeJavaScript">;
type AppWindow = Pick<BrowserWindow, "isDestroyed" | "isVisible" | "isFullScreen" | "setFullScreen" | "hide" | "show" | "close" | "on" | "once"> & {
  readonly webContents: AppContents & Pick<WebContents, "setBackgroundThrottling" | "once">;
};
const silentSince = new WeakMap<AppContents, number>();

const asks = (event: "goat2:before-quit" | "goat2:before-close") => `(async () => {
  const waits = [];
  window.dispatchEvent(new CustomEvent("${event}", { detail: { waits } }));
  await Promise.all(waits);
})()`;
const SHOWN_AGAIN = 'window.dispatchEvent(new Event("goat2:shown-again"))';

async function atMost(ms: number, done: Promise<unknown>, late?: () => void): Promise<void> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  await Promise.race([done, new Promise<void>((resolve) => { timer = setTimeout(() => { late?.(); resolve(); }, ms); })]);
  clearTimeout(timer);
}

async function finish(contents: AppContents, script: string, gone?: Promise<void>): Promise<void> {
  if (contents.isDestroyed() || Date.now() - (silentSince.get(contents) ?? -Infinity) < AGAIN_MS) return;
  const answer = contents.executeJavaScript(script).catch(() => undefined);
  await atMost(ANSWER_MS, gone ? Promise.race([answer, gone]) : answer, () => silentSince.set(contents, Date.now()));
}

/** A window that does not answer, or has nothing to wait for, never holds the quit for longer. */
export async function finishWindows(contents: readonly AppContents[]): Promise<void> {
  await Promise.all(contents.map((one) => finish(one, asks("goat2:before-quit"))));
}

const goesOn = ({ webContents }: AppWindow) => void webContents.executeJavaScript(SHOWN_AGAIN).catch(() => undefined);

/**
 * Takes a window off the screen and then waits for its apps: many store an open text field only when they hear that
 * nobody sees them any more. Answers whether nobody showed the window again meanwhile.
 */
async function putAway(win: AppWindow): Promise<boolean> {
  if (win.isDestroyed() || win.webContents.isDestroyed()) return true;
  let isAway = true, watch: ReturnType<typeof setInterval> | undefined;
  const over = new Promise<void>((resolve) => {
    const shown = () => {
      if (!isAway || win.isDestroyed()) return;
      isAway = false;
      goesOn(win);
      resolve();
    };
    win.once("show", shown);
    win.webContents.once("destroyed", () => resolve());
    // macOS says nothing of a window that comes back within a moment.
    watch = setInterval(() => { if (isHidden && !win.isDestroyed() && win.isVisible()) shown(); }, 50);
  });
  let isHidden = false;
  // A full screen window that is only hidden leaves an empty space behind on macOS.
  if (win.isFullScreen()) {
    await atMost(FULL_SCREEN_MS, new Promise<void>((resolve) => {
      win.once("leave-full-screen", () => resolve());
      win.setFullScreen(false);
    }));
  }
  if (!win.isDestroyed()) {
    // Without this the page of a window that an agent works in would go on as if it was seen.
    win.webContents.setBackgroundThrottling(true);
    win.hide();
    isHidden = true;
    await finish(win.webContents, asks("goat2:before-close"), over);
  }
  clearInterval(watch);
  return isAway;
}

/** For a quit that nobody can stop any more, except an error. The answer then brings the windows back. */
export async function putWindowsAway(windows: readonly AppWindow[]): Promise<() => void> {
  const seen = windows.filter((win) => !win.isDestroyed() && win.isVisible());
  await Promise.all(windows.map(putAway));
  return () => {
    for (const win of windows) {
      if (win.isDestroyed()) continue;
      if (seen.includes(win)) win.show();
      goesOn(win);
    }
  };
}

/** A window that is closed is gone for the person at once, and ends when its apps are done. Shown again before that, it goes on. */
export function closeWhenStored(win: AppWindow, { isQuitting, onAway }: { readonly isQuitting: () => boolean; readonly onAway: () => void }): void {
  let state: "open" | "away" | "done" = "open";
  win.on("close", (event) => {
    // A quit has waited already, and a window that stayed would end it.
    if (state === "done" || isQuitting() || win.webContents.isDestroyed()) return;
    event.preventDefault();
    if (state === "away") return;
    state = "away";
    onAway();
    void putAway(win).then((isAway) => {
      state = isAway ? "done" : "open";
      if (isAway && !win.isDestroyed()) win.close();
    });
  });
}
