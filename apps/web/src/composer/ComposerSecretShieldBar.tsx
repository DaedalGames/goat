// Shown above the editor while text with a key waits: save the key to the Vault, keep it for one use, replace it, or let it
// through. Nothing enters the message before a choice. A value is read only at the moment it is saved or held.
import { useId, useState } from "react";
import { threadKeyParts } from "@goat2/client";
import type { ThreadId } from "@goat2/contracts-rs";
import { useOptionalHostClient } from "../host/HostProvider.tsx";
import { useWebT } from "../i18n/index.ts";
import { fillVisibleSecretCard, useVisibleSecretCard } from "../dock/secretRequestDraftStore.ts";
import { useImeSafeFormProps } from "../ui-state/imeForm.ts";
import { LockIcon } from "../components/solar";
import { Button } from "../components/ui/button";
import { Input } from "../components/ui/input";
import { threadKeyForSecretScope } from "./composerSecretScope.ts";
import { releaseAround, releaseAsIs, releaseRedacted, shieldedValues, useSecretShield, type SecretShield } from "./composerSecretShield.ts";
import { holdShieldedKeys, saveShieldedKeys, type ShieldProblem } from "./composerSecretShieldActions.ts";

export function ComposerSecretShieldBar({ scopeKey }: { readonly scopeKey: string }) {
  const shield = useSecretShield(scopeKey);
  return shield ? <ShieldChoices key={shield.id} scopeKey={scopeKey} shield={shield} /> : null;
}

function ShieldChoices({ scopeKey, shield }: { readonly scopeKey: string; readonly shield: SecretShield }) {
  const t = useWebT();
  const client = useOptionalHostClient();
  const titleId = useId();
  const [busy, setBusy] = useState(false);
  const [naming, setNaming] = useState(false);
  const [holdable, setHoldable] = useState(true);
  const [problem, setProblem] = useState<ShieldProblem | null>(null);
  const threadKey = threadKeyForSecretScope(scopeKey);
  const parts = threadKey === null ? null : threadKeyParts(threadKey);
  const card = useVisibleSecretCard(threadKey === null ? null : (parts?.threadId ?? threadKey));
  // The host keeps a value only for a thread of its own that already exists.
  const holdThread = threadKey !== null && parts === null ? (threadKey as ThreadId) : null;
  const only = shield.keys.length === 1 ? shield.keys[0] : undefined;

  const wait = (work: Promise<ShieldProblem | null>) => {
    setBusy(true);
    setProblem(null);
    void work.then((next) => {
      setProblem(next);
      if (next?.cannotHold) setHoldable(false);
      setBusy(false);
    });
  };

  const imeForm = useImeSafeFormProps({});
  return (
    <form
      {...imeForm}
      role="group"
      aria-labelledby={titleId}
      data-composer-secret-shield={shield.purpose}
      data-privacy-mask-ignore="true"
      className="mb-2 flex flex-col gap-2 rounded-md bg-(--surface-code-well) px-3 py-2 text-xs text-foreground"
      onSubmit={(event) => {
        event.preventDefault();
        if (busy) return;
        if (naming) wait(saveShieldedKeys(scopeKey, shield, client, new FormData(event.currentTarget), t("composer.secretVaultDescription")));
        else setNaming(true);
      }}
    >
      <p id={titleId} role="status" className="flex items-start gap-1.5">
        <LockIcon className="mt-px size-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
        <span>{t(shield.purpose === "paste" ? "composer.shield.pasteTitle" : "composer.shield.sendTitle")}</span>
      </p>
      <ul className="flex flex-col gap-1.5">
        {shield.keys.map((key, index) => (
          <li key={key.name} className="flex min-w-0 items-center gap-2">
            {naming ? (
              <Input
                name={key.name}
                autoFocus={index === 0}
                size="sm"
                defaultValue={key.name}
                aria-label={t("composer.secretNameLabel")}
                autoComplete="off"
                autoCapitalize="off"
                spellCheck={false}
                readOnly={busy}
              />
            ) : (
              <span className="min-w-0 truncate font-medium">{t(key.categoryKey)}</span>
            )}
            <span className="shrink-0 font-mono text-muted-foreground">{key.maskedPreview}</span>
          </li>
        ))}
      </ul>
      {problem !== null ? <p role="alert" className="text-destructive">{problem.message || t(problem.key, { name: problem.name ?? "" })}</p> : null}
      <div className="flex flex-wrap items-center gap-1.5">
        <Button type="submit" size="xs" disabled={busy} data-shield-action="save">{t(busy ? "composer.secretSavingToVault" : "composer.shield.save")}</Button>
        {client !== null && holdThread !== null && holdable ? (
          <Button type="button" size="xs" variant="ghost" disabled={busy} data-shield-action="hold" onClick={() => wait(holdShieldedKeys(scopeKey, shield, client, holdThread))}>{t("composer.shield.hold")}</Button>
        ) : null}
        {card !== null && only ? (
          <Button
            type="button"
            size="xs"
            variant="ghost"
            disabled={busy}
            data-shield-action="fill"
            onClick={() => {
              const value = shieldedValues(shield.id).get(only.name);
              if (value === undefined) return;
              fillVisibleSecretCard(card, value);
              releaseAround(scopeKey, shield.id);
            }}
          >
            {t("composer.secretFillCard")}
          </Button>
        ) : null}
        <Button type="button" size="xs" variant="ghost" disabled={busy} data-shield-action="redact" onClick={() => releaseRedacted(scopeKey, shield.id)}>
          {t(shield.purpose === "paste" ? "composer.shield.pasteRedacted" : "composer.shield.sendRedacted")}
        </Button>
        <Button type="button" size="xs" variant="ghost-muted" disabled={busy} data-shield-action="ignore" onClick={() => releaseAsIs(scopeKey, shield.id)}>
          {t(shield.purpose === "paste" ? "composer.shield.ignore" : "composer.shield.sendAnyway")}
        </Button>
      </div>
      {client !== null && holdThread !== null && holdable ? <p className="text-muted-foreground">{t("composer.shield.holdHint")}</p> : null}
    </form>
  );
}
