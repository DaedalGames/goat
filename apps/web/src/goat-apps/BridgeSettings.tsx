import { useState } from "react";
import { useWebT } from "../i18n/index.ts";
import { goatAppsStore } from "./GoatAppsStore.ts";
import { asksForSecrets, type BridgeChange, type InstalledGoatApp } from "./types.ts";
import "./bridgeSettings.css";

type Settings = { app: InstalledGoatApp; submit: (change: BridgeChange) => Promise<void> };

function httpsUrl(value: string, originOnly = false): string | null {
  // Check the raw authority and path before URL normalizes empty userinfo, dot segments and backslashes.
  if (typeof value !== "string" || /[\\*?#\s]/.test(value)) return null;
  const parts = /^https:\/\/([^/@%,]+)(\/.*)?$/i.exec(value);
  if (!parts || parts[1]?.endsWith(":") || (originOnly && parts[2] && parts[2] !== "/")) return null;
  try {
    const url = new URL(value);
    if (url.username || url.password || url.hostname.includes("*")) return null;
    return originOnly ? url.origin : value;
  } catch {
    return null;
  }
}

function NetworkSettings({ app, submit }: Settings) {
  const t = useWebT();
  const remote = app.manifest.runtime.remoteMcp;
  const stored = app.manifest.network?.allowlist ?? [];
  const valid = stored.map((origin) => httpsUrl(origin, true));
  const count = app.permissions.network && !valid.includes(null) ? new Set(valid).size : 0;
  const [url, setUrl] = useState<string | null>(remote ? httpsUrl(remote.url) : "");
  const [origins, setOrigins] = useState<string | null>(valid.includes(null) ? null : valid.join("\n"));
  const endpoint = url?.trim();
  const allowlist = origins?.split("\n").map((s) => s.trim()).filter(Boolean).map((s) => httpsUrl(s, true));
  const invalid = url === null || !allowlist || allowlist.includes(null) ||
    (endpoint && (!httpsUrl(endpoint) || !allowlist.includes(new URL(endpoint).origin)));
  const save = () => {
    if (invalid || !allowlist) return;
    void submit({
      method: "set_bridge",
      ...(endpoint ? { remoteMcp: { ...remote, url: endpoint, auth: remote?.auth ?? "bearer_secret" } } : {}),
      network: { allowlist: [...new Set(allowlist.filter((s) => s !== null))] },
    });
  };
  return <>
    <div className="goat-app-label-row">
      <span data-bridge-network={count ? "allowlist" : "blocked"} className="goat-app-signal-tag">
        {!count ? t("goatApps.bridge.blocked") : count === 1 ? t("goatApps.bridge.allowedOne") : t("goatApps.bridge.allowed", { count })}
      </span>
    </div>
    <label className="goat-app-field goat-app-label">
      {t("goatApps.bridge.remote")}
      <input type="url" data-bridge-url="" className="goat-app-input" autoComplete="off" spellCheck={false}
        value={url ?? ""} onChange={(e) => setUrl(e.currentTarget.value)} />
    </label>
    <label className="goat-app-field goat-app-label">
      {t("goatApps.bridge.origins")}
      <textarea className="goat-app-input" data-bridge-origins="" rows={2} spellCheck={false}
        value={origins ?? ""} onChange={(e) => setOrigins(e.currentTarget.value)} />
    </label>
    {invalid ? <span role="alert" className="goat-app-inline-error">{t("goatApps.bridge.invalid")}</span> : null}
    <button type="button" className="goat-app-btn-primary" data-bridge-save="" disabled={Boolean(invalid)} onClick={save}>
      {t("goatApps.bridge.save")}
    </button>
  </>;
}

export function BridgeSettings({ app, busy, save }: {
  app: InstalledGoatApp; busy: boolean; save: (request: () => Promise<{ ok: boolean }>, reloads: boolean) => Promise<void>;
}) {
  const t = useWebT();
  const submit = (change: BridgeChange) => save(() => goatAppsStore.configure(app.manifest.id, change), true);
  const { runtime, network } = app.manifest;
  const needsSecrets = asksForSecrets(app.manifest);
  if (!runtime.remoteMcp && !network && !needsSecrets) return null;
  return <fieldset disabled={busy} className="goat-app-bridge goat-app-panel goat-app-perm-desc" data-bridge-settings="">
    <NetworkSettings key={JSON.stringify([runtime.remoteMcp, network])} app={app} submit={submit} />
    {needsSecrets ? <p role="note" data-secrets-unsupported="">{t("goatApps.bridge.unsupported")}</p> : null}
  </fieldset>;
}
