// Which composer a waiting key belongs to. The scope is the draft's key, so it survives a remount of the editor.

/**
 * A ComposerPromptEditor draftIdentity as a scope.
 * - "thread:<key>:draft" and "side:<key>:draft" give "draft:<key>", "bot:<id>:draft" gives "draft:bot:<id>"
 * - an identity that edits a message gives "edit:<draftIdentity>"
 * - without an identity every editor has a scope of its own
 */
export function normalizeComposerSecretScope(draftIdentity: string | null | undefined, instanceId: string): string {
  if (!draftIdentity) return "instance:" + instanceId;
  if (!draftIdentity.endsWith(":draft")) return "edit:" + draftIdentity;
  const key = draftIdentity.slice(0, -":draft".length);
  const prefix = ["thread:", "side:"].find((candidate) => key.startsWith(candidate)) ?? "";
  return "draft:" + key.slice(prefix.length);
}

export function secretScopeForRawDraftKey(rawDraftKey: string | null | undefined): string {
  return "draft:" + (rawDraftKey ?? "new");
}

/** The thread key a draft scope belongs to, or null for a new thread, a bot or an edit. */
export function threadKeyForSecretScope(scopeKey: string): string | null {
  if (!scopeKey.startsWith("draft:")) return null;
  const key = scopeKey.slice("draft:".length);
  return key === "" || key === "new" || key === "__new_thread__" || key.startsWith("bot:") ? null : key;
}
