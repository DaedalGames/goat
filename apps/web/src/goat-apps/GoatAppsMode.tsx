import { useState, type KeyboardEvent, type ReactNode } from "react";
import "../i18n/groups/goatApps.ts";
import { useWebT } from "../i18n/index.ts";
import * as P from "../paper/parts.tsx";
import type { UiState } from "../ui-state/uiState.ts";
import { isImeComposingEvent } from "../ui-state/ime.ts";
import { AppPermissionsPanel } from "./AppPermissionsPanel.tsx";
import { AppsCatalog } from "./AppsCatalog.tsx";
import { SidebarPin } from "./appPins.tsx";
import { OFFICIAL_APPS_CATALOG } from "./catalog.ts";
import { ConflictResolverDrawer } from "./ConflictResolverDrawer.tsx";
import { GitHubImportModal } from "./GitHubImportModal.tsx";
import { GoatAppFrame } from "./GoatAppFrame.tsx";
import {
  AppKindIcon, AppsGridIcon, CloseGlyph, ConflictSplitIcon, DockPanelIcon,
  FullTabIcon, GitBranchIcon, PublishUpIcon, ShieldCheckIcon,
} from "./GoatAppsIcons.tsx";
import { goatAppsStore, useGoatAppsState } from "./GoatAppsStore.ts";
import { openGoatAppInRightPanel } from "./navigation.ts";
import { sharedGoatAppsOutbox, useGoatAppsOutbox, type StorageExecutor } from "./outbox.ts";
import { PublishRemixDrawer } from "./PublishRemixDrawer.tsx";
import { isValidCommitSha, type InstalledGoatApp } from "./types.ts";
import "./goatApps.css";

export interface GoatAppsModeProps {
  readonly top: ReactNode;
  readonly rail: ReactNode;
  readonly wrapSidebar: ((content: ReactNode) => ReactNode) | null;
  readonly activeThreadId: string | null;
  readonly setUi: (patch: Partial<UiState>) => void;
}

