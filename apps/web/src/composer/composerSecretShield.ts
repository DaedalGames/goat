// Text that waits for a decision because it holds a key: a paste that is not in the editor yet, or a message that was not
// sent yet. The text and its keys live only in this module's memory. Snapshots carry names and masked previews.
import { useSyncExternalStore } from "react";
import { subscribeToSet } from "../lib/subscribeToSet.ts";
import type { WebTranslationKey } from "../i18n/index.ts";
import type { SecretChipAttrs } from "./composerSecretAtom.ts";
import { replaceComposerSecrets, type ComposerSecretMatch } from "./composerSecretIsolation.ts";

export interface ShieldedKey {
  readonly name: string;
  readonly categoryKey: WebTranslationKey;
  readonly maskedPreview: string;
}

export interface SecretShield {
  readonly id: string;
  readonly purpose: "paste" | "send";
  readonly keys: ReadonlyArray<ShieldedKey>;
}

/** Puts the decided text where it was going. The chips are the references that the text now names. */
export type ShieldRelease = (text: string, chips: ReadonlyArray<SecretChipAttrs>) => void;

interface Waiting {
  readonly text: string;
  readonly matches: ReadonlyArray<ComposerSecretMatch>;
  readonly release: ShieldRelease;
}

/** What a save or hold already reached, for a retry. It ends with the wait. */
interface Progress {
  readonly chips: Map<string, SecretChipAttrs>;
  readonly requestIds: Map<string, string>;
}

const progress = new Map<string, Progress>();
const shields = new Map<string, SecretShield>();
const waiting = new Map<string, Waiting>();
const listeners = new Set<() => void>();
const subscribe = subscribeToSet(listeners);
let sequence = 0;

function emit(): void {
  for (const listener of listeners) listener();
}

/** One per composer: a newer paste takes the place of one that nobody decided about. */
export function raiseSecretShield(scopeKey: string, purpose: SecretShield["purpose"], held: Waiting): void {
  dropSecretShield(scopeKey);
  const id = "shield_" + (sequence += 1);
  const keys = new Map(held.matches.map((match) => [match.rawValue, { name: match.suggestedName, categoryKey: match.categoryKey, maskedPreview: match.maskedPreview }]));
  waiting.set(id, held);
  shields.set(scopeKey, { id, purpose, keys: [...keys.values()] });
  emit();
}

export function dropSecretShield(scopeKey: string): void {
  const shield = shields.get(scopeKey);
  if (!shield) return;
  waiting.delete(shield.id);
  progress.delete(shield.id);
  shields.delete(scopeKey);
  emit();
}

export function useSecretShield(scopeKey: string): SecretShield | null {
  return useSyncExternalStore(subscribe, () => shields.get(scopeKey) ?? null, () => null);
}

/** Every key's value by its name, for the moment it is saved, held or filled in. Callers must not keep it in component state. */
export function shieldedValues(shieldId: string): ReadonlyMap<string, string> {
  return new Map(waiting.get(shieldId)?.matches.map((match) => [match.suggestedName, match.rawValue]));
}

export function shieldProgress(shieldId: string): Progress {
  const known = progress.get(shieldId) ?? { chips: new Map(), requestIds: new Map() };
  if (waiting.has(shieldId)) progress.set(shieldId, known);
  return known;
}

/** Ends the wait. Null when a newer paste or a closed composer already ended it, and then nothing is released. */
function settle(scopeKey: string, shieldId: string): Waiting | null {
  const held = waiting.get(shieldId);
  if (!held || shields.get(scopeKey)?.id !== shieldId) return null;
  dropSecretShield(scopeKey);
  return held;
}

/** Releases the text with a chip for every key. Nothing happens while a key has none. */
export function releaseWithChips(scopeKey: string, shieldId: string, chips: ReadonlyMap<string, SecretChipAttrs>): boolean {
  const matches = waiting.get(shieldId)?.matches ?? [];
  if (matches.length === 0 || matches.some((match) => !chips.has(match.suggestedName))) return false;
  const held = settle(scopeKey, shieldId);
  held?.release(replaceComposerSecrets(held.text, held.matches, (match) => chips.get(match.suggestedName)?.source ?? ""), [...chips.values()]);
  return held !== null;
}

/** After a key went to an open card: the text around it stays, and a paste of only the key leaves nothing. */
export function releaseAround(scopeKey: string, shieldId: string): void {
  const held = settle(scopeKey, shieldId);
  const rest = held ? replaceComposerSecrets(held.text, held.matches, () => "") : "";
  if (rest.trim() !== "") held?.release(rest, []);
}

export function releaseRedacted(scopeKey: string, shieldId: string): void {
  const held = settle(scopeKey, shieldId);
  held?.release(replaceComposerSecrets(held.text, held.matches, (match) => "[REDACTED:" + match.ruleId + "]"), []);
}

/** Only after the person chose to let the key through as text. */
export function releaseAsIs(scopeKey: string, shieldId: string): void {
  const held = settle(scopeKey, shieldId);
  held?.release(held.text, []);
}
