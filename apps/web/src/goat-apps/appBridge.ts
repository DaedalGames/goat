// Shell Bridge v2 runtime helper for sandboxed GOAT App frames (M0 Contracts 2 & 2.3).
// Implements:
// - `buildGoatAppBootstrap`: injected `window.goat.{storage, composer, tools}` script
// - `startAppStorageEventsLoop`: abortable long-poll on `POST /api/artifacts/storage/events`
//   (required by Track A-Core for `kv_changed` -> `onChange` AND Level 1 MCP `app_tool_call` -> `goat.tool.call`)
// - `createHostStorageExecutor`: real HTTP `/api/artifacts/storage/{op}` executor with HTTP 409 -> conflict
// - `attachGoatAppBridge`: binds iframe MessageChannel port + storage events long-poll + tool relay
import type { ArtifactRender } from "@goat2/contracts-rs";
import { attachArtifactBridge, forwardStorageCall, type ArtifactBridgeOptions } from "../artifacts/ArtifactFrame.tsx";
import { submitAppToolResult, type AppsHttpTransport } from "./appsApi.ts";
import { attachAppComposerChip } from "./composerAppChips.ts";
import { sharedGoatAppsOutbox, type GoatAppsOutbox, type StorageExecutor } from "./outbox.ts";
import {
  readHostAppToolCall,
  sharedGoatAppToolRelay,
  type GoatAppToolRelay,
  type ToolResultSubmitter,
} from "./toolRelay.ts";
import type { AppToolCallEvent, ComposerAppChip, KvChangedEvent } from "./types.ts";

/** Real HTTP StorageExecutor backed by `/api/artifacts/storage/{op}` (treats HTTP 409 as `conflict`). */
export function createHostStorageExecutor(options: {
  readonly base: string;
  readonly bridgeHandle: string;
  readonly frameGeneration: number;
  readonly fetcher?: typeof fetch | undefined;
}): StorageExecutor {
  const fetcher = options.fetcher ?? fetch.bind(globalThis);
  return {
    async getWithRev(_appId, key) {
      const reply = await forwardStorageCall(fetcher, options.base, options.bridgeHandle, options.frameGeneration, {
        type: "goat.storage",
        id: 0,
        op: "getWithRev",
        args: { key },
      });
      if (!reply.ok || !reply.value || typeof reply.value !== "object") return null;
      const obj = reply.value as Record<string, unknown>;
      if (typeof obj.value !== "string" || typeof obj.rev !== "number") return null;
      return { value: obj.value, rev: obj.rev };
    },
    async set(_appId, key, value, opts) {
      const args: Record<string, unknown> = { key, value };
      if (typeof opts?.expectedRev === "number" && Number.isSafeInteger(opts.expectedRev)) {
        args.expectedRev = opts.expectedRev;
      }
      if (typeof opts?.keepConflict === "boolean") {
        args.keepConflict = opts.keepConflict;
      }
      const reply = await forwardStorageCall(fetcher, options.base, options.bridgeHandle, options.frameGeneration, {
        type: "goat.storage",
        id: 0,
        op: "set",
        args,
      });
      if (!reply.ok) {
        return {
          ok: false,
          code: reply.code ?? "storage_failed",
          ...(reply.currentRev !== undefined ? { currentRev: reply.currentRev } : {}),
          ...(reply.conflictKey !== undefined ? { conflictKey: reply.conflictKey } : {}),
        };
      }
      const valObj = reply.value && typeof reply.value === "object" ? (reply.value as Record<string, unknown>) : null;
      const rev = typeof reply.rev === "number" ? reply.rev : typeof valObj?.rev === "number" ? valObj.rev : 1;
      return { ok: true, rev };
    },
    async delete(_appId, key, opts) {
      const args: Record<string, unknown> = { key };
      if (typeof opts?.expectedRev === "number" && Number.isSafeInteger(opts.expectedRev)) {
        args.expectedRev = opts.expectedRev;
      }
      const reply = await forwardStorageCall(fetcher, options.base, options.bridgeHandle, options.frameGeneration, {
        type: "goat.storage",
        id: 0,
        op: "delete",
        args,
      });
      if (!reply.ok) {
        return {
          ok: false,
          code: reply.code ?? "storage_failed",
          ...(reply.currentRev !== undefined ? { currentRev: reply.currentRev } : {}),
        };
      }
      return { ok: true, deleted: reply.value === true };
    },
  };
}

