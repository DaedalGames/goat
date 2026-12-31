// GOAT Apps Hub, Marketplace Catalog, and Full-Tab App Surface (Track A-Web, M0 Contracts).
// Recessed Precision layout: flush-docked sidebar + open flat well with single raised working surfaces (PHIL-01..07).
import { useState, type KeyboardEvent, type ReactNode } from "react";
import "../i18n/groups/goatApps.ts";
import { useWebT } from "../i18n/index.ts";
import * as P from "../paper/parts.tsx";
import type { UiState } from "../ui-state/uiState.ts";
import { isImeComposingEvent } from "../ui-state/ime.ts";
import { AppPermissionsPanel } from "./AppPermissionsPanel.tsx";
import { filterCatalogApps, OFFICIAL_APPS_CATALOG } from "./catalog.ts";
import { ConflictResolverDrawer } from "./ConflictResolverDrawer.tsx";
import { GitHubImportModal } from "./GitHubImportModal.tsx";
import { GoatAppFrame } from "./GoatAppFrame.tsx";
import {
  AppKindIcon,
  AppsGridIcon,
  CloseGlyph,
  ConflictSplitIcon,
  DockPanelIcon,
  FullTabIcon,
  GitBranchIcon,
  PublishUpIcon,
  SearchGlyph,
  ShieldCheckIcon,
} from "./GoatAppsIcons.tsx";
import { goatAppsStore, useGoatAppsState } from "./GoatAppsStore.ts";
import { openGoatAppInRightPanel } from "./navigation.ts";
import { sharedGoatAppsOutbox, useGoatAppsOutbox, type StorageExecutor } from "./outbox.ts";
import { PublishRemixDrawer } from "./PublishRemixDrawer.tsx";
import { isLevel2Runtime, isValidCommitSha, type CatalogAppEntry, type InstalledGoatApp } from "./types.ts";
import "./goatApps.css";

export interface GoatAppsModeProps {
  readonly top: ReactNode;
  readonly rail: ReactNode;
  readonly wrapSidebar: ((content: ReactNode) => ReactNode) | null;
  readonly activeThreadId: string | null;
  readonly setUi: (patch: Partial<UiState>) => void;
}

type CategoryFilter = "all" | CatalogAppEntry["category"];

