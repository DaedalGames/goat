import { useState, useSyncExternalStore } from "react";
import { isReadyDesktopUpdateStatus, sharedDesktopUpdatesStore, useDesktopUpdates, type DesktopUpdatesStore } from "../desktop/desktopUpdates.ts";
import { useAppliedUpdate } from "../desktop/ConfirmUpdateWorkspace.tsx";
import { useWebT } from "../i18n/index.ts";
import { CircleArrowUpIcon } from "../components/solar";
import { Button } from "../components/ui/button";
import { AlertDialog, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogPopup, AlertDialogTitle } from "../components/ui/alert-dialog";
import { Tooltip, TooltipPopup, TooltipProvider, TooltipTrigger } from "../components/ui/tooltip";
import { railFooterButton, railFooterIconSize } from "../shell/railFooter.ts";
import { cn } from "../lib/utils";
import { updateReadySnooze } from "./updateReadySnooze.ts";

function readyVersion(state: ReturnType<DesktopUpdatesStore["getSnapshot"]>, inRail: boolean) {
  if (!state || !isReadyDesktopUpdateStatus(state.status) || state.pendingRestartReason ||
    state.lastInstallFailure || state.notAppliedVersion || state.errorContext === "install" ||
    state.installPolicy === "paused" || (inRail && state.hostCore)) return null;
  return state.stagedVersion ?? state.downloadedVersion ?? state.availableVersion;
}

export function UpdateButton({ fleet, store = sharedDesktopUpdatesStore, nowMs = Date.now }: {
  readonly fleet?: { label: string; count: number | null; open(): void; prefetch(): void; className?: string | undefined };
  readonly store?: DesktopUpdatesStore;
  readonly nowMs?: () => number;
}) {
  const desktop = useDesktopUpdates(store);
  const state = desktop.state;
  const t = useWebT();
  const applied = useAppliedUpdate();
  const snooze = useSyncExternalStore(updateReadySnooze.subscribe, updateReadySnooze.getSnapshot, updateReadySnooze.getSnapshot);
  const [prompt, setPrompt] = useState<{ version: string; since: number } | null>(null);
  const version = readyVersion(state, !!fleet);
  const muted = snooze && snooze.version === version && snooze.untilMs > nowMs();
  const ready = version && snooze !== undefined && !muted;
  if (prompt && (!ready || prompt.version !== version)) setPrompt(null);
  if (!ready && !fleet) return null;
  const changed = !ready && !state?.hostCore && applied.open;
  const label = ready ? t("desktop.updates.installAction") : changed ? t("desktop.updates.whatsChanged") : fleet?.label;
  const count = fleet ? (fleet.count ?? 0) - (muted ? 1 : 0) : 1;
  const activate = () => {
    if (ready) setPrompt({ version, since: nowMs() });
    else if (changed) {
      changed();
      useAppliedUpdate.setState({ open: null });
      void desktop.dismissPostUpdateNotice();
    } else fleet?.open();
  };
  return (
    <>
      <TooltipProvider delay={0}><Tooltip>
        <TooltipTrigger render={<button
          type="button"
          aria-label={label}
          aria-live="polite"
          aria-haspopup={changed ? undefined : "dialog"}
          {...railFooterButton}
          className={cn("relative flex shrink-0 cursor-pointer items-center justify-center rounded-lg", fleet?.className)}
          style={{ ...railFooterButton.style, color: "var(--goat2-muted)" }}
          onClick={activate}
          onPointerEnter={ready || changed ? undefined : fleet?.prefetch}
          onFocus={ready || changed ? undefined : fleet?.prefetch}
          data-fleet-update-trigger={fleet ? "sidebar" : "standalone"}
        />}>
          <CircleArrowUpIcon size={railFooterIconSize} aria-hidden />
          {changed ? <span aria-hidden data-update-applied="" className="absolute right-0 top-0 size-2 rounded-full bg-foreground" /> : count > 0 ? (
            <span aria-hidden data-rail-count={count > 9 ? "wide" : ""}
              style={{ backgroundColor: "var(--goat2-status-info)", color: "var(--goat2-primary-ink)" }}>
              {count > 99 ? "99+" : count}
            </span>
          ) : null}
        </TooltipTrigger>
        <TooltipPopup side={fleet ? "right" : "bottom"}>{label}</TooltipPopup>
      </Tooltip></TooltipProvider>
      {prompt && ready && prompt.version === version ? (
        <AlertDialog open onOpenChange={(open) => { if (!open) setPrompt(null); }}>
          <AlertDialogPopup className="max-w-sm" data-update-ready-dialog="">
            <AlertDialogHeader>
              <AlertDialogTitle>{t("desktop.updates.installAction")}</AlertDialogTitle>
              <AlertDialogDescription>{t(state?.installPolicy === "install-on-quit" ? "desktop.readySnooze.quit" : "desktop.readySnooze.idle", { version })}</AlertDialogDescription>
            </AlertDialogHeader>
            <AlertDialogFooter>
              <Button type="button" size="sm" variant="outline" data-slot="dialog-action" onClick={() => { void updateReadySnooze.snooze(version); }}>{t("desktop.readySnooze.later")}</Button>
              <Button type="button" size="sm" data-update-ready-restart="" disabled={desktop.restartingPending} onClick={() => {
                if (nowMs() - prompt.since < 500 || store.getSnapshot() !== state || updateReadySnooze.getSnapshot() !== snooze) return;
                void desktop.installUpdate();
              }}>{t("desktop.readySnooze.restart")}</Button>
            </AlertDialogFooter>
          </AlertDialogPopup>
        </AlertDialog>
      ) : null}
    </>
  );
}