function readKvChangedEvent(raw: unknown): KvChangedEvent | null {
  if (!raw || typeof raw !== "object") return null;
  const ev = raw as Record<string, unknown>;
  if (ev.type !== "kv_changed" && ev.event !== "kv_changed") return null;
  if (typeof ev.key !== "string" || typeof ev.rev !== "number") return null;
  const op = ev.op === "delete" ? "delete" : "set";
  const source = typeof ev.source === "string" ? ev.source : "host";
  return { key: ev.key, rev: ev.rev, op, source };
}

export interface StorageEventsLoopOptions {
  readonly base: string;
  readonly bridgeHandle: string;
  readonly frameGeneration: number;
  readonly fetcher?: typeof fetch | undefined;
  readonly onKvChanged: (ev: KvChangedEvent) => void;
  readonly onAppToolCall: (call: AppToolCallEvent) => void;
  readonly retryDelayMs?: number | undefined;
}

/**
 * Starts the abortable live events long-poll loop required by Track A-Core:
 * `POST /api/artifacts/storage/events` with `{ frameGeneration, since }` (Bearer bridgeHandle).
 * Keeps the Level 1 frame registered as "open" on the host, forwarding `kv_changed` and `app_tool_call`.
 */
export function startAppStorageEventsLoop(options: StorageEventsLoopOptions): () => void {
  const fetcher = options.fetcher ?? fetch.bind(globalThis);
  const controller = new AbortController();
  let stopped = false;
  let since = 0;
  const retryDelayMs = options.retryDelayMs ?? 750;

  const wait = (ms: number): Promise<void> =>
    new Promise((resolve) => {
      if (stopped || controller.signal.aborted) {
        resolve();
        return;
      }
      const timer = setTimeout(resolve, ms);
      controller.signal.addEventListener(
        "abort",
        () => {
          clearTimeout(timer);
          resolve();
        },
        { once: true },
      );
    });

  const run = async () => {
    while (!stopped && !controller.signal.aborted) {
      try {
        const response = await fetcher(`${options.base}/api/artifacts/storage/events`, {
          method: "POST",
          headers: {
            "content-type": "application/json",
            authorization: `Bearer ${options.bridgeHandle}`,
          },
          body: JSON.stringify({ frameGeneration: options.frameGeneration, since }),
          credentials: "omit",
          cache: "no-store",
          signal: controller.signal,
        });
        if (stopped || controller.signal.aborted) return;
        if (response.status === 401 || response.status === 403 || response.status === 404) {
          // Stale frame handle or revoked bridge: terminate the poll cleanly.
          return;
        }
        if (!response.ok) {
          await wait(retryDelayMs);
          continue;
        }
        const json = (await response.json().catch(() => null)) as Record<string, unknown> | null;
        const payload =
          json?.value && typeof json.value === "object"
            ? (json.value as Record<string, unknown>)
            : json;
        if (payload) {
          if (typeof payload.seq === "number" && Number.isFinite(payload.seq)) {
            since = payload.seq;
          }
          const events = Array.isArray(payload.events) ? payload.events : [];
          for (const rawEv of events) {
            if (stopped || controller.signal.aborted) return;
            const kv = readKvChangedEvent(rawEv);
            if (kv) {
              options.onKvChanged(kv);
              continue;
            }
            const toolCall = readHostAppToolCall(rawEv);
            if (toolCall) {
              options.onAppToolCall(toolCall);
            }
          }
        }
      } catch {
        if (stopped || controller.signal.aborted) return;
        await wait(retryDelayMs);
      }
    }
  };

  void run();
  return () => {
    stopped = true;
    controller.abort();
  };
}

export interface AttachGoatAppBridgeOptions {
  readonly appId: string;
  readonly storageAllowed: boolean;
  readonly composerChipAllowed: boolean;
  readonly toolsAllowed?: boolean | undefined;
  readonly base: string | null;
  readonly bridgeHandle: string;
  readonly frameGeneration: number;
  readonly fetcher?: typeof fetch | undefined;
  readonly rpcTransport?: AppsHttpTransport | null | undefined;
  readonly documentLoads?: number | undefined;
  readonly outbox?: GoatAppsOutbox | undefined;
  readonly toolRelay?: GoatAppToolRelay | undefined;
  readonly onToolResultSubmit?: ToolResultSubmitter | undefined;
  readonly onComposerChip?: ((chip: ComposerAppChip) => void | Promise<void>) | undefined;
  readonly subscribeKvChanged?: ((listener: (ev: KvChangedEvent) => void) => () => void) | undefined;
  /** Enables the abortable `/api/artifacts/storage/events` long-poll while mounted (default: true when base & handle set). */
  readonly enableEventsLongPoll?: boolean | undefined;
  readonly pollRetryDelayMs?: number | undefined;
}

