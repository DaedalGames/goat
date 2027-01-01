// The requests of agents that are about the page of an app, among those about browser tabs.

/** The id that an agent names the page of an app by, in its own thread. */
export const APP_TAB_PREFIX = "app:";
export const isAppTab = (tabId: string): boolean => tabId.startsWith(APP_TAB_PREFIX);

/**
 * What an agent may do in the page of an app: look at it, and use the mouse and the keyboard. Nothing that leaves the page,
 * reads its requests or runs code in it. Everything that is not named here is refused, also what comes later.
 */
const APP_PAGE_OPS: ReadonlySet<string> = new Set([
  "claim_external_tab", "receipt", "status",
  "observe", "read_page", "screenshot", "verify_state", "wait_for",
  "click", "hover", "drag", "scroll", "type_text", "paste", "press_key", "set_value", "select", "select_text",
]);

const named = (value: unknown): string | null => (typeof value === "string" ? value : null);

/** The id of the tab that a request or a reference names, without its thread. */
export function tabNamed(value: unknown): string | null {
  if (typeof value !== "object" || value === null) return null;
  const { tabId, tabRef } = value as { readonly tabId?: unknown; readonly tabRef?: unknown };
  const id = named(tabId) ?? named((tabRef as { readonly tabId?: unknown } | null | undefined)?.tabId);
  if (id === null || !id.startsWith("[")) return id;
  try {
    const parts: unknown = JSON.parse(id);
    return Array.isArray(parts) ? named(parts[3]) : null;
  } catch {
    return null;
  }
}

/** The operation of a request that this desktop may carry out, or null. */
export function servedOp(request: Readonly<Record<string, unknown>>, known: ReadonlySet<string>): string | null {
  const op = named(request["op"]);
  if (op === null || !known.has(op)) return null;
  return isAppTab(tabNamed(request) ?? "") && !APP_PAGE_OPS.has(op) ? null : op;
}
