// External store for GOAT Apps UI state backed strictly by Track A-Core HTTP RPCs (`appsApi.ts`).
// Uses useSyncExternalStore so components need zero React effect hooks.
import { useSyncExternalStore } from "react";
import {
  getGoatApp,
  installGitHubApp,
  listGoatApps,
  publishPrepareApp,
  remixLocalApp,
  setAppPermissions,
  uninstallGoatApp,
  updateAppSha,
  type AppsApiResult,
  type AppsHttpTransport,
} from "./appsApi.ts";
import type {
  GoatAppPermissions,
  InstalledGoatApp,
  LocalRemixResult,
  PublishPrepareResult,
} from "./types.ts";

export interface GoatAppsStoreSnapshot {
  readonly loaded: boolean;
  readonly loading: boolean;
  readonly error: string | null;
  readonly installed: readonly InstalledGoatApp[];
  readonly openTabIds: readonly string[];
  readonly activeTabId: string | null;
  readonly lastSelectionChipByApp: Readonly<Record<string, { readonly label: string; readonly summary?: string }>>;
}

const INITIAL_SNAPSHOT: GoatAppsStoreSnapshot = Object.freeze({
  loaded: false,
  loading: false,
  error: null,
  installed: Object.freeze([]),
  openTabIds: Object.freeze([]),
  activeTabId: null,
  lastSelectionChipByApp: Object.freeze({}),
});

class GoatAppsStore {
  private snapshot: GoatAppsStoreSnapshot = INITIAL_SNAPSHOT;
  private readonly listeners = new Set<() => void>();
  private loadingPromise: Promise<void> | null = null;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  getSnapshot = (): GoatAppsStoreSnapshot => this.snapshot;

  private set(patch: Partial<GoatAppsStoreSnapshot>): void {
    this.snapshot = { ...this.snapshot, ...patch };
    for (const listener of this.listeners) listener();
  }

  async refresh(transport?: AppsHttpTransport | null): Promise<void> {
    if (this.loadingPromise) return this.loadingPromise;
    this.set({ loading: true, error: null });
    this.loadingPromise = listGoatApps(transport)
      .then((res) => {
        if (res.ok) {
          this.set({
            loaded: true,
            loading: false,
            error: null,
            installed: Object.freeze([...res.value]),
          });
        } else {
          this.set({ loaded: true, loading: false, error: res.message });
        }
      })
      .finally(() => {
        this.loadingPromise = null;
      });
    return this.loadingPromise;
  }

  ensureLoaded(transport?: AppsHttpTransport | null): void {
    if (this.snapshot.loaded || this.snapshot.loading || this.loadingPromise) return;
    queueMicrotask(() => {
      if (!this.snapshot.loaded && !this.snapshot.loading) {
        void this.refresh(transport);
      }
    });
  }

  async refreshApp(appId: string, transport?: AppsHttpTransport | null): Promise<AppsApiResult<InstalledGoatApp>> {
    const res = await getGoatApp(appId, transport);
    if (res.ok) {
      const exists = this.snapshot.installed.some((a) => a.manifest.id === appId);
      const next = exists
        ? this.snapshot.installed.map((a) => (a.manifest.id === appId ? res.value : a))
        : [res.value, ...this.snapshot.installed];
      this.set({ error: null, installed: Object.freeze(next) });
    }
    return res;
  }

