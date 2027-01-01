// Before GOAT quits, its windows let the apps store what was done in them last (appPages.ts).
import type { WebContents } from "electron";

/** Longer than a window waits for its apps. */
const ANSWER_MS = 4_500;

/** An update asks several times. A window that used up its time once is not waited for again right after it. */
const AGAIN_MS = 15_000;
let ranOutAt = -Infinity;

const SCRIPT = `(async () => {
  const waits = [];
  window.dispatchEvent(new CustomEvent("goat2:before-quit", { detail: { waits } }));
  await Promise.all(waits);
})()`;

/** A window that does not answer, or has nothing to wait for, never holds the quit for longer. */
export async function finishWindows(contents: readonly Pick<WebContents, "isDestroyed" | "executeJavaScript">[]): Promise<void> {
  if (Date.now() - ranOutAt < AGAIN_MS) return;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<void>((resolve) => { timer = setTimeout(() => { ranOutAt = Date.now(); resolve(); }, ANSWER_MS); });
  const asked = contents.filter((one) => !one.isDestroyed()).map((one) => one.executeJavaScript(SCRIPT).catch(() => undefined));
  await Promise.race([Promise.all(asked), late]);
  clearTimeout(timer);
}
