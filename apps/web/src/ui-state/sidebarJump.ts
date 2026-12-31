// Keyboard slots for Cmd+1..9 (inner sidebar) and Cmd+Option+1..9 (far-left rail), read from the DOM in visual order.
import { splitScopedKey } from "@goat2/client/scoped-refs";
import { cloudThreadKeyParts } from "@goat2/client";
import { LOCAL_HOST_ENVIRONMENT_ID, threadKey } from "../host/threadIdentity.ts";
import { JOB_KEY_PREFIX } from "./uiState.ts";

/** Marks a far-left rail destination with its 0-based keyboard slot (Workspace numbers them top to bottom). */
export const RAIL_SLOT_ATTR = "data-rail-slot";

const SPACE_ROW_SELECTOR = "[data-sidebar-spaces] [data-space-row]";

/** Mark sidebar rows with data-sidebar-jump to assign Cmd+1 through Cmd+9 in DOM order outside Threads and Bots. */
export const INNER_SIDEBAR_JUMP_SELECTOR = [
  "[data-sidebar-jump]",
  "button[data-artifact-row]",
  "button[data-inbox-item]",
  "button[data-inbox-card]",
  "button[data-routine-sidebar-item]",
  "button[data-pulls-sidebar-status-item]",
  "button[data-pulls-sidebar-project]",
  "[data-usage-sidebar] button.us-sb-row",
  "button[data-settings-section]",
].join(",");

type QueryDoc = Pick<Document, "querySelectorAll">;

function isUsable(el: HTMLElement): boolean {
  if (el.closest('[hidden], [inert], [aria-hidden="true"]') !== null) return false;
  if ((el as HTMLButtonElement).disabled === true) return false;
  return typeof el.checkVisibility !== "function" || el.checkVisibility({ visibilityProperty: true });
}

function usable(doc: QueryDoc | null | undefined, selector: string): HTMLElement[] {
  if (!doc) return [];
  return Array.from(doc.querySelectorAll<HTMLElement>(selector)).filter(isUsable);
}

/** The Spaces rows the Threads sidebar shows, top to bottom (Cmd+1.. before Pinned and Priority). */
export function visibleSpaceRows(doc: QueryDoc | null | undefined): HTMLElement[] {
  return usable(doc, SPACE_ROW_SELECTOR);
}

/** Keep the section toggle discoverable under aria-hidden because the
 * command palette hides the app while collecting actions. */
export function topSectionsToggle(doc: QueryDoc | null | undefined): HTMLElement | null {
  const shown = (el: HTMLElement) => el.closest("[hidden], [inert]") === null
    && (typeof el.checkVisibility !== "function" || el.checkVisibility({ visibilityProperty: true }));
  return Array.from(doc?.querySelectorAll<HTMLElement>("[data-top-toggle-all]") ?? []).find(shown) ?? null;
}

export function innerSidebarJumpItems(doc: QueryDoc | null | undefined): HTMLElement[] {
  return usable(doc, INNER_SIDEBAR_JUMP_SELECTOR);
}

/** The rail destination at a 0-based slot, or null when the rail has no such slot on screen. */
export function railSlotElement(doc: QueryDoc | null | undefined, index: number): HTMLElement | null {
  return usable(doc, `[${RAIL_SLOT_ATTR}="${index}"]`)[0] ?? null;
}

/** The rail destinations Cmd+Option+1..9 reaches right now, top to bottom (the command palette lists them). */
export function railSlotEntries(doc: QueryDoc | null | undefined): Array<{ readonly index: number; readonly name: string }> {
  const entries: Array<{ index: number; name: string }> = [];
  for (const el of usable(doc, `[${RAIL_SLOT_ATTR}]`)) {
    const index = Number(el.getAttribute(RAIL_SLOT_ATTR));
    const name = el.getAttribute("data-rail-slot-name") ?? "";
    if (Number.isInteger(index) && index >= 0 && index < 9 && name !== "") entries.push({ index, name });
  }
  return entries.toSorted((a, b) => a.index - b.index);
}

const SIDEBAR_THREAD_ORDER_SYMBOL = Symbol.for("goat2.sidebarThreadOrder");

/** The header reads the same result order as Enter and opens the selected thread through ThreadMode. */
export const sidebarNavigation = new WeakMap<Document, {
  search: ((index: number) => boolean) | null;
  open: (key: string) => void;
}>();

export function jumpToSidebarSlot(
  doc: Document | null, slot: number, threadIds: () => readonly string[], open: (key: string) => void,
): boolean {
  const spaces = visibleSpaceRows(doc);
  const space = spaces[slot];
  if (space) {
    space.click();
    return true;
  }
  const index = slot - spaces.length;
  const sidebar = doc ? sidebarNavigation.get(doc) : undefined;
  if (sidebar?.search) return sidebar.search(index);
  const key = threadIds()[index];
  if (!key) return false;
  (sidebar?.open ?? open)(key);
  return true;
}

function threadKeyFromSidebarRow(raw: string): string {
  if (raw.startsWith(JOB_KEY_PREFIX) || cloudThreadKeyParts(raw) !== null) return raw;
  const ref = splitScopedKey(raw);
  if (!ref) return raw;
  return threadKey(ref.localId, ref.environmentId === LOCAL_HOST_ENVIRONMENT_ID ? null : { nodeId: ref.environmentId });
}

export function hasMountedSidebarThreadList(
  doc: Pick<Document, "querySelectorAll"> | null | undefined,
): boolean {
  if (!doc) return false;
  const querySelector = (doc as Partial<Document>).querySelector;
  return typeof querySelector === "function" && querySelector.call(doc, "[data-goat2-thread-list]") !== null;
}

/** Reads visible sidebar thread IDs in display order for Cmd+1..9 thread jumping (v1 THREAD_JUMP_KEYBINDING_COMMANDS). */
export function visibleSidebarThreadIds(doc: Pick<Document, "querySelectorAll"> | null | undefined): string[] {
  if (!doc) return [];
  const listRoot = (doc as Partial<Document>).querySelector?.<HTMLElement>("[data-goat2-thread-list]");
  const virtualOrder = listRoot
    ? (listRoot as unknown as Record<symbol, unknown>)[SIDEBAR_THREAD_ORDER_SYMBOL]
    : undefined;
  if (Array.isArray(virtualOrder)) {
    return virtualOrder.filter((id): id is string => typeof id === "string" && id.length > 0);
  }
  const rows = doc.querySelectorAll<HTMLElement>("[data-goat2-thread-list] :is([data-sidebar-row], [data-top-member], [data-archived-open])");
  const ids = new Set<string>();
  for (const row of rows) {
    if (row.closest('[hidden], [inert], [aria-hidden="true"]')) continue;
    const key = row.dataset.topMember ?? row.dataset.archivedOpen;
    if (key) ids.add(key);
    const raw = row.dataset.sidebarRow;
    if (!raw || raw.endsWith(":more") || raw === "settled:less" || raw.startsWith("shelf:")) continue;
    ids.add(threadKeyFromSidebarRow(raw));
  }
  return [...ids];
}
