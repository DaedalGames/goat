import { useState } from "react";
import { useOptionalCardsSelector, useOptionalHostClient } from "../host/HostProvider.tsx";
import { HOSTED_HTTP_ORIGIN } from "../hosted/hostedHttp.ts";
import { useWebT } from "../i18n/index.ts";
import { routineBotOptions } from "../settings/routines/botOptions.ts";
import { createHostSecretsStore } from "../settings/secrets/hostAdapter.ts";
import { goatAppsStore } from "./GoatAppsStore.ts";
import { resolveAppsHttpTransport } from "./appsApi.ts";
import type { BridgeChange, InstalledGoatApp, RemoteMcp } from "./types.ts";
import "./bridgeSettings.css";

type Settings = { app: InstalledGoatApp; submit: (change: BridgeChange) => void };

function secretRef(app: InstalledGoatApp, slot: string): string {
  const ref = app.secretBindings?.[slot];
  return typeof ref === "string" ? ref : "";
}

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
  const [auth, setAuth] = useState<RemoteMcp["auth"]>(remote?.auth ?? "bearer_secret");
  const [secretSlot, setSecretSlot] = useState(remote?.secretSlot ?? "");
  const slots = app.manifest.secrets?.filter((slot) => slot.target === "remote_mcp_bearer") ?? [];
  const [origins, setOrigins] = useState<string | null>(valid.includes(null) ? null : valid.join("\n"));
  const endpoint = url?.trim();
  const allowlist = origins?.split("\n").map((s) => s.trim()).filter(Boolean).map((s) => httpsUrl(s, true));
  const invalid = url === null || !allowlist || allowlist.includes(null) ||
    (endpoint && (!httpsUrl(endpoint) || !allowlist.includes(new URL(endpoint).origin)));
  const save = () => {
    if (invalid || !allowlist) return;
    submit({
      method: "set_bridge",
      ...(endpoint ? { remoteMcp: { url: endpoint, auth, ...(auth === "bearer_secret" && secretSlot ? { secretSlot } : {}) } } : {}),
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
      {t("goatApps.bridge.auth")}
      <select className="goat-app-input" data-bridge-auth="" value={auth} disabled={!endpoint}
        onChange={(e) => setAuth(e.currentTarget.value === "oauth2" ? "oauth2" : "bearer_secret")}>
        <option value="bearer_secret">{t("goatApps.bridge.bearer")}</option>
        <option value="oauth2">{t("goatApps.bridge.oauth")}</option>
      </select>
    </label>
    {auth === "bearer_secret" && (secretSlot || slots.length > 0) ? <label className="goat-app-field goat-app-label">
      {t("goatApps.bridge.vault")}
      <select className="goat-app-input" data-bridge-secret-slot="" value={secretSlot} disabled={!endpoint}
        onChange={(e) => setSecretSlot(e.currentTarget.value)}>
        <option value="">{t("goatApps.bridge.unbound")}</option>
        {secretSlot && !slots.some((s) => s.slot === secretSlot) ? <option disabled value={secretSlot}>{secretSlot}</option> : null}
        {slots.map((slot) => <option key={slot.slot} value={slot.slot}>{slot.label || slot.slot}</option>)}
      </select>
    </label> : null}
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

function Binding({ label, slot, target, hook, current, options, bind }: {
  label: string; slot?: string; target?: string; hook?: string; current: string;
  options: readonly { value: string; label: string }[]; bind: (value: string) => void;
}) {
  const t = useWebT();
  const [selected, setSelected] = useState(current);
  const missing = selected !== "" && !options.some((option) => option.value === selected);
  return <div className="goat-app-field">
    <span className="goat-app-label">{label} · {current ? t("goatApps.bridge.bound") : t("goatApps.bridge.unbound")}</span>
    {slot && target && <span className="goat-app-meta-quiet goat-app-mono">{slot} · {target}</span>}
    <div className="goat-app-sha-row">
      <select className="goat-app-input" aria-label={label} data-secret-slot={slot} data-webhook-target={hook}
        value={selected} onChange={(e) => setSelected(e.currentTarget.value)}>
        <option value="">{t("goatApps.bridge.unbound")}</option>
        {missing ? <option disabled value={selected}>{hook ? t("goatApps.bridge.inactive") : selected}</option> : null}
        {options.map(({ value, label }) => <option key={value} value={value}>{label}</option>)}
      </select>
      <button type="button" className="goat-app-btn-secondary" data-bind-secret={slot} data-bind-webhook={hook}
        disabled={missing || selected === current} onClick={() => bind(selected)}>{t("goatApps.bridge.save")}</button>
    </div>
  </div>;
}

function VaultSettings({ app, submit }: Settings) {
  const t = useWebT();
  const client = useOptionalHostClient();
  const [refs, setRefs] = useState<readonly string[] | "loading" | "unavailable" | null>(null);
  const load = async () => {
    setRefs("loading");
    try {
      const result = await createHostSecretsStore(client).listSecrets();
      setRefs(result.ok ? result.secrets.map((entry) => entry.id) : "unavailable");
    } catch {
      setRefs("unavailable");
    }
  };
  const options = typeof refs === "object" && refs ? refs.map((value) => ({ value, label: value })) : [];
  return <>
    <div className="goat-app-label-row">
      <strong className="goat-app-perm-label">{t("goatApps.bridge.vault")}</strong>
      <button type="button" className="goat-app-btn-secondary" data-vault-load="" aria-busy={refs === "loading"}
        disabled={refs === "loading"} onClick={() => void load()}>{t("goatApps.bridge.load")}</button>
    </div>
    {refs === "unavailable" ? <span role="alert">{t("goatApps.bridge.unavailable")}</span> : null}
    {refs?.length === 0 ? <span role="status">{t("goatApps.bridge.empty")}</span> : null}
    {app.manifest.secrets?.map(({ slot, label, target }) => {
      const current = secretRef(app, slot);
      return <Binding key={JSON.stringify([slot, current])} label={label || slot} slot={slot} target={target} current={current} options={options}
        bind={(value) => submit({ method: "bind_secret", slot, vaultKeyRef: value || null })} />;
    })}
  </>;
}

function WebhookSettings({ app, submit }: Settings) {
  const t = useWebT();
  const client = useOptionalHostClient();
  const [copy, setCopy] = useState<{ id: string; ok: boolean } | null>(null);
  const live = useOptionalCardsSelector(client, (s) => s.connection === "open" ? { bots: s.state.bots, cards: s.state.cards } : null, null);
  const options = live ? [
    ...routineBotOptions(live.bots).map(({ botId, name }) => ({ value: `bot:${botId}`, label: t("goatApps.bridge.bot", { name: name ?? botId }) })),
    ...Object.values(live.cards).filter((c) => !c.machine && !c.archivedAt && c.kind !== "bot")
      .map((c) => ({ value: `thread:${c.id}`, label: t("goatApps.bridge.thread", { name: c.title || c.id }) })),
  ] : [];
  const endpointUrl = (id: string) => {
    const base = resolveAppsHttpTransport()?.base;
    const path = `/api/apps/webhooks/${encodeURIComponent(app.manifest.id)}/${encodeURIComponent(id)}`;
    return base && base !== HOSTED_HTTP_ORIGIN ? new URL(base).origin + path : path;
  };
  const copyUrl = async (id: string) => {
    try {
      await navigator.clipboard.writeText(endpointUrl(id));
      setCopy({ id, ok: true });
    } catch {
      setCopy({ id, ok: false });
    }
  };
  return app.manifest.webhooks?.map(({ id, label, secretSlot }) => {
    const bound = app.webhookBindings?.[id];
    const current = !bound ? "" : "botId" in bound ? `bot:${bound.botId}` : `thread:${bound.threadId}`;
    const ref = secretRef(app, secretSlot);
    return <div key={id} className="goat-app-field">
      <div className="goat-app-label-row">
        <strong className="goat-app-perm-label">{label || id}</strong>
        <button type="button" className="goat-app-btn-secondary" data-copy-webhook={id} onClick={() => void copyUrl(id)}>
          {copy?.id === id && copy.ok ? t("goatApps.bridge.copied") : t("goatApps.bridge.copy")}
        </button>
      </div>
      <code className="goat-app-code-line">{endpointUrl(id)}</code>
      {copy?.id === id && !copy.ok ? <span role="alert">{t("goatApps.bridge.copyFailed")}</span> : null}
      <span className="goat-app-perm-desc" data-hmac-slot={secretSlot}>
        {t("goatApps.bridge.hmac", { slot: secretSlot })} · {ref ? t("goatApps.bridge.bound") : t("goatApps.bridge.unbound")} {ref}
      </span>
      <Binding key={current} label={t("goatApps.bridge.target")} hook={id} current={current} options={options}
        bind={(value) => submit({ method: "bind_webhook", hookId: id,
          target: !value ? null : value.startsWith("bot:") ? { botId: value.slice(4) } : { threadId: value.slice(7) } })} />
    </div>;
  });
}

export function BridgeSettings({ app, busy, save }: {
  app: InstalledGoatApp; busy: boolean; save: (request: Promise<{ ok: boolean }>) => Promise<void>;
}) {
  const submit = (change: BridgeChange) => void save(goatAppsStore.configure(app.manifest.id, change));
  const { runtime, network, secrets, webhooks } = app.manifest;
  if (!runtime.remoteMcp && !network && !secrets?.length && !webhooks?.length) return null;
  return <fieldset disabled={busy} className="goat-app-bridge goat-app-panel goat-app-perm-desc" data-bridge-settings="">
    <NetworkSettings key={JSON.stringify([runtime.remoteMcp, network])} app={app} submit={submit} />
    {secrets?.length ? <VaultSettings app={app} submit={submit} /> : null}
    {webhooks?.length ? <WebhookSettings app={app} submit={submit} /> : null}
  </fieldset>;
}
