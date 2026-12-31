// Saves or holds the keys of a waiting text and then releases it. Kept apart from the bar, so that no value passes through a
// component.
import type { CommandResult } from "@goat2/client";
import type { ThreadId } from "@goat2/contracts-rs";
import type { HostClient } from "../host/client.ts";
import type { WebTranslationKey } from "../i18n/index.ts";
import type { SecretChipAttrs } from "./composerSecretAtom.ts";
import { releaseWithChips, shieldedValues, shieldProgress, type SecretShield } from "./composerSecretShield.ts";

/** What the bar says when a key got no reference. The text keeps waiting. */
export interface ShieldProblem {
  readonly key: WebTranslationKey;
  readonly name?: string;
  /** The host's own words, shown instead of the text of the key. */
  readonly message?: string;
  readonly cannotHold?: boolean;
}

type Reference = SecretChipAttrs | ShieldProblem;
const isProblem = (answer: Reference): answer is ShieldProblem => "key" in answer;

/** One key after the other. A key that has its reference keeps it, so a retry never saves it a second time. */
async function attachAll(scopeKey: string, shield: SecretShield, refer: (name: string, value: string) => Promise<Reference>): Promise<ShieldProblem | null> {
  const { chips } = shieldProgress(shield.id);
  try {
    for (const [name, value] of shieldedValues(shield.id)) {
      if (chips.has(name)) continue;
      const answer = await refer(name, value);
      if (isProblem(answer)) return answer;
      chips.set(name, answer);
    }
  } catch {
    return { key: "composer.shield.failed" };
  }
  releaseWithChips(scopeKey, shield.id, chips);
  return null;
}

export function saveShieldedKeys(scopeKey: string, shield: SecretShield, client: HostClient | null, names: FormData, description: string): Promise<ShieldProblem | null> {
  return attachAll(scopeKey, shield, async (key, value) => {
    const name = String(names.get(key) ?? "").trim() || key;
    const { createHostSecretsStore } = await import("../settings/secrets/hostAdapter.ts");
    const result = await createHostSecretsStore(client).createSecret({ name, scope: "global", description, value });
    if (!result.ok) return result.code === "already_exists" ? { key: "composer.secretVaultNameTaken", name } : { key: "composer.shield.failed", message: result.message };
    const label = result.entry?.name ?? name;
    return { source: "vault:" + label, label, expiresAt: null };
  });
}

function heldChip(result: CommandResult, label: string): SecretChipAttrs | null {
  const vault = result.ok ? result.value?.vault : undefined;
  return vault?.type === "held" ? { source: vault.heldId, label, expiresAt: vault.expiresAt } : null;
}

export function holdShieldedKeys(scopeKey: string, shield: SecretShield, client: HostClient, threadId: ThreadId): Promise<ShieldProblem | null> {
  const { requestIds } = shieldProgress(shield.id);
  return attachAll(scopeKey, shield, async (key, value) => {
    // One id for each key, so that a retry gets the same answer and never uses up a second place on the host.
    const requestId = requestIds.get(key) ?? crypto.randomUUID();
    requestIds.set(key, requestId);
    const result = await client.holdComposerSecret(threadId, value, requestId);
    const chip = heldChip(result, key);
    if (chip) return chip;
    const reason = result.error?.reason;
    if (reason === "not_available") return { key: "composer.shield.holdUnavailable", cannotHold: true };
    return { key: reason === "store_failed" ? "composer.shield.holdFull" : "composer.shield.failed" };
  });
}
