// CAPTCHAs and bot challenges. Only a person answers one: an observation names it, and nothing that could act on the page is
// sent while it shows. The direct engine does the same in crates/goat2-host-screen/src/direct_cdp/challenge.rs.
import type { AgentTabRef, AutomationPort } from "../preview/automation/AutomationPort.ts";

/** Reading, leaving the page and the person's own input stay possible. A saved login or secret keeps its own checks. */
const COULD_ACT: ReadonlySet<string> = new Set([
  "click", "type_text", "press_key", "set_value", "select", "drag", "upload", "evaluate", "wait_for_function", "route", "clear_storage",
]);

type Port = Pick<AutomationPort, "visibleChallenge">;

export const heldByChallenge = async (port: Port, op: string, ref: AgentTabRef): Promise<boolean> =>
  COULD_ACT.has(op) && (await port.visibleChallenge?.(ref)) != null;

/** The observation, with the challenge the page shows. */
export async function withChallenge(port: Port, ref: AgentTabRef, value: Record<string, unknown>): Promise<Record<string, unknown>> {
  const challenge = await port.visibleChallenge?.(ref);
  return challenge ? { ...value, challenge } : value;
}
