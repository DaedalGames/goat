// Keeps the keyboard where the person has it. Chromium lets a page focus itself by script for five seconds after the person
// pressed it, also when it is hidden or inert by then, and the next keys of the person would go into the app. The script of
// the page (bootstrap.rs) and appPages.ts prevent that. What still gets through, and an older host's page, loses it here.
const TAB_MS = 1_000;

/** `root` holds the pages of all apps. */
export function keepTypingFocus(root: HTMLElement): () => void {
  const controller = new AbortController();
  const listening = { capture: true, signal: controller.signal };
  let last: HTMLElement | null = null;
  let tabbedAt = -Infinity;
  const check = () => {
    const page = document.activeElement;
    if (!(page instanceof HTMLIFrameElement) || !root.contains(page)) return;
    // The pointer rests on a page that the person presses, and nobody can press or reach one that is not on screen.
    const isGiven = !page.closest("[inert]") && (page.matches(":hover") || performance.now() - tabbedAt < TAB_MS);
    if (isGiven) return;
    page.blur();
    if (last?.isConnected) last.focus({ preventScroll: true });
  };
  // Chromium tells of the change first and then names the page as the one with the focus.
  const soon = () => { setTimeout(check); };
  document.addEventListener("focusin", ({ target }) => {
    if (target instanceof HTMLElement && !root.contains(target)) last = target;
    else soon();
  }, listening);
  document.addEventListener("focusout", soon, listening);
  document.addEventListener("keydown", (event) => { tabbedAt = event.key === "Tab" ? performance.now() : -Infinity; }, listening);
  window.addEventListener("blur", soon, { signal: controller.signal });
  return () => controller.abort();
}
