// Offline Outbox queue for GOAT Apps storage writes with conflict copy preservation (INV-07).
// Buffers writes while offline and replays them in FIFO order on reconnect. When the host returns
// "conflict" (expectedRev mismatch), the local offline payload is never lost: it is preserved under
// `conflict/<key>/<ts>` and surfaced in the Conflict Copy Resolver Drawer.
import { useSyncExternalStore } from "react";
import type { ConflictCopyRecord } from "./types.ts";

export interface AppStorageOutboxEntry {
  readonly id: string;
  readonly appId: string;
  readonly key: string;
  readonly op: "set" | "delete";
  readonly value?: string | undefined;
  readonly expectedRev?: number | undefined;
  readonly keepConflict?: boolean | undefined;
  readonly queuedAtMs: number;
}

export interface StorageExecutor {
  readonly getWithRev: (appId: string, key: string) => Promise<{ readonly value: string; readonly rev: number } | null>;
  readonly set: (
    appId: string,
    key: string,
    value: string,
    opts?: { readonly expectedRev?: number; readonly keepConflict?: boolean },
  ) => Promise<
    | { readonly ok: true; readonly rev: number }
    | { readonly ok: false; readonly code: string; readonly currentRev?: number; readonly conflictKey?: string }
  >;
  readonly delete: (
    appId: string,
    key: string,
    opts?: { readonly expectedRev?: number },
  ) => Promise<{ readonly ok: true; readonly deleted: boolean } | { readonly ok: false; readonly code: string; readonly currentRev?: number }>;
}

export interface OutboxStorageBackend {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

export interface OutboxFlushReport {
  readonly applied: number;
  readonly conflicts: readonly ConflictCopyRecord[];
  readonly remaining: number;
}

export interface GoatAppsOutboxSnapshot {
  readonly pending: readonly AppStorageOutboxEntry[];
  readonly conflicts: readonly ConflictCopyRecord[];
  readonly offline: boolean;
}

const DEFAULT_OUTBOX_KEY = "goat2.apps.outbox.v1";
const DEFAULT_CONFLICTS_KEY = "goat2.apps.conflicts.v1";

export function conflictCopyKey(originalKey: string, timestampMs: number): string {
  const cleanKey = originalKey.replace(/^\/+/, "");
  return `conflict/${cleanKey}/${timestampMs}`;
}

function browserStorageBackend(): OutboxStorageBackend {
  return {
    getItem: (key) => {
      try {
        return typeof localStorage !== "undefined" ? localStorage.getItem(key) : null;
      } catch {
        return null;
      }
    },
    setItem: (key, value) => {
      try {
        if (typeof localStorage !== "undefined") localStorage.setItem(key, value);
      } catch {
        // Ignore quota/privacy storage blocks; in-memory state stays intact.
      }
    },
  };
}

function parseArray<T>(raw: string | null): T[] {
  if (!raw) return [];
  try {
    const parsed: unknown = JSON.parse(raw);
    return Array.isArray(parsed) ? (parsed as T[]) : [];
  } catch {
    return [];
  }
}

export class GoatAppsOutbox {
  private pending: AppStorageOutboxEntry[];
  private conflicts: ConflictCopyRecord[];
  private offline: boolean;
  private snapshot: GoatAppsOutboxSnapshot;
  private readonly listeners = new Set<() => void>();
  private readonly backend: OutboxStorageBackend;
  private readonly outboxKey: string;
  private readonly conflictsKey: string;
  private readonly now: () => number;
  private seq = 0;