  async install(
    input: {
      readonly repoUrl: string;
      readonly commitSha: string;
      readonly acceptSidecarConsent?: boolean | undefined;
      readonly bundleId?: string | undefined;
    },
    transport?: AppsHttpTransport | null,
  ): Promise<AppsApiResult<InstalledGoatApp>> {
    const res = await installGitHubApp(
      { repoUrl: input.repoUrl, commitSha: input.commitSha },
      transport,
    );
    if (!res.ok) {
      this.set({ error: res.message });
      return res;
    }

    let installedApp = res.value;
    const upsertInstalled = (app: InstalledGoatApp) => {
      const rest = this.snapshot.installed.filter((a) => a.manifest.id !== app.manifest.id);
      this.set({
        loaded: true,
        error: null,
        installed: Object.freeze([app, ...rest]),
      });
    };
    upsertInstalled(installedApp);

    // Track A-Core contract: install_github ignores acceptSidecarConsent; Level 2 consent is granted
    // explicitly via POST /api/apps/rpc/set_permissions { appId, sidecarConsent: true, bundleId }.
    if (input.acceptSidecarConsent === true && installedApp.manifest.level === 2) {
      const consentBundleId = input.bundleId ?? installedApp.bundleId;
      const consentRes = await setAppPermissions(
        installedApp.manifest.id,
        {
          sidecarConsent: true,
          ...(consentBundleId ? { bundleId: consentBundleId } : {}),
        },
        transport,
      );
      if (!consentRes.ok) {
        this.set({ error: consentRes.message });
        return consentRes;
      }
      installedApp = consentRes.value;
      upsertInstalled(installedApp);
    }

    return { ok: true, value: installedApp };
  }

  async approveSidecarConsent(
    appId: string,
    bundleId?: string | undefined,
    transport?: AppsHttpTransport | null,
  ): Promise<AppsApiResult<InstalledGoatApp>> {
    const res = await setAppPermissions(
      appId,
      {
        sidecarConsent: true,
        ...(bundleId ? { bundleId } : {}),
      },
      transport,
    );
    if (res.ok) {
      this.set({
        error: null,
        installed: Object.freeze(
          this.snapshot.installed.map((a) => (a.manifest.id === appId ? res.value : a)),
        ),
      });
    } else {
      this.set({ error: res.message });
    }
    return res;
  }

  async updateSha(
    appId: string,
    commitSha: string,
    transport?: AppsHttpTransport | null,
  ): Promise<AppsApiResult<InstalledGoatApp>> {
    const previous = this.snapshot.installed.find((a) => a.manifest.id === appId) ?? null;
    const res = await updateAppSha({ appId, commitSha }, transport);
    if (res.ok) {
      let nextApp = res.value;
      if (previous) {
        const widened: string[] = [...(nextApp.widenedPermissionsReconsent ?? [])];
        if (!previous.manifest.permissions.network && nextApp.manifest.permissions.network && !widened.includes("network")) {
          widened.push("network");
        }
        if (!previous.manifest.permissions.bots && nextApp.manifest.permissions.bots && !widened.includes("bots")) {
          widened.push("bots");
        }
        if (!previous.manifest.permissions.externalAcp && nextApp.manifest.permissions.externalAcp && !widened.includes("externalAcp")) {
          widened.push("externalAcp");
        }
        if (previous.manifest.level === 1 && nextApp.manifest.level === 2 && !widened.includes("sidecar")) {
          widened.push("sidecar");
        }
        if (widened.length > 0) {
          // Reset newly widened permissions to OFF pending explicit user re-approval.
          nextApp = {
            ...nextApp,
            permissions: {
              ...nextApp.permissions,
              ...(widened.includes("network") ? { network: false } : {}),
              ...(widened.includes("bots") ? { bots: false } : {}),
              ...(widened.includes("externalAcp") ? { externalAcp: false } : {}),
            },
            ...(widened.includes("sidecar") ? { sidecarConsentAccepted: false } : {}),
            widenedPermissionsReconsent: Object.freeze(widened),
          };
        }
      }
      this.set({
        error: null,
        installed: Object.freeze(
          this.snapshot.installed.map((a) => (a.manifest.id === appId ? nextApp : a)),
        ),
      });
      return { ok: true, value: nextApp };
    } else {
      this.set({ error: res.message });
    }
    return res;
  }

