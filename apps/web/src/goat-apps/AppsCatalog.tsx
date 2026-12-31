import { useState } from "react";
import { useWebT } from "../i18n/index.ts";
import { filterCatalogApps, OFFICIAL_APPS_CATALOG } from "./catalog.ts";
import { AppKindIcon, SearchGlyph } from "./GoatAppsIcons.tsx";
import { goatAppsStore } from "./GoatAppsStore.ts";
import type { CatalogEntry, InstalledGoatApp } from "./types.ts";

export function AppsCatalog({ installed, onImport, onManage }: {
  installed: ReadonlyMap<string, InstalledGoatApp>;
  onImport: (seed: { repoUrl?: string; commitSha?: string; templateId?: string }) => void;
  onManage: (appId: string) => void;
}) {
  const t = useWebT();
  const [busyAppId, setBusyAppId] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState<"all" | CatalogEntry["category"]>("all");
  const filteredCatalog = filterCatalogApps(OFFICIAL_APPS_CATALOG, query, category);
  const handleCatalogInstall = async (entry: CatalogEntry) => {
    if (entry.category === "bridge") return onImport({ templateId: entry.id });
    const source = { repoUrl: entry.repoUrl, commitSha: entry.pinnedSha };
    if (entry.manifest.level === 2) return onImport(source);
    setBusyAppId(entry.id);
    await goatAppsStore.install(source);
    setBusyAppId(null);
  };

  return (
    <section className="goat-apps-section" data-catalog-section="">
      <div className="goat-apps-catalog-toolbar">
        <h2 className="goat-apps-section-title">{t("goatApps.catalog.heading")}</h2>
        <div className="goat-apps-toolbar-controls">
          <div className="goat-apps-search">
            <SearchGlyph size={14} />
            <input type="search" data-catalog-search="" value={query}
              aria-label={t("goatApps.catalog.searchPlaceholder")}
              placeholder={t("goatApps.catalog.searchPlaceholder")}
              onChange={(e) => setQuery(e.target.value)}/>
          </div>
          <div className="goat-app-segment" role="tablist" aria-label={t("goatApps.catalog.filterAria")}>
            {(["all", "design", "documents", "presentations", "sidecar", "bridge"] as const).map((cat) => (
              <button key={cat} type="button" role="tab" aria-selected={category === cat}
                className={category === cat ? "goat-app-segment-btn goat-app-segment-active" : "goat-app-segment-btn"}
                onClick={() => setCategory(cat)}>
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
            const app = installed.get(entry.id);
            return (
              <article key={entry.id} className="goat-apps-catalog-card" data-catalog-app={entry.id}>
                <div className="goat-apps-catalog-card-head">
                  <span className="goat-apps-card-icon">
                    <AppKindIcon icon={entry.category === "bridge" ? "bridge" : entry.manifest.ui?.icon ?? "apps"} size={18} />
                  </span>
                  <div className="goat-apps-card-text">
                    <div className="goat-apps-card-name-row">
                      <span className="goat-apps-card-name">{entry.manifest.name}</span>
                      {entry.rank === 1 ? (
                        <span className="goat-app-meta-quiet">#1</span>
                      ) : null}
                    </div>
                    <span className="goat-app-meta-quiet">
                      {entry.category === "bridge" ? t("goatApps.catalog.badge.bridge") : entry.manifest.level === 2
                        ? t("goatApps.catalog.badge.sidecar")
                        : entry.badge === "wasm"
                          ? t("goatApps.catalog.badge.wasm")
                          : t("goatApps.catalog.badge.web")}
                    </span>
                  </div>
                </div>

                <p className="goat-apps-card-desc">{entry.category === "bridge" ? t("goatApps.catalog.speedwagon") : entry.manifest.description}</p>

                <div className="goat-apps-catalog-card-foot">
                  <span className="goat-app-meta-quiet goat-app-mono">
                    {entry.category === "bridge" ? entry.id : `${entry.manifest.mcp.namespace} (${entry.manifest.mcp.tools.length})`}
                  </span>
                  {app ? (
                    <button type="button" className="goat-app-btn-secondary" data-catalog-open={entry.id}
                      onClick={() => app.manifest.ui ? goatAppsStore.openTab(entry.id) : onManage(entry.id)}>
                      {app.manifest.ui ? t("goatApps.actions.open") : t("goatApps.permissions.title")}
                    </button>
                  ) : (
                    <button type="button" className="goat-app-btn-primary"
                      data-catalog-install={entry.id} disabled={busyAppId === entry.id}
                      onClick={() => void handleCatalogInstall(entry)}>
                      {busyAppId === entry.id ? t("goatApps.import.installing") : entry.category === "bridge" ? t("goatApps.catalog.importBridge") : t("goatApps.actions.install")}
                    </button>
                  )}
                </div>
              </article>
            );
          })}
        </div>
      )}
    </section>
  );
}
