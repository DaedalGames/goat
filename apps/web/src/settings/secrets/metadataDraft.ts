// What the edit form of a Vault item sends: only what the person changed, so that a kind or rule this window does not know
// stays as it is.
import type { SecretMetadataPatch, VaultAgentAccessPolicyKnown } from "@goat2/contracts-rs";
import type { SecretEntry } from "./types.ts";

export const AGENT_RULES = ["auto_use", "ask_every_time", "always_ask_once", "never_share"] as const satisfies readonly VaultAgentAccessPolicyKnown[];

/** The host takes no more than this for one API key. */
export const MAX_ALLOWED_HOSTS = 20;

export interface MetadataDraft {
  readonly name: string;
  readonly description: string;
  /** Only a plain value and an API key can become each other. */
  readonly isApiKey: boolean;
  /** The current rule, or "" while nobody has chosen one. */
  readonly agentAccess: string;
  readonly hosts: string;
}

export function canChangeKind({ itemKind }: SecretEntry): boolean {
  return itemKind === undefined || itemKind === "secret" || itemKind === "api_key";
}

/** Nobody lets an agent pay without being asked: the host refuses that rule for a card. */
export function rulesFor({ itemKind }: SecretEntry): readonly VaultAgentAccessPolicyKnown[] {
  return itemKind === "payment_card" ? AGENT_RULES.filter((rule) => rule !== "auto_use") : AGENT_RULES;
}

export function draftOf(entry: SecretEntry): MetadataDraft {
  return {
    name: entry.name,
    description: entry.description ?? "",
    isApiKey: entry.itemKind === "api_key",
    agentAccess: entry.agentAccess ?? "",
    hosts: (entry.allowedHosts ?? []).join("\n"),
  };
}

export function hostsIn(text: string): readonly string[] {
  const hosts = text.split(/[\s,]+/).map((host) => host.toLowerCase().replace(/\.$/, ""));
  return [...new Set(hosts.filter(Boolean))];
}

/** A plain host name. The host also refuses addresses and names under which anybody can register. */
export function isHostName(host: string): boolean {
  return host.includes(".") && !/[:/@?#\\*%]/.test(host);
}

export function metadataPatch(entry: SecretEntry, draft: MetadataDraft): SecretMetadataPatch {
  const before = draftOf(entry);
  const name = draft.name.trim();
  const description = draft.description.trim();
  const rule = AGENT_RULES.find((known) => known === draft.agentAccess);
  // A plain value has no other sites, and the host refuses the change of kind while there are some.
  const hosts = draft.isApiKey ? hostsIn(draft.hosts) : [];
  return {
    ...(name !== before.name ? { name } : {}),
    ...(description !== before.description ? { description } : {}),
    ...(draft.isApiKey !== before.isApiKey ? { itemKind: draft.isApiKey ? "api_key" as const : "secret" as const } : {}),
    ...(rule && rule !== before.agentAccess ? { agentAccess: rule } : {}),
    ...(hosts.join() !== hostsIn(before.hosts).join() ? { allowedHosts: [...hosts] } : {}),
  };
}
