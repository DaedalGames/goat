// Per-App 4-Way Permission Toggles (INV-05):
// Local Agent (default ON), Bots (default OFF), External ACP (default OFF), Network (default OFF).
// Also surfaces host-reported `app.notGranted` capabilities (including newly requested items after update_sha)
// and Level 2 sidecar consent approval bound to `app.bundleId`.
// Obeys PHIL-05 (single switch grammar) & PHIL-02 (quiet default indicators, explicit non-default warnings).
import { useState } from "react";
import "../i18n/groups/goatApps.ts";
import { useWebT } from "../i18n/index.ts";
import { goatAppsStore } from "./GoatAppsStore.ts";
import { CloseGlyph, ShieldCheckIcon } from "./GoatAppsIcons.tsx";
import { isLevel2Runtime, type GoatAppPermissions, type InstalledGoatApp } from "./types.ts";

type PermissionKey = "localAgent" | "bots" | "externalAcp" | "network";

const PERMISSION_ROWS: readonly {
  readonly key: PermissionKey;
  readonly defaultOn: boolean;
}[] = [
  { key: "localAgent", defaultOn: true },
  { key: "bots", defaultOn: false },
  { key: "externalAcp", defaultOn: false },
  { key: "network", defaultOn: false },
];

function isSidecarNotGrantedItem(item: string): boolean {
  const norm = item.trim().toLowerCase();
  return norm === "sidecar" || norm === "sidecarconsent" || norm === "sidecar_consent";
}

function matchesPermissionKey(item: string, key: PermissionKey): boolean {
  const norm = item.trim().toLowerCase().replaceAll("_", "");
  return norm === key.toLowerCase();
}

export function AppPermissionsPanel(props: {
  readonly app: InstalledGoatApp;
  readonly onClose?: (() => void) | undefined;
}) {
  const t = useWebT();
  const [busyKey, setBusyKey] = useState<PermissionKey | "sidecar" | null>(null);
  const [error, setError] = useState<string | null>(null);

  const notGranted = props.app.notGranted ?? [];
  const sidecarNeedsApproval =
    props.app.manifest.level === 2 &&
    (props.app.sidecarConsentAccepted === false || notGranted.some(isSidecarNotGrantedItem));
  const sidecarSpec = isLevel2Runtime(props.app.manifest.runtime) ? props.app.manifest.runtime.sidecar : null;

  const toggle = async (key: PermissionKey) => {
    setBusyKey(key);
    setError(null);
    const nextValue = !props.app.permissions[key];
    const patch: Partial<Pick<GoatAppPermissions, PermissionKey>> = { [key]: nextValue };
    const res = await goatAppsStore.updatePermissions(props.app.manifest.id, patch);
    setBusyKey(null);
    if (!res.ok) setError(res.message);
  };

  const approveSidecar = async () => {
    setBusyKey("sidecar");
    setError(null);
    const res = await goatAppsStore.approveSidecarConsent(props.app.manifest.id, props.app.bundleId);
    setBusyKey(null);
    if (!res.ok) setError(res.message);
  };

  return (
    <section className="goat-app-panel" data-app-permissions={props.app.manifest.id} aria-label={t("goatApps.permissions.title")}>
      <header className="goat-app-panel-head">
        <div className="goat-app-panel-title-row">
          <ShieldCheckIcon size={15} />
          <h3 className="goat-app-panel-title">{t("goatApps.permissions.title")}</h3>
        </div>
        {props.onClose ? (
          <button type="button" className="goat-app-icon-btn" aria-label={t("goatApps.actions.close")} onClick={props.onClose}>
            <CloseGlyph size={14} />
          </button>
        ) : null}
      </header>
      <p className="goat-app-panel-subtitle">
        {t("goatApps.permissions.subtitle", { namespace: props.app.manifest.mcp.namespace })}
      </p>

      {error ? (
        <div className="goat-app-inline-error" role="alert">
          {error}
        </div>
      ) : null}

      {notGranted.length > 0 ? (
        <div className="goat-app-not-granted-box" data-not-granted-banner="" role="status">
          <div className="goat-app-not-granted-head">
            <strong>{t("goatApps.permissions.notGrantedTitle", { count: notGranted.length })}</strong>
          </div>
          <p className="goat-app-not-granted-body">{t("goatApps.permissions.notGrantedBody")}</p>
          <div className="goat-app-not-granted-list">
            {notGranted.map((item) => (
              <span key={item} className="goat-app-signal-tag goat-app-signal-warn goat-app-mono" data-not-granted-item={item}>
                {item}
              </span>
            ))}
          </div>
        </div>
      ) : null}

      {sidecarNeedsApproval && sidecarSpec ? (
        <div className="goat-app-sidecar-consent" data-sidecar-reconsent-card="">
          <div className="goat-app-panel-title-row">
            <ShieldCheckIcon size={14} />
            <strong>{t("goatApps.import.sidecarTitle")}</strong>
          </div>
          <code className="goat-app-code-line">
            {t("goatApps.import.sidecarCommand", {
              command: `${sidecarSpec.command} ${sidecarSpec.args.join(" ")}`.trim(),
              idleSecs: sidecarSpec.idleTimeoutSecs,
            })}
          </code>
          {props.app.bundleId ? (
            <div className="goat-app-meta-quiet goat-app-mono">
              {t("goatApps.permissions.approveSidecar", { bundleId: props.app.bundleId })}
            </div>
          ) : null}
          <div>
            <button
              type="button"
              className="goat-app-btn-primary"
              data-approve-sidecar-consent=""
              disabled={busyKey === "sidecar"}
              onClick={() => void approveSidecar()}
            >
              {t("goatApps.permissions.approveSidecarAction")}
            </button>
          </div>
        </div>
      ) : null}

      <div className="goat-app-perm-list" role="group" aria-label={t("goatApps.permissions.title")}>
        {PERMISSION_ROWS.map((row) => {
          const checked = props.app.permissions[row.key];
          const deviated = checked !== row.defaultOn;
          const pendingApproval = notGranted.some((item) => matchesPermissionKey(item, row.key));
          const label = t(`goatApps.permissions.${row.key}.label`);
          const description = t(`goatApps.permissions.${row.key}.description`);
          return (
            <div key={row.key} className="goat-app-perm-row" data-permission-row={row.key}>
              <div className="goat-app-perm-copy">
                <div className="goat-app-perm-label-row">
                  <span className="goat-app-perm-label">{label}</span>
                  {deviated ? <span className="goat-app-deviation-dot" aria-hidden="true" /> : null}
                  {pendingApproval ? (
                    <span className="goat-app-signal-tag goat-app-signal-warn" data-permission-pending={row.key}>
                      {t("goatApps.permissions.needsApproval")}
                    </span>
                  ) : null}
                </div>
                <span className="goat-app-perm-desc">{description}</span>
              </div>
              <button
                type="button"
                role="switch"
                aria-checked={checked}
                aria-label={label}
                disabled={busyKey === row.key}
                data-permission-toggle={row.key}
                className={checked ? "goat-app-switch goat-app-switch-on" : "goat-app-switch"}
                onClick={() => void toggle(row.key)}
              >
                <span className="goat-app-switch-thumb" />
              </button>
            </div>
          );
        })}
      </div>
    </section>
  );
}