export function GoatAppsMode(props: GoatAppsModeProps) {
  const t = useWebT();
  const snap = useGoatAppsState();
  const outboxSnap = useGoatAppsOutbox(sharedGoatAppsOutbox);

  goatAppsStore.ensureLoaded();

  const [importSeed, setImportSeed] = useState<{
    readonly repoUrl?: string;
    readonly templateId?: string;
    readonly commitSha?: string;
  } | null>(null);
  const [permissionsAppId, setPermissionsAppId] = useState<string | null>(null);
  const [drawerState, setDrawerState] = useState<{
    readonly appId: string;
    readonly tab: "publish" | "remix";
  } | null>(null);
  const [showConflicts, setShowConflicts] = useState(false);
  const [conflictExecutor, setConflictExecutor] = useState<StorageExecutor | undefined>(undefined);
  const [shaEdit, setShaEdit] = useState<{ readonly appId: string; readonly value: string } | null>(null);
  const [busyAppId, setBusyAppId] = useState<string | null>(null);

  const visualApps = snap.installed.filter(app => app.manifest.ui);
  const installedById = new Map(snap.installed.map((item) => [item.manifest.id, item]));
  const unresolvedConflicts = outboxSnap.conflicts.filter((c) => !c.resolved);
  const activeTabApp = snap.activeTabId ? installedById.get(snap.activeTabId) : undefined;
  const permissionsApp = permissionsAppId ? (installedById.get(permissionsAppId) ?? null) : null;
  const drawerApp = drawerState ? (installedById.get(drawerState.appId) ?? null) : null;

  const openInRightDock = (app: InstalledGoatApp) => {
    openGoatAppInRightPanel(props.activeThreadId, { appId: app.manifest.id, title: app.manifest.name });
    props.setUi({ mode: "threads" });
  };

  const handleShaCommit = async () => {
    if (!shaEdit || !isValidCommitSha(shaEdit.value)) return;
    setBusyAppId(shaEdit.appId);
    const res = await goatAppsStore.updateSha(shaEdit.appId, shaEdit.value);
    setBusyAppId(null);
    if (res.ok) setShaEdit(null);
  };

  const onShaKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (isImeComposingEvent(event)) return;
    if (event.key === "Escape") {
      event.preventDefault();
      setShaEdit(null);
    } else if (event.key === "Enter") {
      event.preventDefault();
      void handleShaCommit();
    }
  };

  const metrics = [
    ["installed", snap.installed.length],
    ["mcpTools", snap.installed.reduce((sum, app) => sum + app.manifest.mcp.tools.length, 0)],
    ["outboxPending", outboxSnap.pending.length],
    ["conflicts", unresolvedConflicts.length],
  ] as const;

  const sidebarContent = (
    <P.Sidebar>
      <nav className="goat-apps-sidebar" aria-label={t("goatApps.nav")} data-goat-apps-sidebar="">
        <div className="goat-apps-sidebar-top">
          <button type="button" className="goat-app-btn-keycap" data-open-github-import=""
            onClick={() => setImportSeed({})}>
            <GitBranchIcon size={14} />
            <span>{t("goatApps.actions.importGitHub")}</span>
          </button>
        </div>

        <div className="goat-apps-sidebar-group">
          <button type="button"
            className={snap.activeTabId === null ? "goat-apps-side-row goat-apps-side-row-selected" : "goat-apps-side-row"}
            data-apps-nav-hub=""
            onClick={() => goatAppsStore.showHub()}>
            <AppsGridIcon size={14} />
            <span className="goat-apps-side-row-label">{t("goatApps.hub.title")}</span>
            <span className="goat-app-meta-quiet">{OFFICIAL_APPS_CATALOG.length}</span>
          </button>

          {unresolvedConflicts.length > 0 ? (
            <button type="button" className="goat-apps-side-row goat-apps-side-row-warn"
              data-apps-nav-conflicts=""
              onClick={() => setShowConflicts(true)}>
              <ConflictSplitIcon size={14} />
              <span className="goat-apps-side-row-label">{t("goatApps.conflicts.title")}</span>
              <span className="goat-app-signal-tag goat-app-signal-warn">{unresolvedConflicts.length}</span>
            </button>
          ) : null}
        </div>

        {visualApps.length > 0 && <div className="goat-apps-sidebar-section-label">{t("goatApps.installed.heading")}</div>}
        <div className="goat-apps-sidebar-list" role="list">
          {snap.installed.length === 0 ? (
            <p className="goat-apps-sidebar-empty">{t("goatApps.installed.emptyShort")}</p>
          ) : (
            visualApps.map((app) => {
              const active = snap.activeTabId === app.manifest.id;
              return (
                <button key={app.manifest.id} type="button" role="listitem"
                  data-sidebar-app={app.manifest.id}
                  className={active ? "goat-apps-side-row goat-apps-side-row-selected" : "goat-apps-side-row"}
                  onClick={() => goatAppsStore.openTab(app.manifest.id)}>
                  <AppKindIcon icon={app.manifest.ui?.icon ?? "apps"} size={14} />
                  <span className="goat-apps-side-row-label">{app.manifest.name}</span>
                  {app.remix?.active ? (
                    <span className="goat-app-deviation-dot" aria-hidden="true" />
                  ) : null}
                </button>
              );
            })
          )}
        </div>
      </nav>
    </P.Sidebar>
  );

  const main = (
    <main className="goat-apps-well" data-goat-apps-mode="" aria-label={t("goatApps.nav")}>
      {snap.openTabIds.length > 0 ? (
        <div className="goat-apps-tabbar" role="tablist" aria-label={t("goatApps.tabs.aria")}>
          <button type="button" role="tab" aria-selected={snap.activeTabId === null}
            className={snap.activeTabId === null ? "goat-apps-tab goat-apps-tab-active" : "goat-apps-tab"}
            onClick={() => goatAppsStore.showHub()}>
            <AppsGridIcon size={13} />
            <span>{t("goatApps.hub.title")}</span>
          </button>
          {snap.openTabIds.map((tabId) => {
            const tabApp = installedById.get(tabId);
            if (!tabApp) return null;
            const active = snap.activeTabId === tabId;
            return (
              <div
                key={tabId}
                className={active ? "goat-apps-tab goat-apps-tab-active" : "goat-apps-tab"}
                data-full-tab={tabId}
              >
                <button type="button" role="tab" aria-selected={active} className="goat-apps-tab-select"
                  onClick={() => goatAppsStore.openTab(tabId)}>
                  <AppKindIcon icon={tabApp.manifest.ui?.icon ?? "apps"} size={13} />
                  <span>{tabApp.manifest.name}</span>
                </button>
                <button type="button" className="goat-apps-tab-close"
                  aria-label={t("goatApps.actions.closeTab", { name: tabApp.manifest.name })}
                  onClick={() => goatAppsStore.closeTab(tabId)}>
                  <CloseGlyph size={12} />
                </button>
              </div>
            );
          })}
        </div>
      ) : null}

      {activeTabApp?.manifest.ui ? (
        <div className="goat-apps-fulltab-stage" data-fulltab-stage={activeTabApp.manifest.id}>
          <GoatAppFrame
            app={activeTabApp}
            slot="tab"
            onOpenPermissions={() => setPermissionsAppId(activeTabApp.manifest.id)}
            onOpenConflicts={(exec) => {
              setConflictExecutor(exec ?? undefined);
              setShowConflicts(true);
            }}
            onOpenInRightDock={() => openInRightDock(activeTabApp)}
          />
          {permissionsApp && permissionsApp.manifest.id === activeTabApp.manifest.id ? (
            <div className="goat-apps-inline-side">
              <AppPermissionsPanel app={permissionsApp} onClose={() => setPermissionsAppId(null)}/>
            </div>
          ) : null}
        </div>
      ) : (
        <div className="goat-apps-hub-scroll">
          <div className="goat-apps-hub-container">
            <header className="goat-apps-hub-head">
              <div>
                <h1 className="goat-apps-hub-title">{t("goatApps.hub.title")}</h1>
                <p className="goat-apps-hub-subtitle">{t("goatApps.hub.subtitle")}</p>
              </div>
              <div className="goat-apps-hub-head-actions">
                {unresolvedConflicts.length > 0 ? (
                  <button type="button" className="goat-app-btn-secondary" data-open-conflicts-hub=""
                    onClick={() => setShowConflicts(true)}>
                    <ConflictSplitIcon size={14} />
                    <span>{t("goatApps.conflicts.badge", { count: unresolvedConflicts.length })}</span>
                  </button>
                ) : null}
                <button type="button" className="goat-app-btn-primary" data-open-github-import-main=""
                  onClick={() => setImportSeed({})}>
                  <GitBranchIcon size={14} />
                  <span>{t("goatApps.actions.importGitHub")}</span>
                </button>
              </div>
            </header>

            <section className="goat-apps-metrics" aria-label={t("goatApps.metrics.aria")}>
              {metrics.map(([label, value]) => (
                <div key={label} className="goat-apps-metric-card">
                  <span className="goat-apps-metric-value">{value}</span>
                  <span className="goat-apps-metric-label">{t(`goatApps.metrics.${label}`)}</span>
                </div>
              ))}
            </section>

            {snap.error ? (
              <div className="goat-app-inline-error" role="alert">
                {snap.error}
              </div>
            ) : null}

            {snap.installed.length > 0 ? (
              <section className="goat-apps-section" data-installed-section="">
                <h2 className="goat-apps-section-title">{t("goatApps.installed.heading")}</h2>
                <div className="goat-apps-installed-list">
                  {snap.installed.map((app) => {
                    const editingSha = shaEdit?.appId === app.manifest.id;
                    const pending = new Set([...(app.notGranted ?? []), ...(app.widenedPermissionsReconsent ?? [])]);
                    const showingPerms = permissionsAppId === app.manifest.id;
                    return (
                      <article key={app.manifest.id} className="goat-apps-installed-card" data-installed-app={app.manifest.id}>
                        <div className="goat-apps-card-top">
                          <div className="goat-apps-card-ident">
                            <span className="goat-apps-card-icon">
                              <AppKindIcon icon={app.manifest.ui?.icon ?? "apps"} size={18} />
                            </span>
                            <div className="goat-apps-card-text">
                              <div className="goat-apps-card-name-row">
                                <span className="goat-apps-card-name">{app.manifest.name}</span>
                                <span className="goat-app-meta-quiet">
                                  {!app.manifest.ui ? t("goatApps.headless") : app.manifest.level === 2 ? t("goatApps.level2Short") : t("goatApps.level1Short")}
                                </span>
                                {app.remix?.active ? (
                                  <span className="goat-app-signal-tag" data-remix-badge="">
                                    {t("goatApps.remix.badge")}
                                  </span>
                                ) : null}
                              </div>
                              <p className="goat-apps-card-desc">{app.manifest.description}</p>
                              <div className="goat-apps-card-meta-line">
                                <span className="goat-app-mono">{app.manifest.mcp.namespace}</span>
                                <span>·</span>
                                <span className="goat-app-mono">
                                  {app.source.commitSha ? t("goatApps.installed.shaTag", { sha: app.source.commitSha.slice(0, 10) }) : t("goatApps.import.local")}
                                </span>
                                {app.manifest.remixOf ? (
                                  <>
                                    <span>·</span>
                                    <span className="goat-app-mono" data-remix-of="">
                                      {t("goatApps.remix.basedOn", {
                                        repo: app.manifest.remixOf.repo,
                                        sha: app.manifest.remixOf.commitSha.slice(0, 7),
                                      })}
                                    </span>
                                  </>
                                ) : null}
                              </div>
                              {pending.size > 0 && (
                                <div className="goat-app-inline-error" role="status" data-reconsent-notice="">
                                  {t("goatApps.update.reconsentNotice", { permissions: [...pending].join(", ") })}
                                </div>
                              )}
                            </div>
                          </div>

                          {app.manifest.ui && <div className="goat-apps-card-actions">
                            <button type="button" className="goat-app-btn-primary"
                              data-open-fulltab={app.manifest.id}
                              onClick={() => goatAppsStore.openTab(app.manifest.id)}>
                              <FullTabIcon size={13} />
                              <span>{t("goatApps.actions.openFullTab")}</span>
                            </button>
                            <button type="button" className="goat-app-btn-secondary"
                              data-open-dock={app.manifest.id}
                              onClick={() => openInRightDock(app)}>
                              <DockPanelIcon size={13} />
                              <span>{t("goatApps.actions.openInDock")}</span>
                            </button>
                          </div>}
                        </div>

                        <div className="goat-apps-card-footer">
                          <SidebarPin app={app} />
                          <button type="button" className="goat-app-btn-quiet"
                            data-toggle-permissions={app.manifest.id}
                            onClick={() => setPermissionsAppId(showingPerms ? null : app.manifest.id)}>
                            <ShieldCheckIcon size={13} />
                            <span>{t("goatApps.permissions.title")}</span>
                          </button>
                          <button type="button" className="goat-app-btn-quiet"
                            data-open-remix={app.manifest.id}
                            onClick={() => setDrawerState({ appId: app.manifest.id, tab: "remix" })}>
                            <GitBranchIcon size={13} />
                            <span>{t("goatApps.remix.tab")}</span>
                          </button>
                          <button type="button" className="goat-app-btn-quiet"
                            data-open-publish={app.manifest.id}
                            onClick={() => setDrawerState({ appId: app.manifest.id, tab: "publish" })}>
                            <PublishUpIcon size={13} />
                            <span>{t("goatApps.publish.tab")}</span>
                          </button>
                          {app.source.commitSha && <button
                            type="button"
                            className="goat-app-btn-quiet"
                            data-open-update-sha={app.manifest.id}
                            onClick={() =>
                              setShaEdit(editingSha ? null : { appId: app.manifest.id, value: app.source.commitSha ?? "" })
                            }
                          >
                            <span>{t("goatApps.actions.updateSha")}</span>
                          </button>}
                          <span className="goat-app-spacer" />
                          <button
                            type="button"
                            className="goat-app-btn-quiet goat-app-btn-danger"
                            data-uninstall-app={app.manifest.id}
                            disabled={busyAppId === app.manifest.id}
                            onClick={() => {
                              setBusyAppId(app.manifest.id);
                              void goatAppsStore.uninstall(app.manifest.id).finally(() => setBusyAppId(null));
                            }}
                          >
                            <span>{t("goatApps.actions.uninstall")}</span>
                          </button>
                        </div>

                        {editingSha ? (
                          <div className="goat-apps-sha-inline" data-sha-editor={app.manifest.id}>
                            <input className="goat-app-input goat-app-mono" maxLength={40}
                              value={shaEdit.value} aria-label={t("goatApps.import.shaLabel")}
                              onChange={(e) => setShaEdit({ appId: app.manifest.id, value: e.target.value })}
                              onKeyDown={onShaKeyDown}/>
                            <button type="button" className="goat-app-btn-primary"
                              disabled={!isValidCommitSha(shaEdit.value) || busyAppId === app.manifest.id}
                              onClick={() => void handleShaCommit()}>
                              {t("goatApps.actions.saveSha")}
                            </button>
                          </div>
                        ) : null}

                        {showingPerms ? (
                          <div className="goat-apps-card-perms">
                            <AppPermissionsPanel app={app} />
                          </div>
                        ) : null}
                      </article>
                    );
                  })}
                </div>
              </section>
            ) : null}

            <AppsCatalog installed={installedById} onImport={setImportSeed} onManage={setPermissionsAppId} />
          </div>
        </div>
      )}

      {importSeed !== null ? (
        <GitHubImportModal templateId={importSeed.templateId} initialRepoUrl={importSeed.repoUrl}
          initialCommitSha={importSeed.commitSha} onClose={() => setImportSeed(null)}/>
      ) : null}

      {drawerApp && drawerState ? (
        <PublishRemixDrawer app={drawerApp} initialTab={drawerState.tab}
          onClose={() => setDrawerState(null)}/>
      ) : null}

      {showConflicts ? (
        <ConflictResolverDrawer
          executor={conflictExecutor}
          onClose={() => {
            setShowConflicts(false);
            setConflictExecutor(undefined);
          }}
        />
      ) : null}
    </main>
  );

  return (
    <P.Frame
      top={props.top}
      rail={props.rail}
      sidebar={props.wrapSidebar ? props.wrapSidebar(sidebarContent) : null}
      main={main}
    />
  );
}
