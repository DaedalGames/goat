// External store for pending phone account-admit approvals (1-click Approve / Deny cards with 6-digit SAS codes, T6).
// Consumes `host_status.phoneAccountAdmits` over the existing WebSocket feed (0 HTTP polling when the host advertises
// `phoneAccountAdmitsPush: true`), falling back to bounded visible-only HTTP polling ONLY when connected to an older
// host without WS push (or in standalone test subscriptions without a HostClient). Zero useEffect hooks.
import { visibleInterval } from "../lib/visibleInterval.ts";
import { resolveHostHttpConfig, type FleetHostHttpConfig } from "../fleet/fleetControlClient.ts";
import type { HostClient } from "../host/client.ts";
import {
  answerPhoneAccountAdmit,
  fetchPhoneAccountAdmits,
  type FetchLike,
  type PhoneAccountAdmitRequest,
} from "../auth/cloudAccountApi.ts";

const EMPTY: ReadonlyArray<PhoneAccountAdmitRequest> = [];
const FALLBACK_POLL_INTERVAL_MS = 3000;

let requests: ReadonlyArray<PhoneAccountAdmitRequest> = EMPTY;
const listeners = new Set<() => void>();
let stopPolling: (() => void) | null = null;
let inFlight = false;
let testConfigOverride: FleetHostHttpConfig | null | undefined;
let testFetchOverride: FetchLike | undefined;

function activeConfig(): FleetHostHttpConfig | null {
  if (testConfigOverride !== undefined) return testConfigOverride;
  return resolveHostHttpConfig();
}

function activeFetch(): FetchLike {
  return testFetchOverride ?? globalThis.fetch;
}

function sameAdmits(
  a: ReadonlyArray<PhoneAccountAdmitRequest>,
  b: ReadonlyArray<PhoneAccountAdmitRequest>,
): boolean {
  if (a === b) return true;
  if (a.length !== b.length) return false;
  return JSON.stringify(a) === JSON.stringify(b);
}

function emitStandalone(next: ReadonlyArray<PhoneAccountAdmitRequest>): void {
  if (sameAdmits(next, requests)) return;
  requests = next.length === 0 ? EMPTY : next;
  for (const l of listeners) l();
}

async function pollStandaloneOnce(): Promise<void> {
  if (inFlight || listeners.size === 0) return;
  const config = activeConfig();
  if (!config) return;
  inFlight = true;
  try {
    const next = await fetchPhoneAccountAdmits(config, activeFetch());
    emitStandalone(next);
  } catch {
    // Ignore transient local host / Pen restarts cleanly.
  } finally {
    inFlight = false;
  }
}

export interface ClientPhoneAccountAdmitsStore {
  readonly subscribe: (listener: () => void) => () => void;
  readonly getSnapshot: () => ReadonlyArray<PhoneAccountAdmitRequest>;
  readonly answer: (
    id: string,
    accept: boolean,
  ) => Promise<{ readonly ok: true; readonly state: string } | { readonly ok: false; readonly message: string }>;
}

const NOOP_CLIENT_STORE: ClientPhoneAccountAdmitsStore = {
  subscribe: () => () => {},
  getSnapshot: () => EMPTY,
  answer: (id, accept) => phoneAccountAdmitsStore.answer(id, accept),
};

const clientStores = new WeakMap<HostClient, ClientPhoneAccountAdmitsStore>();

/**
 * Per-HostClient store driven by `host_status` WS push (`phoneAccountAdmitsPush` + `phoneAccountAdmits`).
 * Eliminates permanent 3s blind HTTP polling on current hosts while preserving a safe fallback for older hosts.
 */
