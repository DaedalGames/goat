// Recessed Precision composer chip strip for structured context attached by GOAT Apps (INV-03: flat borderless at rest, tonal hover only).
import "../i18n/groups/goatApps.ts";
import { useWebT } from "../i18n/index.ts";
import { removeAppComposerChip, useAppComposerChips } from "./composerAppChips.ts";

export function AppComposerChipStrip(props: { readonly draftKey: string | null }) {
  const t = useWebT();
  const chips = useAppComposerChips(props.draftKey);
  if (chips.length === 0 || !props.draftKey) return null;
  const draftKey = props.draftKey;
  return (
    <div
      data-app-composer-chips="true"
      className="mb-2 flex max-w-full flex-wrap items-center gap-1.5"
      role="list"
      aria-label={t("goatApps.composerChips.aria")}
    >
      {chips.map((chip) => (
        <span
          key={chip.chipKey}
          role="listitem"
          data-app-composer-chip={chip.chipKey}
          data-app-id={chip.appId}
          className="inline-flex max-w-full items-center gap-1.5 rounded-[var(--radius-mark,6px)] bg-[var(--surface-code-well)] px-2 py-1 text-[12px] leading-4 text-[var(--fg-primary)] transition-colors duration-[90ms] hover:bg-[var(--surface-row-hover)] hover:duration-0"
        >
          <svg
            width="13"
            height="13"
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.5"
            strokeLinecap="round"
            strokeLinejoin="round"
            aria-hidden="true"
            className="shrink-0 text-[var(--fg-muted)]"
          >
            <rect x="2" y="2" width="5" height="5" rx="1" />
            <rect x="9" y="2" width="5" height="5" rx="1" />
            <rect x="2" y="9" width="5" height="5" rx="1" />
            <rect x="9" y="9" width="5" height="5" rx="1" />
          </svg>
          <span className="font-semibold text-[var(--fg-muted)]">{chip.appId}</span>
          <span className="truncate font-medium">{chip.label}</span>
          {chip.summary ? (
            <span className="hidden max-w-[14rem] truncate text-[var(--fg-faint)] sm:inline">
              {chip.summary}
            </span>
          ) : null}
          <button
            type="button"
            aria-label={t("goatApps.composerChips.remove", { label: chip.label })}
            onClick={() => removeAppComposerChip(draftKey, chip.chipKey)}
            className="inline-flex size-4 shrink-0 cursor-pointer items-center justify-center rounded-[4px] text-[var(--fg-faint)] hover:bg-[var(--surface-row-selected)] hover:text-[var(--fg-primary)] focus-visible:outline-2 focus-visible:outline-[var(--goat2-focus-ring)]"
          >
            <svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" aria-hidden="true">
              <path d="M4 4l8 8M12 4l-8 8" />
            </svg>
          </button>
        </span>
      ))}
    </div>
  );
}
