import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { describeDesktopUpdateStatus, isReadyDesktopUpdateStatus, sharedDesktopUpdatesStore, useDesktopUpdates, type DesktopUpdatesStore } from "../desktop/desktopUpdates.ts";
import { useAppliedUpdate } from "../desktop/ConfirmUpdateWorkspace.tsx";
import { useWebT } from "../i18n/index.ts";
import { CircleArrowUpIcon } from "../components/solar";
import { Button } from "../components/ui/button";
import { Popover, PopoverPopup, PopoverTitle, PopoverTrigger } from "../components/ui/popover";
import { HintTooltip } from "../HintTooltip.tsx";
import { railFooterButton, railFooterIconSize } from "../shell/railFooter.ts";
import { cn } from "../lib/utils";
import { updateReadySnooze } from "./updateReadySnooze.ts";

function readyVersion(state: ReturnType<DesktopUpdatesStore["getSnapshot"]>, inRail: boolean) {
  if (!state || !isReadyDesktopUpdateStatus(state.status) || state.pendingRestartReason ||
    state.lastInstallFailure || state.notAppliedVersion || state.errorContext === "install" ||
    state.installPolicy === "paused" || (inRail && state.hostCore)) return null;
  return state.stagedVersion ?? state.downloadedVersion ?? state.availableVersion;
}

export function UpdateButton({ fleet, side = "right", store = sharedDesktopUpdatesStore, nowMs = Date.now }: {
  readonly fleet?: { label: string; count: number | null; open(): void; prefetch(): void; className?: string | undefined; menuRequest?: number | null; onMenuRequestClose?(): void };
  readonly side?: "right" | "bottom";
  readonly store?: DesktopUpdatesStore;
  readonly nowMs?: () => number;
}) {
  const desktop = useDesktopUpdates(store);
  const state = desktop.state;
  const t = useWebT();
  const applied = useAppliedUpdate();
  const snooze = useSyncExternalStore(updateReadySnooze.subscribe, updateReadySnooze.getSnapshot, updateReadySnooze.getSnapshot);
  const trigger = useRef<HTMLButtonElement>(null);
  const [prompt, setPrompt] = useState<{ version: string; since: number } | null>(null);
  const version = readyVersion(state, !!fleet);
  const muted = snooze && snooze.version === version && snooze.untilMs > nowMs();
  const ready = version && snooze !== undefined && !muted;
  const menuOpen = fleet?.menuRequest !== undefined && fleet.menuRequest !== null;
  const summary = describeDesktopUpdateStatus(state, undefined, desktop.restartingPending);
  useEffect(() => {
    if (!menuOpen || !ready || !version) return;
    setPrompt((current) => current?.version === version ? current : { version, since: nowMs() });
  }, [menuOpen, nowMs, ready, version]);
  if (prompt && (!ready || prompt.version !== version)) setPrompt(null);
  if (!ready && !fleet) return null;
  const changed = !ready && !state?.hostCore && applied.open;
  const label = ready ? t("desktop.updates.installAction") : changed ? t("desktop.updates.whatsChanged") : fleet?.label;
  const count = fleet ? (fleet.count ?? 0) - (muted ? 1 : 0) : 1;
  const activate = () => {
    if (changed) {
      changed();
      useAppliedUpdate.setState({ open: null });
      void desktop.dismissPostUpdateNotice();
    } else fleet?.open();
  };
  const prefetch = ready || changed || menuOpen ? undefined : fleet?.prefetch;
  const button = (
    <button
      type="button"
      ref={trigger}
      aria-label={label}
      aria-live="polite"
      aria-haspopup={changed ? undefined : "dialog"}
      {...railFooterButton}
      className={cn("relative flex shrink-0 cursor-pointer items-center justify-center rounded-lg data-popup-open:bg-accent", fleet?.className)}
      style={{ ...railFooterButton.style, color: "var(--goat2-muted)" }}
      onClick={ready || menuOpen ? undefined : activate}
      onPointerEnter={prefetch}
      onFocus={prefetch}
      data-fleet-update-trigger={fleet ? "sidebar" : "standalone"}
    >
      <CircleArrowUpIcon size={railFooterIconSize} aria-hidden />
      {changed ? <span aria-hidden data-update-applied="" className="absolute right-0 top-0 size-2 rounded-full bg-foreground" /> : count > 0 ? (
        <span aria-hidden data-rail-count={count > 9 ? "wide" : ""}
          style={{ backgroundColor: "var(--goat2-status-info)", color: "var(--goat2-primary-ink)" }}>
          {count > 99 ? "99+" : count}
        </span>
      ) : null}
    </button>
  );
  if (!ready && !menuOpen) return <HintTooltip label={label} side={side}>{button}</HintTooltip>;
  const closeMenuRequest = () => fleet?.onMenuRequestClose?.();
  const runMenuAction = () => {
    closeMenuRequest();
    if (summary.actionKind === "check") void desktop.checkForUpdate();
    else if (summary.actionKind === "download") void desktop.downloadUpdate();
    else if (summary.actionKind === "install") void desktop.installUpdate();
  };
  return (
    <Popover modal={false} open={ready ? prompt?.version === version : menuOpen} onOpenChange={(open, details) => {
      if (open) {
        if (details.reason === "trigger-press") setPrompt({ version, since: nowMs() });
        return;
      }
      setPrompt(null);
      closeMenuRequest();
      if (details.reason === "outside-press" || (details.reason === "focus-out" && details.event.type === "focusout")) {
        // A click on a focusable surface can close via focusout before outside-press. Tab exits via the focus guard.
        requestAnimationFrame(() => {
          if (trigger.current?.ariaExpanded === "false") trigger.current.focus({ preventScroll: true });
        });
      }
    }}>
      <HintTooltip label={prompt ? null : label} side={side}>
        <PopoverTrigger render={button} />
      </HintTooltip>
      <PopoverPopup side={side} align="end" width="sm" contentGrows finalFocus={trigger} data-update-ready-popover={ready ? "" : undefined} data-update-menu-popover={menuOpen ? "" : undefined}>
        <PopoverTitle>{label}</PopoverTitle>
        {ready ? <>
          <p className="mt-1 text-xs leading-relaxed text-muted-foreground">
            {t(state?.installPolicy === "install-on-quit" ? "desktop.readySnooze.quit" : "desktop.readySnooze.idle", { version })}
          </p>
          <div className="mt-3 flex flex-wrap justify-end gap-2">
            <Button type="button" size="sm" variant="outline" onClick={() => { closeMenuRequest(); void updateReadySnooze.snooze(version); }}>{t("desktop.readySnooze.later")}</Button>
            <Button type="button" size="sm" data-update-ready-restart="" disabled={desktop.restartingPending} onClick={() => {
              if (!prompt || nowMs() - prompt.since < 500 || store.getSnapshot() !== state || updateReadySnooze.getSnapshot() !== snooze) return;
              closeMenuRequest();
              void desktop.installUpdate();
            }}>{t("desktop.readySnooze.restart")}</Button>
          </div>
        </> : <>
          <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{summary.description}</p>
          {summary.actionLabel ? <div className="mt-3 flex justify-end">
            <Button type="button" size="sm" disabled={summary.busy} onClick={runMenuAction}>{summary.actionLabel}</Button>
          </div> : null}
        </>}
      </PopoverPopup>
    </Popover>
  );
}
