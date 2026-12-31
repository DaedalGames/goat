// The rail's inbox badge count (P4-C entry split): read at boot, so it stays out of the deferred InboxScreen chunk.
import { useAtomValue } from "@effect/atom-react";
import { decisionInbox } from "../state/decisionInbox";
import { GOAT2_ENVIRONMENT_ID as environmentId } from "../environment.ts";
import { useEnvironment } from "../state/environments.ts";
import { serverEnvironment } from "../state/server.ts";

export function usePendingCleanup() {
  const environment = useEnvironment(environmentId);
  const allowed = useAtomValue(serverEnvironment.respondWorktreeCleanupPreview.permissionAtom(environmentId));
  const report = useAtomValue(serverEnvironment.storageCleanupReport({ environmentId, input: {} }));
  const preview = report._tag === "Success" ? report.value?.worktreePreview : null;
  return allowed && environment?.connection.phase === "connected" &&
    environment.serverConfig?.environment.capabilities.worktreeRestore && preview?.seenAt === null ? preview : null;
}

export function useInboxSummary(): { readonly count: number; readonly total: number } {
  const { count, total } = useAtomValue(decisionInbox.summaryAtom);
  const extra = usePendingCleanup() ? 1 : 0;
  return { count: count + extra, total: total + extra };
}