  constructor(options?: {
    readonly backend?: OutboxStorageBackend | undefined;
    readonly outboxKey?: string | undefined;
    readonly conflictsKey?: string | undefined;
    readonly now?: (() => number) | undefined;
    readonly initialOffline?: boolean | undefined;
  }) {
    this.backend = options?.backend ?? browserStorageBackend();
    this.outboxKey = options?.outboxKey ?? DEFAULT_OUTBOX_KEY;
    this.conflictsKey = options?.conflictsKey ?? DEFAULT_CONFLICTS_KEY;
    this.now = options?.now ?? (() => Date.now());
    this.pending = parseArray<AppStorageOutboxEntry>(this.backend.getItem(this.outboxKey));
    this.conflicts = parseArray<ConflictCopyRecord>(this.backend.getItem(this.conflictsKey));
    this.offline =
      options?.initialOffline ??
      (typeof navigator !== "undefined" && "onLine" in navigator ? navigator.onLine === false : false);
    this.snapshot = this.makeSnapshot();
  }

  private makeSnapshot(): GoatAppsOutboxSnapshot {
    return {
      pending: [...this.pending],
      conflicts: [...this.conflicts],
      offline: this.offline,
    };
  }

  private persistAndNotify(): void {
    this.backend.setItem(this.outboxKey, JSON.stringify(this.pending));
    this.backend.setItem(this.conflictsKey, JSON.stringify(this.conflicts));
    this.snapshot = this.makeSnapshot();
    for (const listener of this.listeners) listener();
  }

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  getSnapshot = (): GoatAppsOutboxSnapshot => this.snapshot;

  setOffline(offline: boolean): void {
    if (this.offline === offline) return;
    this.offline = offline;
    this.snapshot = this.makeSnapshot();
    for (const listener of this.listeners) listener();
  }

  isOffline(): boolean {
    return this.offline;
  }

  enqueue(input: {
    readonly appId: string;
    readonly key: string;
    readonly op: "set" | "delete";
    readonly value?: string | undefined;
    readonly expectedRev?: number | undefined;
    readonly keepConflict?: boolean | undefined;
  }): AppStorageOutboxEntry {
    this.seq += 1;
    const entry: AppStorageOutboxEntry = {
      id: `outbox_${this.now()}_${this.seq}`,
      appId: input.appId,
      key: input.key,
      op: input.op,
      ...(input.value !== undefined ? { value: input.value } : {}),
      ...(input.expectedRev !== undefined ? { expectedRev: input.expectedRev } : {}),
      ...(input.keepConflict !== undefined ? { keepConflict: input.keepConflict } : {}),
      queuedAtMs: this.now(),
    };
    this.pending = [...this.pending, entry];
    this.persistAndNotify();
    return entry;
  }

  recordConflict(input: {
    readonly appId: string;
    readonly originalKey: string;
    readonly localValue: string | null;
    readonly remoteValue: string | null;
    readonly expectedRev: number | null;
    readonly remoteRev: number | null;
    readonly op: "set" | "delete";
    readonly conflictKey?: string | undefined;
  }): ConflictCopyRecord {
    this.seq += 1;
    const createdAtMs = this.now();
    const record: ConflictCopyRecord = {
      id: `conflict_${createdAtMs}_${this.seq}`,
      appId: input.appId,
      originalKey: input.originalKey,
      conflictKey: input.conflictKey ?? conflictCopyKey(input.originalKey, createdAtMs),
      localValue: input.localValue,
      remoteValue: input.remoteValue,
      expectedRev: input.expectedRev,
      remoteRev: input.remoteRev,
      op: input.op,
      createdAtMs,
      resolved: false,
    };
    this.conflicts = [record, ...this.conflicts];
    this.persistAndNotify();
    return record;
  }

