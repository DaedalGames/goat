// What the host may ask of an attached tab, and which of the tab's events it gets back.
// The broker checks the same list of names (crates/goat2-host-screen/src/chrome_bridge/broker_allowlist.rs).

import attachedCdpMethods from "@goat2/browser-core/shared/attachedCdpMethods.json" with { type: "json" };
import type { AttachedTabRuntime, TabDebuggerState } from "./debuggerPolicy.ts";
import { isRecord, type CommandEffect } from "./protocol.ts";
import { classifySensitivePageUrl, isSensitiveSurfaceMutation } from "./sensitiveSurface.ts";

const ALLOWED_METHODS: ReadonlySet<string> = new Set(attachedCdpMethods);

/** A drag carrying files or a URI list drops local files or links on the page (the desktop's lease schema refuses both). */
function dragCarriesFilesOrLinks(params?: Record<string, unknown>): boolean {
  const data = params?.["data"];
  if (!data || typeof data !== "object") return false;
  const record = data as { readonly files?: unknown; readonly items?: unknown };
  if (record.files !== undefined) return true;
  return (
    Array.isArray(record.items) &&
    record.items.some((item: unknown) => {
      const mime = item && typeof item === "object" ? (item as { readonly mimeType?: unknown }).mimeType : undefined;
      return typeof mime === "string" && mime.toLowerCase() === "text/uri-list";
    })
  );
}

const CLIPBOARD_KEYS: ReadonlyMap<number, string> = new Map([[67, "c"], [86, "v"], [88, "x"], [45, "insert"], [46, "delete"]]);

/**
 * Whether an input copies, cuts or pastes. A middle click pastes on Linux and opens links in new tabs elsewhere. Chrome
 * edits by the key code, which follows the layout. The physical key counts only where nothing else names the key.
 */
export function touchesClipboard(method: string, params: Record<string, unknown> = {}): boolean {
  const type = params["type"];
  if (method === "Input.dispatchMouseEvent") {
    if (params["button"] === "middle") return type === "mousePressed" || type === "mouseReleased";
    return type === "mousePressed" && (Number(params["buttons"]) & 4) !== 0;
  }
  if (method !== "Input.dispatchKeyEvent" || (type !== "keyDown" && type !== "rawKeyDown")) return false;
  const commands = Array.isArray(params["commands"]) ? params["commands"] : [];
  if (commands.some((command) => /^(?:copy|cut|paste)/iu.test(String(command)))) return true;
  const modifiers = Number(params["modifiers"]) || 0;
  // Control with Alt is AltGr, which types a character.
  const [isAlt, isControl, isShift] = [(modifiers & 1) !== 0, (modifiers & 3) === 2, (modifiers & 8) !== 0];
  const isCommand = isControl || (modifiers & 4) !== 0;
  const [key, keyCode] = [String(params["key"] ?? ""), Number(params["windowsVirtualKeyCode"]) || 0];
  const isNamed = keyCode !== 0 || (key !== "Unidentified" && /^[!-~]+$/u.test(key));
  const names = [key, CLIPBOARD_KEYS.get(keyCode), isNamed ? "" : String(params["code"] ?? "").replace(/^Key/u, "")];
  return names.some((name) => {
    const pressed = name?.toLowerCase();
    if (pressed === "insert") return !isAlt && (isShift || isControl);
    return pressed === "delete" ? isShift && !isAlt : isCommand && (pressed === "c" || pressed === "v" || pressed === "x");
  });
}

/** Input that starts something on the page. What ends it (a release, a cancelled drag) belongs to any page. */
function startsInput(method: string, params: Record<string, unknown> = {}): boolean {
  if (method === "Input.insertText" || method === "DOM.setFileInputFiles") return true;
  const type = params["type"];
  return method.startsWith("Input.dispatch") && type !== "mouseReleased" && type !== "keyUp" && type !== "dragCancel";
}

/**
 * Whether the page this command was meant for has been replaced. The host names a document, and an unknown one on either
 * side means it has not. A page also counts as replaced once it, or a frame in it, navigated since it was checked for
 * secret fields: that check says nothing about the next page.
 */
export function isForReplacedPage(runtime: AttachedTabRuntime, method: string, params: Record<string, unknown> | undefined, { effect, loaderId }: { readonly effect: CommandEffect; readonly loaderId: string | undefined }, checkedAt: number): boolean {
  const starts = startsInput(method, params);
  if (starts && loaderId !== undefined && runtime.mainLoaderId !== null && loaderId !== runtime.mainLoaderId) return true;
  return runtime.navigations !== checkedAt && (starts || (!method.startsWith("Input.") && isSensitiveSurfaceMutation(method, params, effect)));
}

/** Whether the host may send this command. Anything not on the list is refused, also methods Chrome adds later. */
export function isAllowedCdpMethod(method: string, params?: Record<string, unknown>): boolean {
  if (!ALLOWED_METHODS.has(method)) return false;
  switch (method) {
    case "Page.createIsolatedWorld":
      // Chrome reads the misspelled name, and later versions may read the other.
      return params?.["grantUniveralAccess"] !== true && params?.["grantUniversalAccess"] !== true;
    case "Input.dispatchDragEvent":
      return !dragCarriesFilesOrLinks(params);
    case "Network.enable":
      return params?.["enableDurableMessages"] !== true;
    default:
      return true;
  }
}

/** Follows the main frame: its document, and whether live frames of it are held back. */
export function trackMainFrame(runtime: AttachedTabRuntime, sessionId: string | undefined, method: string, params: Record<string, unknown>, isBlocked: boolean): void {
  if (method === "Page.frameNavigated") runtime.navigations += 1;
  // A picture shows every frame, so a blocked one inside the page counts until the page itself is replaced.
  if (isBlocked && method === "Page.frameNavigated") runtime.isPageBlocked = true;
  if (sessionId !== undefined) return;
  const frame = method === "Page.frameNavigated" && isRecord(params["frame"]) && params["frame"]["parentId"] === undefined ? params["frame"] : null;
  if (frame) {
    runtime.mainLoaderId = typeof frame["loaderId"] === "string" ? frame["loaderId"] : null;
    runtime.isPageBlocked = isBlocked;
  }
  const isSamePage = method === "Page.navigatedWithinDocument" && params["frameId"] === runtime.mainFrameId;
  const url = frame ? frame["url"] : isSamePage ? params["url"] : undefined;
  if (typeof url === "string") runtime.isPageSensitive = classifySensitivePageUrl(url) !== null;
}

/** A live frame shows whatever the person does, so none leaves once they have the tab. Log entries hold unmasked text. */
export function mayForwardEvent(method: string, runtime: AttachedTabRuntime | undefined, state: TabDebuggerState): boolean {
  if (method === "Log.entryAdded") return false;
  return method !== "Page.screencastFrame" || (runtime !== undefined && state === "attached" && !runtime.isPageSensitive && !runtime.isPageBlocked);
}
