import { useState } from "react";
import "../i18n/groups/goatApps.ts";
import { useWebT } from "../i18n/index.ts";
import { goatAppsStore } from "./GoatAppsStore.ts";
import { CloseGlyph, ShieldCheckIcon } from "./GoatAppsIcons.tsx";
import { BridgeSettings } from "./BridgeSettings.tsx";
import { isLevel2Runtime, type InstalledGoatApp } from "./types.ts";

const OWNER_KEYS = ["localAgent", "bots"] as const;
const PERMISSION_ROWS = ["owner", "externalAcp", "network"] as const;

function isSidecarNotGrantedItem(item: string): boolean {
  const norm = item.trim().toLowerCase();
  return norm === "sidecar" || norm === "sidecarconsent" || norm === "sidecar_consent";
}

function matchesPermissionKey(item: string, key: string): boolean {
  const norm = item.trim().toLowerCase().replaceAll("_", "");
  return norm === key.toLowerCase();
}

export function AppPermissionsPanel(props: {
  readonly app: InstalledGoatApp;
  readonly onClose?: (() => void) | undefined;
}) {
  const t = useWebT();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const { app } = props;
  const localAgent = app.permissions.localAgent === true, bots = app.permissions.bots === true;
  const mixed = localAgent !== bots;
  const notGranted = [...new Set([...(app.notGranted ?? []), ...(app.widenedPermissionsReconsent ?? [])])];
  const sidecarNeedsApproval =
    props.app.manifest.level === 2 &&
    (props.app.sidecarConsentAccepted === false || notGranted.some(isSidecarNotGrantedItem));
  const sidecarSpec = isLevel2Runtime(props.app.manifest.runtime) ? props.app.manifest.runtime.sidecar : null;

  const save = async (request: Promise<{ readonly ok: boolean }>) => {
    setBusy(true);
    setFailed(false);
    try {
      const result = await request;
      setFailed(!result.ok);
    } catch {
      setFailed(true);
    }
    setBusy(false);
  };

  const toggle = (key: typeof PERMISSION_ROWS[number]) => {
    // A mixed legacy grant can be revoked without first granting the other caller.
    const enable = !localAgent && !bots;
    const patch = key === "owner"
      ? { localAgent: enable, bots: enable }
      : key === "externalAcp"
        ? { externalAcp: !app.permissions.externalAcp }
        : { network: !app.permissions.network };
    return save(goatAppsStore.updatePermissions(app.manifest.id, patch));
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

      {failed ? (
        <div className="goat-app-inline-error" role="alert">
          {t("goatApps.bridge.failed")}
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
            <button type="button" className="goat-app-btn-primary" data-approve-sidecar-consent=""
              disabled={busy || !app.bundleId}
              onClick={() => void save(goatAppsStore.approveSidecarConsent(app.manifest.id, app.bundleId))}>
              {t("goatApps.permissions.approveSidecarAction")}
            </button>
          </div>
        </div>
      ) : null}

      <div className="goat-app-perm-list" role="group" aria-label={t("goatApps.permissions.title")}>
        {PERMISSION_ROWS.map((key) => {
          const owner = key === "owner";
          const checked = owner ? localAgent && bots : key === "externalAcp" ? app.permissions.externalAcp : app.permissions.network;
          const keys = owner ? OWNER_KEYS : [key];
          const pending = keys.filter((grant) => notGranted.some((item) => matchesPermissionKey(item, grant)));
          const label = owner ? t("goatApps.bridge.owner") :
            key === "externalAcp" ? t("goatApps.bridge.external") : t("goatApps.permissions.network.label");
          const description = owner ? t("goatApps.bridge.ownerHint") :
            key === "externalAcp" ? t("goatApps.bridge.externalHint") : t("goatApps.permissions.network.description");
          return (
            <div key={key} className="goat-app-perm-row" data-permission-row={key}>
              <div className="goat-app-perm-copy">
                <div className="goat-app-perm-label-row">
                  <span className="goat-app-perm-label">{label}</span>
                  {checked ? <span className="goat-app-deviation-dot" aria-hidden="true" /> : null}
                  {pending.map((grant) => (
                    <span key={grant} className="goat-app-signal-tag goat-app-signal-warn" data-permission-pending={grant}>
                      {t("goatApps.permissions.needsApproval")}
                    </span>
                  ))}
                </div>
                <span className="goat-app-perm-desc">{description}</span>
                {owner && mixed ? <>
                  <div className="goat-app-perm-label-row">
                    {OWNER_KEYS.map((grant) => (
                      <span key={grant} className="goat-app-signal-tag" role="checkbox" aria-readonly="true"
                        aria-checked={app.permissions[grant]} data-permission-toggle={grant}>
                        {t(`goatApps.permissions.${grant}.label`)} · {app.permissions[grant] ? t("goatApps.bridge.on") : t("goatApps.bridge.off")}
                      </span>
                    ))}
                  </div>
                  <span className="goat-app-perm-desc">{t("goatApps.bridge.mixed")}</span>
                </> : null}
              </div>
              <button type="button" role={owner && mixed ? "checkbox" : "switch"}
                aria-checked={owner && mixed ? "mixed" : checked} aria-label={label} disabled={busy}
                data-permission-toggle={key}
                className={checked ? "goat-app-switch goat-app-switch-on" : "goat-app-switch"}
                onClick={() => void toggle(key)}>
                <span className="goat-app-switch-thumb" />
              </button>
            </div>
          );
        })}
      </div>
      <BridgeSettings key={app.manifest.id} app={app} busy={busy} save={save} />
    </section>
  );
}
