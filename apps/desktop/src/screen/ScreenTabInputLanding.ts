// Where typed input lands: the field a target names, whether the click that focuses it reaches it, and whether the
// keyboard goes to it afterwards.
import type { AgentTabRef, AutomationPort, CdpLease } from "../preview/automation/AutomationPort.ts";
import type { Observation, ScrollOffset } from "../preview/automation/Observation.ts";
import { retryOnLadder } from "../preview/automation/ActionabilityRetry.ts";
import { scrollClearOfSticky } from "./ScreenTabClickTarget.ts";
import { quadCenter, raceWithTimeout } from "./ScreenTabInput.ts";
import { isRefusal, refused, resolveTargetNode, toLayoutCssPoint, type ScreenTabOutcome, type ScreenTabTarget } from "./ScreenTabVerify.ts";
import type { FieldNode } from "./ScreenTabHumanEdits.ts";

type Point = { readonly x: number; readonly y: number };
export type TargetPoint = Point & { readonly backendNodeId?: number; readonly frameId?: string };

/** What a point can name for certain. A container around the point says nothing about what the point itself takes. */
const CONTROL_ROLES: ReadonlySet<string> = new Set(["button", "link", "checkbox", "radio", "switch", "tab", "menuitem", "option", "slider"]);

const FOCUS_READS = 5;
const FOCUS_READ_MS = 25;

const inFrame = (frameId: string | undefined) => (frameId !== undefined ? { frameId } : {});

/** Where a resolved node's center is now (it may have moved since it was resolved); a point target stays put. */
export async function readNodeCenter<T extends TargetPoint>(
  lease: CdpLease,
  point: T,
): Promise<T | null> {
  if (point.backendNodeId === undefined) return point;
  const quads = await lease.send("DOM.getContentQuads", {
    backendNodeId: point.backendNodeId,
    ...inFrame(point.frameId),
  });
  if (isRefusal(quads)) return null;
  const list = quads.result["quads"];
  if (!Array.isArray(list)) return null;
  // No quads: the node has no box any more (it left the layout), so there is nothing to press on.
  const center = list.length > 0 ? quadCenter(list[0]) : null;
  return center ? { ...point, ...center } : null;
}

/** Only a fresh, positive hit on the original node can clear a known obstruction. */
export async function recoverOccluded(
  port: AutomationPort, lease: CdpLease, tabRef: AgentTabRef, point: TargetPoint, blocked: "occluded" | "occluded_by_sticky",
  button: "left" | "right", { now, deadline }: { now: () => number; deadline: number }, until?: number,
): Promise<TargetPoint | ScreenTabOutcome> {
  const covered = refused("scrolled_occluded");
  if (point.backendNodeId === undefined || !port.probeClickTarget) return covered;
  const node = { backendNodeId: point.backendNodeId, ...inFrame(point.frameId) };
  let sticky = blocked === "occluded_by_sticky";
  return retryOnLadder<TargetPoint | ScreenTabOutcome>({
    now, until, retry: (answer) => answer === covered,
    attempt: async () => {
      if (now() >= deadline) return covered;
      if (sticky && await scrollClearOfSticky(port, tabRef, node)) {
        const settling = (port as AutomationPort & { settleFrame?(ref: AgentTabRef, frameId?: string): Promise<void> }).settleFrame?.(tabRef, node.frameId);
        if (settling) await raceWithTimeout(settling, Math.min(100, Math.max(1, deadline - now())));
      }
      const at = await readNodeCenter(lease, point);
      if (!at) return refused("scrolled_occluded");
      const hit = await port.probeClickTarget?.(tabRef, node, { point: { x: at.x, y: at.y }, deadlineAt: deadline });
      if (!hit || isRefusal(hit)) return refused("scrolled_occluded");
      if (hit.state === "visible" || (button === "left" && hit.state === "via_label")) return at;
      if (hit.state === "not_in_viewport") return refused("scrolled_not_in_viewport");
      sticky = hit.state === "occluded_by_sticky";
      return covered;
    },
  });
}

const lands = async (port: AutomationPort, tabRef: AgentTabRef, node: FieldNode, point: Point): Promise<boolean> => {
  const probed = await port.probeClickTarget?.(tabRef, node, { point: { x: point.x, y: point.y } });
  return probed !== undefined && !isRefusal(probed) && (probed.state === "visible" || probed.state === "via_label");
};

async function controlAtPoint(port: AutomationPort, tabRef: AgentTabRef, target: Extract<ScreenTabTarget, { kind: "point" }>): Promise<FieldNode | undefined> {
  const point = toLayoutCssPoint(port, tabRef, target.point);
  if (!point || typeof port.probeClickTarget !== "function") return undefined;
  const obs = await port.observe(tabRef);
  if (isRefusal(obs)) return undefined;
  const { scroll } = obs as Observation & { readonly scroll?: ScrollOffset };
  const x = point.x + (scroll?.x ?? 0), y = point.y + (scroll?.y ?? 0);
  const around = obs.elements
    .flatMap(({ bounds, ...el }) => (bounds && (el.field || CONTROL_ROLES.has(el.role)) ? [{ el, bounds }] : []))
    .filter(({ bounds: b }) => x >= b.x && x <= b.x + b.width && y >= b.y && y <= b.y + b.height)
    .toSorted((a, b) => a.bounds.width * a.bounds.height - b.bounds.width * b.bounds.height);
  for (const { el } of around) {
    const node = { backendNodeId: el.backendNodeId, ...inFrame(el.frameId) };
    if (await lands(port, tabRef, node, point)) return node;
  }
  return undefined;
}

/** The element a typed input goes to, so its kind is checked before any input. A point may name none. */
export async function resolveFieldNode(port: AutomationPort, tabRef: AgentTabRef, target: ScreenTabTarget): Promise<{ readonly node: FieldNode | undefined } | ScreenTabOutcome> {
  if (target.kind === "point") return { node: await controlAtPoint(port, tabRef, target) };
  const node = await resolveTargetNode(port, tabRef, target);
  return "kind" in node ? node : { node };
}

const activeTakesNoText = async (port: AutomationPort, tabRef: AgentTabRef): Promise<boolean> => {
  const active = await port.classifyEditableInput?.(tabRef);
  return active !== undefined && isRefusal(active) && active.reason === "field_mismatch";
};

/** An unverified named target must not deliver keys to the page's previous focus. */
export async function focusLost(port: AutomationPort, tabRef: AgentTabRef, point: TargetPoint, named: FieldNode | undefined, needsField: boolean): Promise<ScreenTabOutcome | null> {
  const node = point.backendNodeId !== undefined ? { backendNodeId: point.backendNodeId, ...inFrame(point.frameId) } : named;
  // A page may move the focus a moment after the click.
  for (let left = FOCUS_READS; ; left -= 1) {
    const probed = await port.actionProbe?.(tabRef, { ...node, readDialog: true });
    if (probed === undefined || isRefusal(probed)) return node ? refused("focus_mismatch") : null;
    if (probed.dialogOpen === true) return { kind: "unknown", reason: "lost_channel" };
    const { target } = probed;
    const holds = node
      ? target?.exists && target.states?.includes("focused")
      : !needsField || !(await activeTakesNoText(port, tabRef));
    if (holds) return null;
    if (left <= 1) return refused("focus_mismatch");
    await new Promise((resolve) => setTimeout(resolve, FOCUS_READ_MS));
  }
}