export function phoneAccountAdmitsStoreFor(client: HostClient | null): ClientPhoneAccountAdmitsStore {
  if (client === null) return NOOP_CLIENT_STORE;
  const cached = clientStores.get(client);
  if (cached !== undefined) return cached;

  let current: ReadonlyArray<PhoneAccountAdmitRequest> = EMPTY;
  const storeListeners = new Set<() => void>();
  let stopStatus: (() => void) | null = null;
  let stopFallback: (() => void) | null = null;
  let fallbackInFlight = false;

  const publish = (next: ReadonlyArray<PhoneAccountAdmitRequest>): void => {
    if (sameAdmits(next, current)) return;
    current = next.length === 0 ? EMPTY : next;
    for (const listener of [...storeListeners]) listener();
  };

  const stopHttpFallback = (): void => {
    stopFallback?.();
    stopFallback = null;
  };

  const pollFallbackOnce = async (): Promise<void> => {
    if (fallbackInFlight || storeListeners.size === 0) return;
    const config = activeConfig();
    if (!config) return;
    fallbackInFlight = true;
    try {
      const next = await fetchPhoneAccountAdmits(config, activeFetch());
      publish(next);
    } catch {
      // Ignore transient local host / Pen restarts cleanly.
    } finally {
      fallbackInFlight = false;
    }
  };

  const startHttpFallback = (): void => {
    if (stopFallback !== null || activeConfig() === null) return;
    const poll = () => void pollFallbackOnce();
    if (typeof document === "undefined" || document.visibilityState !== "hidden") poll();
    stopFallback = visibleInterval(poll, FALLBACK_POLL_INTERVAL_MS);
  };

  const store: ClientPhoneAccountAdmitsStore = {
    subscribe(listener: () => void): () => void {
      storeListeners.add(listener);
      if (storeListeners.size === 1 && stopStatus === null) {
        if (typeof client.watchHostStatus === "function") {
          stopStatus = client.watchHostStatus((status) => {
            if (status === null) {
              stopHttpFallback();
              return;
            }
            const pushed =
              status.phoneAccountAdmitsPush === true || Array.isArray(status.phoneAccountAdmits);
            if (pushed) {
              stopHttpFallback();
              publish(status.phoneAccountAdmits ?? EMPTY);
            } else {
              startHttpFallback();
            }
          });
        } else {
          startHttpFallback();
        }
      }
      return () => {
        storeListeners.delete(listener);
        if (storeListeners.size === 0) {
          stopStatus?.();
          stopStatus = null;
          stopHttpFallback();
        }
      };
    },
    getSnapshot(): ReadonlyArray<PhoneAccountAdmitRequest> {
      return current;
    },
    async answer(id: string, accept: boolean) {
      const config = activeConfig();
      if (!config) return { ok: false, message: "Local host unavailable." };
      const result = await answerPhoneAccountAdmit(config, id, accept, activeFetch());
      if (result.ok) {
        publish(current.filter((r) => r.id !== id));
      }
      return result;
    },
  };
  clientStores.set(client, store);
  return store;
}

export const phoneAccountAdmitsStore = {
  subscribe(listener: () => void): () => void {
    listeners.add(listener);
    if (listeners.size === 1 && stopPolling === null && activeConfig() !== null) {
      const poll = () => void pollStandaloneOnce();
      if (typeof document === "undefined" || document.visibilityState !== "hidden") poll();
      stopPolling = visibleInterval(poll, FALLBACK_POLL_INTERVAL_MS);
    }
    return () => {
      listeners.delete(listener);
      if (listeners.size === 0) {
        stopPolling?.();
        stopPolling = null;
      }
    };
  },
  getSnapshot(): ReadonlyArray<PhoneAccountAdmitRequest> {
    return requests;
  },
  async answer(id: string, accept: boolean): Promise<{ readonly ok: true; readonly state: string } | { readonly ok: false; readonly message: string }> {
    const config = activeConfig();
    if (!config) return { ok: false, message: "Local host unavailable." };
    const result = await answerPhoneAccountAdmit(config, id, accept, activeFetch());
    if (result.ok) {
      emitStandalone(requests.filter((r) => r.id !== id));
    }
    return result;
  },
  __resetForTests(opts?: {
    readonly requests?: ReadonlyArray<PhoneAccountAdmitRequest>;
    readonly config?: FleetHostHttpConfig | null;
    readonly fetchImpl?: FetchLike;
  }): void {
    stopPolling?.();
    stopPolling = null;
    inFlight = false;
    testConfigOverride = opts?.config;
    testFetchOverride = opts?.fetchImpl;
    requests = opts?.requests && opts.requests.length > 0 ? opts.requests : EMPTY;
    for (const listener of listeners) listener();
  },
};
