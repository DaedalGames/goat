// The answer a secret request card sends for what the person entered, or null while something is missing.
import type { SecretRequestAnswer } from "@goat2/contracts-rs";
import type { SecretRequestDraft } from "@goat2/client/secret-request-drafts";
import type { SecretCardValues } from "./SecretRequestFields.tsx";

export function secretAnswer(input: {
  readonly kind: "login" | "card" | "code" | "secret";
  readonly draft: SecretRequestDraft;
  readonly card: SecretCardValues;
  /** The picked card of the Vault. The Vault keeps no security code, so only that is typed. */
  readonly savedCardId: string | undefined;
  readonly reference: string | null;
  readonly referenceProvider: string;
}): SecretRequestAnswer | null {
  const { kind, draft, savedCardId, reference } = input;
  if (kind === "card") {
    const cvc = input.card.cvc.trim();
    if (savedCardId !== undefined) return cvc ? { type: "use_saved_card", vaultItemId: savedCardId, cvc } : null;
    const number = input.card.number.trim();
    const expiryMonth = input.card.expiryMonth.trim();
    const expiryYear = input.card.expiryYear.trim();
    const name = input.card.name.trim();
    if (!number || !expiryMonth || !expiryYear || !cvc || !name) return null;
    return { type: "save_card", number, expiryMonth, expiryYear, cvc, name };
  }
  if (draft.secret.length === 0) return null;
  if (kind === "login") {
    const username = draft.username.trim();
    if (!username) return null;
    const setupKey = draft.setupKey.trim();
    return {
      type: "save_login",
      username,
      password: draft.secret,
      ...(setupKey ? { authenticatorSetupKey: setupKey } : {}),
    };
  }
  if (reference !== null) return { type: "reference", reference: { provider: input.referenceProvider, reference } };
  return { type: "save", secret: draft.secret };
}
