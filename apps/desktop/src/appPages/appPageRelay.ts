// The requests of agents that are about the page of an app, among those about browser tabs.
import { isAppTab } from "./appPageGuests.ts";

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

/** The id of the tab that a request names, without its thread. */
function tabOf(request: Readonly<Record<string, unknown>>): string | null {
  const id = named(request["tabId"]) ?? named((request["tabRef"] as { readonly tabId?: unknown } | null | undefined)?.tabId);
  if (id === null || !id.startsWith("[")) return id;
  try {
    const parts: unknown = JSON.parse(id);
    return Array.isArray(parts) ? named(parts[3]) : null;
  } catch {
    return null;
  }
}

export const isForAppPage = (request: Readonly<Record<string, unknown>>): boolean => isAppTab(tabOf(request) ?? "");
export const mayUseInAppPage = (op: unknown): boolean => typeof op === "string" && APP_PAGE_OPS.has(op);
