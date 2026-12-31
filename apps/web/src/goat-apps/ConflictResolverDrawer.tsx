// Opaque Side-by-Side Conflict Copy Resolver Drawer (INV-07).
// Displays any `conflict/<key>/<ts>` copies so zero offline edits are ever lost.
import { useState } from "react";
import "../i18n/groups/goatApps.ts";
import { useWebT } from "../i18n/index.ts";
import { CloseGlyph, ConflictSplitIcon } from "./GoatAppsIcons.tsx";
import { sharedGoatAppsOutbox, useGoatAppsOutbox, type GoatAppsOutbox, type StorageExecutor } from "./outbox.ts";

export function ConflictResolverDrawer(props: {
  readonly appId?: string | undefined;
  readonly outbox?: GoatAppsOutbox | undefined;
  readonly executor?: StorageExecutor | undefined;
  readonly onClose: () => void;
}) {
  const t = useWebT();
  const outbox = props.outbox ?? sharedGoatAppsOutbox;
  const executor = props.executor;
  const snap = useGoatAppsOutbox(outbox);
  const [busyId, setBusyId] = useState<string | null>(null);

  const visibleConflicts = snap.conflicts.filter(
    (entry) => !entry.resolved && (!props.appId || entry.appId === props.appId),
  );

  const resolve = async (id: string, choice: "keep_local" | "keep_remote" | "keep_both") => {
    setBusyId(id);
    await outbox.resolveConflict(id, choice, { executor });
    setBusyId(null);
  };

  return (
    <div className="goat-app-drawer-backdrop" role="presentation" onClick={props.onClose}>
      <aside
        className="goat-app-drawer goat-app-drawer-wide"
        role="dialog"
        aria-modal="true"
        aria-label={t("goatApps.conflicts.title")}
        data-conflict-resolver-drawer=""
        onClick={(e) => e.stopPropagation()}
      >
        <header className="goat-app-modal-head">
          <div className="goat-app-panel-title-row">
            <ConflictSplitIcon size={15} />
            <h2 className="goat-app-modal-title">{t("goatApps.conflicts.title")}</h2>
          </div>
          <button type="button" className="goat-app-icon-btn" aria-label={t("goatApps.actions.close")} onClick={props.onClose}>
            <CloseGlyph size={14} />
          </button>
        </header>

        <p className="goat-app-panel-subtitle">{t("goatApps.conflicts.subtitle")}</p>

        {visibleConflicts.length === 0 ? (
          <div className="goat-app-empty-card" data-conflicts-empty="">
            <p>{t("goatApps.conflicts.empty")}</p>
          </div>
        ) : (
          <div className="goat-app-conflict-list">
            {visibleConflicts.map((conflict) => (
              <article key={conflict.id} className="goat-app-conflict-card" data-conflict-id={conflict.id}>
                <div className="goat-app-conflict-meta">
                  <div>
                    <div className="goat-app-preview-name goat-app-mono">{conflict.originalKey}</div>
                    <div className="goat-app-meta-quiet goat-app-mono">{conflict.conflictKey}</div>
                  </div>
                  <span className="goat-app-meta-quiet">
                    {t("goatApps.conflicts.revPair", {
                      expected: conflict.expectedRev ?? 0,
                      remote: conflict.remoteRev ?? 0,
                    })}
                  </span>
                </div>

                <div className="goat-app-conflict-columns">
                  <div className="goat-app-conflict-pane">
                    <div className="goat-app-conflict-pane-head">{t("goatApps.conflicts.localCopy")}</div>
                    <pre className="goat-app-diff-well" data-conflict-local="">
                      {conflict.localValue ?? t("goatApps.conflicts.deletedMarker")}
                    </pre>
                  </div>
                  <div className="goat-app-conflict-pane">
                    <div className="goat-app-conflict-pane-head">{t("goatApps.conflicts.remoteCopy")}</div>
                    <pre className="goat-app-diff-well" data-conflict-remote="">
                      {conflict.remoteValue ?? t("goatApps.conflicts.deletedMarker")}
                    </pre>
                  </div>
                </div>

                <div className="goat-app-conflict-actions">
                  <button
                    type="button"
                    className="goat-app-btn-primary"
                    disabled={busyId === conflict.id}
                    data-resolve-keep-local={conflict.id}
                    onClick={() => void resolve(conflict.id, "keep_local")}
                  >
                    {t("goatApps.conflicts.keepLocal")}
                  </button>
                  <button
                    type="button"
                    className="goat-app-btn-secondary"
                    disabled={busyId === conflict.id}
                    data-resolve-keep-remote={conflict.id}
                    onClick={() => void resolve(conflict.id, "keep_remote")}
                  >
                    {t("goatApps.conflicts.keepRemote")}
                  </button>
                  <button
                    type="button"
                    className="goat-app-btn-secondary"
                    disabled={busyId === conflict.id}
                    data-resolve-keep-both={conflict.id}
                    onClick={() => void resolve(conflict.id, "keep_both")}
                  >
                    {t("goatApps.conflicts.keepBoth")}
                  </button>
                </div>
              </article>
            ))}
          </div>
        )}
      </aside>
    </div>
  );
}