  async flush(executor: StorageExecutor): Promise<OutboxFlushReport> {
    if (this.pending.length === 0) {
      return { applied: 0, conflicts: [], remaining: 0 };
    }
    const queue = [...this.pending];
    const remaining: AppStorageOutboxEntry[] = [];
    const createdConflicts: ConflictCopyRecord[] = [];
    let applied = 0;

    for (let i = 0; i < queue.length; i += 1) {
      const entry = queue[i];
      if (!entry) continue;
      const setOpts =
        entry.expectedRev !== undefined || entry.keepConflict !== undefined
          ? {
              ...(entry.expectedRev !== undefined ? { expectedRev: entry.expectedRev } : {}),
              keepConflict: entry.keepConflict ?? true,
            }
          : undefined;
      const deleteOpts = entry.expectedRev !== undefined ? { expectedRev: entry.expectedRev } : undefined;
      const result =
        entry.op === "set"
          ? await executor.set(entry.appId, entry.key, entry.value ?? "", setOpts)
          : await executor.delete(entry.appId, entry.key, deleteOpts);

      if (result.ok) {
        applied += 1;
        continue;
      }

      if (result.code === "conflict") {
        // INV-07: Preserve the offline payload under conflict/<key>/<ts> without overwriting remote.
        const ts = this.now();
        const hostConflictKey = "conflictKey" in result && typeof result.conflictKey === "string" ? result.conflictKey : null;
        const cKey = hostConflictKey ?? conflictCopyKey(entry.key, ts);
        const remoteCurrent = await executor.getWithRev(entry.appId, entry.key).catch(() => null);
        if (!hostConflictKey) {
          const conflictPayload =
            entry.op === "set"
              ? (entry.value ?? "")
              : JSON.stringify({
                  op: "delete",
                  originalKey: entry.key,
                  expectedRev: entry.expectedRev ?? null,
                  queuedAtMs: entry.queuedAtMs,
                });
          await executor.set(entry.appId, cKey, conflictPayload).catch(() => null);
        }
        const record = this.recordConflict({
          appId: entry.appId,
          originalKey: entry.key,
          conflictKey: cKey,
          localValue: entry.op === "set" ? (entry.value ?? "") : null,
          remoteValue: remoteCurrent?.value ?? null,
          expectedRev: entry.expectedRev ?? null,
          remoteRev: remoteCurrent?.rev ?? result.currentRev ?? null,
          op: entry.op,
        });
        createdConflicts.push(record);
        continue;
      }

      // Network or transient error: keep this entry and all subsequent entries in order.
      remaining.push(...queue.slice(i));
      break;
    }

    this.pending = remaining;
    this.persistAndNotify();
    return {
      applied,
      conflicts: createdConflicts,
      remaining: remaining.length,
    };
  }

  async resolveConflict(
    conflictId: string,
    choice: "keep_local" | "keep_remote" | "keep_both" | "manual",
    options?: {
      readonly executor?: StorageExecutor | undefined;
      readonly manualValue?: string | undefined;
    },
  ): Promise<boolean> {
    const target = this.conflicts.find((c) => c.id === conflictId);
    if (!target || target.resolved) return false;
    const executor = options?.executor;

    if (executor) {
      if (choice === "keep_local") {
        if (target.op === "delete" && target.localValue === null) {
          await executor.delete(target.appId, target.originalKey);
        } else {
          await executor.set(target.appId, target.originalKey, target.localValue ?? "");
        }
        await executor.delete(target.appId, target.conflictKey);
      } else if (choice === "keep_remote") {
        await executor.delete(target.appId, target.conflictKey);
      } else if (choice === "manual") {
        await executor.set(target.appId, target.originalKey, options?.manualValue ?? "");
        await executor.delete(target.appId, target.conflictKey);
      }
      // "keep_both" intentionally leaves both originalKey and conflictKey intact.
    }

    this.conflicts = this.conflicts.map((c) =>
      c.id === conflictId ? { ...c, resolved: true } : c,
    );
    this.persistAndNotify();
    return true;
  }

  clearResolvedConflicts(): void {
    this.conflicts = this.conflicts.filter((c) => !c.resolved);
    this.persistAndNotify();
  }

  resetForTest(): void {
    this.pending = [];
    this.conflicts = [];
    this.offline = false;
    this.persistAndNotify();
  }
}

export const sharedGoatAppsOutbox = new GoatAppsOutbox();

export function useGoatAppsOutbox(outbox: GoatAppsOutbox = sharedGoatAppsOutbox): GoatAppsOutboxSnapshot {
  return useSyncExternalStore(outbox.subscribe, outbox.getSnapshot, outbox.getSnapshot);
}