export function GoatAppsMode(props: GoatAppsModeProps) {
  const t = useWebT();
  const snap = useGoatAppsState();
  const outboxSnap = useGoatAppsOutbox(sharedGoatAppsOutbox);

  if (!snap.loaded && !snap.loading) {
    goatAppsStore.ensureLoaded();
  }

  const [query, setQuery] = useState("");
  const [category, setCategory] = useState<CategoryFilter>("all");
  const [importSeed, setImportSeed] = useState<{
    readonly repoUrl?: string;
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

  const installedById = new Map(snap.installed.map((item) => [item.manifest.id, item]));
  const unresolvedConflicts = outboxSnap.conflicts.filter((c) => !c.resolved);
  const filteredCatalog = filterCatalogApps(OFFICIAL_APPS_CATALOG, query, category);
  const activeTabApp = snap.activeTabId ? (installedById.get(snap.activeTabId) ?? null) : null;
  const permissionsApp = permissionsAppId ? (installedById.get(permissionsAppId) ?? null) : null;
  const drawerApp = drawerState ? (installedById.get(drawerState.appId) ?? null) : null;

  const openInRightDock = (app: InstalledGoatApp) => {
    openGoatAppInRightPanel(props.activeThreadId, {
      appId: app.manifest.id,
      title: app.manifest.name,
      slot: "right_dock",
    });
    props.setUi({ mode: "threads" });
  };

  const handleCatalogInstall = async (entry: CatalogAppEntry) => {
    if (entry.manifest.level === 2) {
      // Level 2 Sidecar requires preview_github + explicit consent card bound to bundleId before install.
      setImportSeed({
        repoUrl: entry.repoUrl,
        commitSha: entry.pinnedSha,
      });
      return;
    }
    setBusyAppId(entry.id);
    await goatAppsStore.install({
      repoUrl: entry.repoUrl,
      commitSha: entry.pinnedSha,
    });
    setBusyAppId(null);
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

  const totalMcpTools = snap.installed.reduce((sum, app) => sum + app.manifest.mcp.tools.length, 0);

  const sidebarContent = (
    <P.Sidebar>
      <nav className="goat-apps-sidebar" aria-label={t("goatApps.nav")} data-goat-apps-sidebar="">
        <div className="goat-apps-sidebar-top">
          <button
            type="button"
            className="goat-app-btn-keycap"
            data-open-github-import=""
            onClick={() => setImportSeed({})}
          >
            <GitBranchIcon size={14} />
            <span>{t("goatApps.actions.importGitHub")}</span>
          </button>
        </div>

        <div className="goat-apps-sidebar-group">
          <button
            type="button"
            className={snap.activeTabId === null ? "goat-apps-side-row goat-apps-side-row-selected" : "goat-apps-side-row"}
            data-apps-nav-hub=""
            onClick={() => goatAppsStore.showHub()}
          >
            <AppsGridIcon size={14} />
            <span className="goat-apps-side-row-label">{t("goatApps.hub.title")}</span>
            <span className="goat-app-meta-quiet">{OFFICIAL_APPS_CATALOG.length}</span>
          </button>

          {unresolvedConflicts.length > 0 ? (
            <button
              type="button"
              className="goat-apps-side-row goat-apps-side-row-warn"
              data-apps-nav-conflicts=""
              onClick={() => setShowConflicts(true)}
            >
              <ConflictSplitIcon size={14} />
              <span className="goat-apps-side-row-label">{t("goatApps.conflicts.title")}</span>
              <span className="goat-app-signal-tag goat-app-signal-warn">{unresolvedConflicts.length}</span>
            </button>
          ) : null}
        </div>

        <div className="goat-apps-sidebar-section-label">{t("goatApps.installed.heading")}</div>
        <div className="goat-apps-sidebar-list" role="list">
          {snap.installed.length === 0 ? (
            <p className="goat-apps-sidebar-empty">{t("goatApps.installed.emptyShort")}</p>
          ) : (
            snap.installed.map((app) => {
              const active = snap.activeTabId === app.manifest.id;
              return (
                <button
                  key={app.manifest.id}
                  type="button"
                  role="listitem"
                  data-sidebar-app={app.manifest.id}
                  className={active ? "goat-apps-side-row goat-apps-side-row-selected" : "goat-apps-side-row"}
                  onClick={() => goatAppsStore.openTab(app.manifest.id)}
                >
                  <AppKindIcon icon={app.manifest.ui.icon} size={14} />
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
          <button
            type="button"
            role="tab"
            aria-selected={snap.activeTabId === null}
            className={snap.activeTabId === null ? "goat-apps-tab goat-apps-tab-active" : "goat-apps-tab"}
            onClick={() => goatAppsStore.showHub()}
          >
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
                <button
                  type="button"
                  role="tab"
                  aria-selected={active}
                  className="goat-apps-tab-select"
                  onClick={() => goatAppsStore.openTab(tabId)}
                >
                  <AppKindIcon icon={tabApp.manifest.ui.icon} size={13} />
                  <span>{tabApp.manifest.name}</span>
                </button>
                <button
                  type="button"
                  className="goat-apps-tab-close"
                  aria-label={t("goatApps.actions.closeTab", { name: tabApp.manifest.name })}
                  onClick={() => goatAppsStore.closeTab(tabId)}
                >
                  <CloseGlyph size={12} />
                </button>
              </div>
            );
          })}
        </div>
      ) : null}

      {activeTabApp ? (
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
              <AppPermissionsPanel
                app={permissionsApp}
                onClose={() => setPermissionsAppId(null)}
              />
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
                  <button
                    type="button"
                    className="goat-app-btn-secondary"
                    data-open-conflicts-hub=""
                    onClick={() => setShowConflicts(true)}
                  >
                    <ConflictSplitIcon size={14} />
                    <span>{t("goatApps.conflicts.badge", { count: unresolvedConflicts.length })}</span>
                  </button>
                ) : null}
                <button
                  type="button"
                  className="goat-app-btn-primary"
                  data-open-github-import-main=""
                  onClick={() => setImportSeed({})}
                >
                  <GitBranchIcon size={14} />
                  <span>{t("goatApps.actions.importGitHub")}</span>
                </button>
              </div>
            </header>

            <section className="goat-apps-metrics" aria-label={t("goatApps.metrics.aria")}>
              <div className="goat-apps-metric-card">
                <span className="goat-apps-metric-value">{snap.installed.length}</span>
                <span className="goat-apps-metric-label">{t("goatApps.metrics.installed")}</span>
              </div>
              <div className="goat-apps-metric-card">
                <span className="goat-apps-metric-value">{totalMcpTools}</span>
                <span className="goat-apps-metric-label">{t("goatApps.metrics.mcpTools")}</span>
              </div>
              <div className="goat-apps-metric-card">
                <span className="goat-apps-metric-value">{outboxSnap.pending.length}</span>
                <span className="goat-apps-metric-label">{t("goatApps.metrics.outboxPending")}</span>
              </div>
              <div className="goat-apps-metric-card">
                <span className="goat-apps-metric-value">{unresolvedConflicts.length}</span>
                <span className="goat-apps-metric-label">{t("goatApps.metrics.conflicts")}</span>
              </div>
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
                    const showingPerms = permissionsAppId === app.manifest.id;
                    return (
                      <article key={app.manifest.id} className="goat-apps-installed-card" data-installed-app={app.manifest.id}>
                        <div className="goat-apps-card-top">
                          <div className="goat-apps-card-ident">
                            <span className="goat-apps-card-icon">
                              <AppKindIcon icon={app.manifest.ui.icon} size={18} />
                            </span>
                            <div className="goat-apps-card-text">
                              <div className="goat-apps-card-name-row">
                                <span className="goat-apps-card-name">{app.manifest.name}</span>
                                <span className="goat-app-meta-quiet">
                                  {isLevel2Runtime(app.manifest.runtime) ? t("goatApps.level2Short") : t("goatApps.level1Short")}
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
                                  {t("goatApps.installed.shaTag", { sha: app.source.commitSha.slice(0, 10) })}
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
                              {(() => {
                                const pendingApproval = Array.from(
                                  new Set([
                                    ...(app.notGranted ?? []),
                                    ...(app.widenedPermissionsReconsent ?? []),
                                  ]),
                                );
                                return pendingApproval.length > 0 ? (
                                  <div className="goat-app-inline-error" role="status" data-reconsent-notice="">
                                    {t("goatApps.update.reconsentNotice", {
                                      permissions: pendingApproval.join(", "),
                                    })}
                                  </div>
                                ) : null;
                              })()}
                            </div>
                          </div>

                          <div className="goat-apps-card-actions">
                            <button
                              type="button"
                              className="goat-app-btn-primary"
                              data-open-fulltab={app.manifest.id}
                              onClick={() => goatAppsStore.openTab(app.manifest.id)}
                            >
                              <FullTabIcon size={13} />
                              <span>{t("goatApps.actions.openFullTab")}</span>
                            </button>
                            <button
                              type="button"
                              className="goat-app-btn-secondary"
                              data-open-dock={app.manifest.id}
                              onClick={() => openInRightDock(app)}
                            >
                              <DockPanelIcon size={13} />
                              <span>{t("goatApps.actions.openInDock")}</span>
                            </button>
                          </div>
                        </div>

                        <div className="goat-apps-card-footer">
                          <button
                            type="button"
                            className="goat-app-btn-quiet"
                            data-toggle-permissions={app.manifest.id}
                            onClick={() => setPermissionsAppId(showingPerms ? null : app.manifest.id)}
                          >
                            <ShieldCheckIcon size={13} />
                            <span>{t("goatApps.permissions.title")}</span>
                          </button>
                          <button
                            type="button"
                            className="goat-app-btn-quiet"
                            data-open-remix={app.manifest.id}
                            onClick={() => setDrawerState({ appId: app.manifest.id, tab: "remix" })}
                          >
                            <GitBranchIcon size={13} />
                            <span>{t("goatApps.remix.tab")}</span>
                          </button>
                          <button
                            type="button"
                            className="goat-app-btn-quiet"
                            data-open-publish={app.manifest.id}
                            onClick={() => setDrawerState({ appId: app.manifest.id, tab: "publish" })}
                          >
                            <PublishUpIcon size={13} />
                            <span>{t("goatApps.publish.tab")}</span>
                          </button>
                          <button
                            type="button"
                            className="goat-app-btn-quiet"
                            data-open-update-sha={app.manifest.id}
                            onClick={() =>
                              setShaEdit(
                                editingSha ? null : { appId: app.manifest.id, value: app.source.commitSha },
                              )
                            }
                          >
                            <span>{t("goatApps.actions.updateSha")}</span>
                          </button>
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
                            <input
                              className="goat-app-input goat-app-mono"
                              maxLength={40}
                              value={shaEdit.value}
                              aria-label={t("goatApps.import.shaLabel")}
                              onChange={(e) => setShaEdit({ appId: app.manifest.id, value: e.target.value })}
                              onKeyDown={onShaKeyDown}
                            />
                            <button
                              type="button"
                              className="goat-app-btn-primary"
                              disabled={!isValidCommitSha(shaEdit.value) || busyAppId === app.manifest.id}
                              onClick={() => void handleShaCommit()}
                            >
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

            <section className="goat-apps-section" data-catalog-section="">
              <div className="goat-apps-catalog-toolbar">
                <h2 className="goat-apps-section-title">{t("goatApps.catalog.heading")}</h2>
                <div className="goat-apps-toolbar-controls">
                  <div className="goat-apps-search">
                    <SearchGlyph size={14} />
                    <input
                      type="search"
                      data-catalog-search=""
                      value={query}
                      aria-label={t("goatApps.catalog.searchPlaceholder")}
                      placeholder={t("goatApps.catalog.searchPlaceholder")}
                      onChange={(e) => setQuery(e.target.value)}
                    />
                  </div>
                  <div className="goat-app-segment" role="tablist" aria-label={t("goatApps.catalog.filterAria")}>
                    {(["all", "design", "documents", "presentations", "sidecar"] as const).map((cat) => (
                      <button
                        key={cat}
                        type="button"
                        role="tab"
                        aria-selected={category === cat}
                        className={category === cat ? "goat-app-segment-btn goat-app-segment-active" : "goat-app-segment-btn"}
                        onClick={() => setCategory(cat)}
                      >
                        {t(`goatApps.catalog.category.${cat}`)}
                      </button>
                    ))}
                  </div>
                </div>
              </div>

              {filteredCatalog.length === 0 ? (
                <div className="goat-app-empty-card" data-catalog-empty="">
                  <p>{t("goatApps.catalog.empty")}</p>
                </div>
              ) : (
                <div className="goat-apps-catalog-grid">
                  {filteredCatalog.map((entry) => {
                    const installed = installedById.get(entry.id);
                    return (
                      <article key={entry.id} className="goat-apps-catalog-card" data-catalog-app={entry.id}>
                        <div className="goat-apps-catalog-card-head">
                          <span className="goat-apps-card-icon">
                            <AppKindIcon icon={entry.manifest.ui.icon} size={18} />
                          </span>
                          <div className="goat-apps-card-text">
                            <div className="goat-apps-card-name-row">
                              <span className="goat-apps-card-name">{entry.manifest.name}</span>
                              {entry.rank === 1 ? (
                                <span className="goat-app-meta-quiet">#1</span>
                              ) : null}
                            </div>
                            <span className="goat-app-meta-quiet">
                              {entry.manifest.level === 2
                                ? t("goatApps.catalog.badge.sidecar")
                                : entry.badge === "wasm"
                                  ? t("goatApps.catalog.badge.wasm")
                                  : t("goatApps.catalog.badge.web")}
                            </span>
                          </div>
                        </div>

                        <p className="goat-apps-card-desc">{entry.manifest.description}</p>

                        <div className="goat-apps-catalog-card-foot">
                          <span className="goat-app-meta-quiet goat-app-mono">
                            {entry.manifest.mcp.namespace} ({entry.manifest.mcp.tools.length})
                          </span>
                          {installed ? (
                            <button
                              type="button"
                              className="goat-app-btn-secondary"
                              data-catalog-open={entry.id}
                              onClick={() => goatAppsStore.openTab(entry.id)}
                            >
                              {t("goatApps.actions.open")}
                            </button>
                          ) : (
                            <button
                              type="button"
                              className="goat-app-btn-primary"
                              data-catalog-install={entry.id}
                              disabled={busyAppId === entry.id}
                              onClick={() => void handleCatalogInstall(entry)}
                            >
                              {busyAppId === entry.id ? t("goatApps.import.installing") : t("goatApps.actions.install")}
                            </button>
                          )}
                        </div>
                      </article>
                    );
                  })}
                </div>
              )}
            </section>
          </div>
        </div>
      )}

      {importSeed !== null ? (
        <GitHubImportModal
          initialRepoUrl={importSeed.repoUrl}
          initialCommitSha={importSeed.commitSha}
          onClose={() => setImportSeed(null)}
        />
      ) : null}

      {drawerApp && drawerState ? (
        <PublishRemixDrawer
          app={drawerApp}
          initialTab={drawerState.tab}
          onClose={() => setDrawerState(null)}
        />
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