/**
 * Attaches the full GOAT Apps v2 bridge (storage v2, HTTP 409 conflicts, composer.attachChip, tools relay)
 * AND runs the abortable `/api/artifacts/storage/events` long-poll loop while the frame is mounted.
 */
export function attachGoatAppBridge(
  iframe: HTMLIFrameElement,
  options: AttachGoatAppBridgeOptions,
): () => void {
  const relay = options.toolRelay ?? sharedGoatAppToolRelay;
  const outbox = options.outbox ?? sharedGoatAppsOutbox;
  const fetcher = options.fetcher ?? fetch.bind(globalThis);
  const submitToolResult: ToolResultSubmitter =
    options.onToolResultSubmit ??
    ((payload) => submitAppToolResult(payload, options.rpcTransport));

  const kvListeners = new Set<(ev: KvChangedEvent) => void>();
  const dispatchKv = (ev: KvChangedEvent) => {
    for (const listener of kvListeners) listener(ev);
  };
  const detachExternalKv = options.subscribeKvChanged ? options.subscribeKvChanged(dispatchKv) : null;

  let stopEventsPoll: (() => void) | null = null;
  const shouldPoll =
    options.enableEventsLongPoll !== false &&
    Boolean(options.base) &&
    Boolean(options.bridgeHandle) &&
    (options.storageAllowed || options.toolsAllowed !== false);

  const startPollIfNeeded = () => {
    if (!shouldPoll || stopEventsPoll !== null || !options.base) return;
    stopEventsPoll = startAppStorageEventsLoop({
      base: options.base,
      bridgeHandle: options.bridgeHandle,
      frameGeneration: options.frameGeneration,
      fetcher,
      retryDelayMs: options.pollRetryDelayMs,
      onKvChanged: dispatchKv,
      onAppToolCall: (call) => {
        void relay.dispatchToolCall(call, submitToolResult);
      },
    });
  };

  const render: ArtifactRender = {
    renderUrl: `/api/artifacts/render/${encodeURIComponent(options.appId)}/index.html`,
    expiresAt: 0,
    artifactId: options.appId,
    version: 1,
    versionId: "live",
    contentSha256: "",
    frameGeneration: options.frameGeneration,
    capabilities: { storage: options.storageAllowed },
    bridgeHandle: options.bridgeHandle,
  };

  const bridgeOptions: ArtifactBridgeOptions = {
    appId: options.appId,
    composerChipAllowed: options.composerChipAllowed,
    offlineOutbox: outbox,
    subscribeKvChanged: (listener) => {
      kvListeners.add(listener);
      return () => {
        kvListeners.delete(listener);
      };
    },
    onComposerChip: (chip) => {
      if (options.onComposerChip) return options.onComposerChip(chip);
      attachAppComposerChip(chip);
    },
    registerToolPort:
      options.toolsAllowed === false
        ? undefined
        : (port) => {
            const unregister = relay.registerFrame(options.appId, port);
            startPollIfNeeded();
            return () => {
              stopEventsPoll?.();
              stopEventsPoll = null;
              unregister();
            };
          },
    onToolResult:
      options.toolsAllowed === false
        ? undefined
        : (result) => {
            relay.handleToolResult(options.appId, result, submitToolResult);
          },
  };

  const detachBridge = attachArtifactBridge(
    iframe,
    render,
    options.base,
    fetcher,
    options.documentLoads ?? 1,
    null,
    bridgeOptions,
  );

  // If tools are disabled but storage long-poll is enabled, start polling right away.
  if (options.toolsAllowed === false) {
    startPollIfNeeded();
  }

  return () => {
    stopEventsPoll?.();
    stopEventsPoll = null;
    detachExternalKv?.();
    kvListeners.clear();
    detachBridge();
  };
}