  async uninstall(
    appId: string,
    transport?: AppsHttpTransport | null,
  ): Promise<AppsApiResult<{ readonly appId: string }>> {
    const res = await uninstallGoatApp(appId, transport);
    if (res.ok) {
      const openTabIds = this.snapshot.openTabIds.filter((id) => id !== appId);
      const activeTabId =
        this.snapshot.activeTabId === appId ? (openTabIds[openTabIds.length - 1] ?? null) : this.snapshot.activeTabId;
      this.set({
        error: null,
        installed: Object.freeze(this.snapshot.installed.filter((a) => a.manifest.id !== appId)),
        openTabIds: Object.freeze(openTabIds),
        activeTabId,
      });
    } else {
      this.set({ error: res.message });
    }
    return res;
  }

  async updatePermissions(
    appId: string,
    permissions: Partial<Pick<GoatAppPermissions, "localAgent" | "bots" | "externalAcp" | "network">>,
    transport?: AppsHttpTransport | null,
  ): Promise<AppsApiResult<InstalledGoatApp>> {
    const res = await setAppPermissions(appId, { permissions }, transport);
    if (res.ok) {
      this.set({
        error: null,
        installed: Object.freeze(
          this.snapshot.installed.map((a) => (a.manifest.id === appId ? res.value : a)),
        ),
      });
    } else {
      this.set({ error: res.message });
    }
    return res;
  }

  async toggleRemix(
    appId: string,
    action: "enable" | "reset",
    transport?: AppsHttpTransport | null,
  ): Promise<AppsApiResult<{ readonly remix: LocalRemixResult; readonly app?: InstalledGoatApp | undefined }>> {
    const res = await remixLocalApp(appId, action, transport);
    if (res.ok) {
      if (res.value.app) {
        const updatedApp = res.value.app;
        this.set({
          error: null,
          installed: Object.freeze(
            this.snapshot.installed.map((a) => (a.manifest.id === appId ? updatedApp : a)),
          ),
        });
      } else {
        await this.refresh(transport);
      }
    } else {
      this.set({ error: res.message });
    }
    return res;
  }

  async preparePublish(
    input: {
      readonly appId: string;
      readonly visibility: "private" | "public";
      readonly repoName?: string | undefined;
      readonly confirmCodeOnly: boolean;
    },
    transport?: AppsHttpTransport | null,
  ): Promise<AppsApiResult<PublishPrepareResult>> {
    return publishPrepareApp(input, transport);
  }

  openTab(appId: string): void {
    const openTabIds = this.snapshot.openTabIds.includes(appId)
      ? this.snapshot.openTabIds
      : Object.freeze([...this.snapshot.openTabIds, appId]);
    this.set({ openTabIds, activeTabId: appId });
  }

  closeTab(appId: string): void {
    const openTabIds = this.snapshot.openTabIds.filter((id) => id !== appId);
    const activeTabId =
      this.snapshot.activeTabId === appId ? (openTabIds[openTabIds.length - 1] ?? null) : this.snapshot.activeTabId;
    this.set({ openTabIds: Object.freeze(openTabIds), activeTabId });
  }

  showHub(): void {
    this.set({ activeTabId: null });
  }

  noteSelectionChip(appId: string, label: string, summary?: string): void {
    this.set({
      lastSelectionChipByApp: Object.freeze({
        ...this.snapshot.lastSelectionChipByApp,
        [appId]: { label, ...(summary ? { summary } : {}) },
      }),
    });
  }

  resetForTest(): void {
    this.snapshot = INITIAL_SNAPSHOT;
    this.loadingPromise = null;
    for (const listener of this.listeners) listener();
  }
}

export const goatAppsStore = new GoatAppsStore();

export function useGoatAppsState(): GoatAppsStoreSnapshot {
  return useSyncExternalStore(
    goatAppsStore.subscribe,
    goatAppsStore.getSnapshot,
    goatAppsStore.getSnapshot,
  );
}

export function useGoatAppSelectionChip(
  appId: string,
): { readonly label: string; readonly summary?: string } | null {
  return useSyncExternalStore(
    goatAppsStore.subscribe,
    () => goatAppsStore.getSnapshot().lastSelectionChipByApp[appId] ?? null,
    () => null,
  );
}
