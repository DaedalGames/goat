// Opaque Recessed Precision GitHub Import Modal (INV-03 pinned 40-char SHA, INV-06 opaque overlay).
// Fetches the real manifest (slots, permissions, MCP tools, Level 2 sidecar, bundleId) via
// POST /api/apps/rpc/preview_github — never guesses manifest fields client-side.
import { useRef, useState, type KeyboardEvent } from "react";
import "../i18n/groups/goatApps.ts";
import { useWebT } from "../i18n/index.ts";
import { useStableCallback } from "../lib/useLatest.ts";
import { isImeComposingEvent } from "../ui-state/ime.ts";
import { previewGitHubApp } from "./appsApi.ts";
import { goatAppsStore } from "./GoatAppsStore.ts";
import { CloseGlyph, GitBranchIcon, ShieldCheckIcon } from "./GoatAppsIcons.tsx";
import { isLevel2Runtime, isValidCommitSha, type GitHubImportPreview } from "./types.ts";

export function GitHubImportModal(props: {
  readonly initialRepoUrl?: string | undefined;
  readonly initialCommitSha?: string | undefined;
  readonly onClose: () => void;
  readonly onInstalled?: ((appId: string) => void) | undefined;
}) {
  const t = useWebT();
  const [repoUrl, setRepoUrl] = useState(props.initialRepoUrl ?? "https://github.com/goat-si/goat-canvas");
  const [commitSha, setCommitSha] = useState(props.initialCommitSha ?? "");
  const [preview, setPreview] = useState<GitHubImportPreview | null>(null);
  const [previewing, setPreviewing] = useState(false);
  const [sidecarConsent, setSidecarConsent] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [installing, setInstalling] = useState(false);
  const previewAbortRef = useRef<AbortController | null>(null);
  const previewSeqRef = useRef(0);

  const shaValid = isValidCommitSha(commitSha);

  const fetchPreview = useStableCallback(async (targetUrl: string, targetSha: string): Promise<GitHubImportPreview | null> => {
    previewAbortRef.current?.abort();
    const controller = new AbortController();
    previewAbortRef.current = controller;
    const seq = ++previewSeqRef.current;

    setPreviewing(true);
    setError(null);
    setSidecarConsent(false);

    const res = await previewGitHubApp(
      { repoUrl: targetUrl, commitSha: targetSha },
      { signal: controller.signal },
    );
    if (previewSeqRef.current !== seq) return null;
    setPreviewing(false);
    if (!res.ok) {
      if (res.code !== "aborted") {
        setPreview(null);
        setError(res.message);
      }
      return null;
    }
    setPreview(res.value);
    return res.value;
  });

  // React 19 ref cleanup: auto-preview when opened with seeded URL + 40-char SHA, and abort in-flight preview on unmount.
  const attachModalLifecycle = useStableCallback((node: HTMLDivElement | null) => {
    if (!node) return;
    if (props.initialRepoUrl && props.initialCommitSha && isValidCommitSha(props.initialCommitSha)) {
      void fetchPreview(props.initialRepoUrl, props.initialCommitSha);
    }
    return () => {
      previewAbortRef.current?.abort();
      previewAbortRef.current = null;
    };
  });

  const handleInstall = async () => {
    if (!preview) {
      setError(t("goatApps.import.previewRequired"));
      return;
    }
    if (preview.manifest.level === 2 && !sidecarConsent) {
      setError(t("goatApps.import.sidecarConsentRequired"));
      return;
    }
    setInstalling(true);
    setError(null);
    const res = await goatAppsStore.install({
      repoUrl: preview.repoUrl,
      commitSha: preview.commitSha,
      acceptSidecarConsent: preview.manifest.level === 2 ? sidecarConsent : false,
      ...(preview.bundleId ? { bundleId: preview.bundleId } : {}),
    });
    setInstalling(false);
    if (!res.ok) {
      setError(res.message);
      return;
    }
    props.onInstalled?.(res.value.manifest.id);
    props.onClose();
  };

  const onInputKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (isImeComposingEvent(event)) return;
    if (event.key === "Escape") {
      event.preventDefault();
      props.onClose();
      return;
    }
    if (event.key === "Enter") {
      event.preventDefault();
      void fetchPreview(repoUrl, commitSha);
    }
  };

  const isLevel2 = preview?.manifest.level === 2;
  const sidecarSpec = preview && isLevel2Runtime(preview.manifest.runtime) ? preview.manifest.runtime.sidecar : null;
  const requestedPerms = preview
    ? [
        preview.manifest.permissions.storage ? "storage" : null,
        preview.manifest.permissions.composerChip ? "composerChip" : null,
        preview.manifest.permissions.localAgent ? "localAgent" : null,
        preview.manifest.permissions.bots ? "bots" : null,
        preview.manifest.permissions.externalAcp ? "externalAcp" : null,
        preview.manifest.permissions.network ? "network" : "network:off",
      ].filter((item): item is string => item !== null)
    : [];

  return (
    <div className="goat-app-modal-backdrop" role="presentation" onClick={props.onClose}>
      <div
        ref={attachModalLifecycle}
        className="goat-app-modal"
        role="dialog"
        aria-modal="true"
        aria-label={t("goatApps.import.title")}
        data-github-import-modal=""
        onClick={(e) => e.stopPropagation()}
      >
        <header className="goat-app-modal-head">
          <div className="goat-app-panel-title-row">
            <GitBranchIcon size={15} />
            <h2 className="goat-app-modal-title">{t("goatApps.import.title")}</h2>
          </div>
          <button type="button" className="goat-app-icon-btn" aria-label={t("goatApps.actions.close")} onClick={props.onClose}>
            <CloseGlyph size={14} />
          </button>
        </header>

        <p className="goat-app-panel-subtitle">{t("goatApps.import.subtitle")}</p>

        <div className="goat-app-field">
          <label className="goat-app-label" htmlFor="goat-app-github-url">
            {t("goatApps.import.urlLabel")}
          </label>
          <input
            id="goat-app-github-url"
            data-import-url=""
            className="goat-app-input"
            type="url"
            value={repoUrl}
            onChange={(e) => {
              setRepoUrl(e.target.value);
              setPreview(null);
              setSidecarConsent(false);
            }}
            onKeyDown={onInputKeyDown}
            placeholder={t("goatApps.import.urlPlaceholder")}
          />
        </div>

        <div className="goat-app-field">
          <div className="goat-app-label-row">
            <label className="goat-app-label" htmlFor="goat-app-commit-sha">
              {t("goatApps.import.shaLabel")}
            </label>
            <span className={shaValid ? "goat-app-sha-ok" : "goat-app-meta-quiet"} data-sha-status={shaValid ? "valid" : "pending"}>
              {shaValid ? t("goatApps.import.shaPinned") : t("goatApps.import.shaHint")}
            </span>
          </div>
          <div className="goat-app-sha-row">
            <input
              id="goat-app-commit-sha"
              data-import-sha=""
              className="goat-app-input goat-app-mono"
              type="text"
              maxLength={40}
              value={commitSha}
              onChange={(e) => {
                setCommitSha(e.target.value);
                setPreview(null);
                setSidecarConsent(false);
              }}
              onKeyDown={onInputKeyDown}
              placeholder="a1b2c3d4e5f60718293a4b5c6d7e8f9012345678"
            />
            <button
              type="button"
              className="goat-app-btn-secondary"
              data-preview-import=""
              disabled={previewing}
              onClick={() => void fetchPreview(repoUrl, commitSha)}
            >
              {previewing ? t("goatApps.import.previewing") : t("goatApps.import.preview")}
            </button>
          </div>
        </div>

        {error ? (
          <div className="goat-app-inline-error" role="alert" data-import-error="">
            {error}
          </div>
        ) : null}

        {preview ? (
          <div className="goat-app-preview-box" data-import-preview="">
            <div className="goat-app-preview-head">
              <div>
                <div className="goat-app-preview-name">{preview.manifest.name}</div>
                <div className="goat-app-meta-quiet goat-app-mono">
                  {preview.manifest.id} · {preview.commitSha.slice(0, 12)}
                </div>
              </div>
              <span className="goat-app-meta-quiet">
                {preview.manifest.level === 2 ? t("goatApps.level2Short") : t("goatApps.level1Short")}
              </span>
            </div>
            <p className="goat-app-preview-desc">{preview.manifest.description}</p>
            {preview.manifest.remixOf ? (
              <p className="goat-app-meta-quiet goat-app-mono" data-remix-of="">
                {t("goatApps.remix.basedOn", {
                  repo: preview.manifest.remixOf.repo,
                  sha: preview.manifest.remixOf.commitSha.slice(0, 7),
                })}
              </p>
            ) : null}
            <dl className="goat-app-summary-grid">
              <div>
                <dt>{t("goatApps.import.slots")}</dt>
                <dd data-preview-slots="">{preview.manifest.ui.slots.join(", ")}</dd>
              </div>
              <div>
                <dt>{t("goatApps.import.namespace")}</dt>
                <dd className="goat-app-mono">{preview.manifest.mcp.namespace}</dd>
              </div>
              <div>
                <dt>{t("goatApps.import.capabilities")}</dt>
                <dd data-preview-permissions="">{requestedPerms.join(" · ")}</dd>
              </div>
              <div>
                <dt>{t("goatApps.import.tools")}</dt>
                <dd className="goat-app-mono" data-preview-tools="">
                  {preview.manifest.mcp.tools.length > 0
                    ? preview.manifest.mcp.tools.map((tool) => tool.name).join(", ")
                    : t("goatApps.import.noTools")}
                </dd>
              </div>
              {preview.bundleId ? (
                <div>
                  <dt>{t("goatApps.import.bundleId")}</dt>
                  <dd className="goat-app-mono" data-preview-bundle-id="">
                    {preview.bundleId}
                  </dd>
                </div>
              ) : null}
            </dl>

            {isLevel2 && sidecarSpec ? (
              <div className="goat-app-sidecar-consent" data-sidecar-consent-card="" role="region" aria-label={t("goatApps.import.sidecarTitle")}>
                <div className="goat-app-panel-title-row">
                  <ShieldCheckIcon size={15} />
                  <strong>{t("goatApps.import.sidecarTitle")}</strong>
                </div>
                <p className="goat-app-sidecar-copy">{t("goatApps.import.sidecarBody")}</p>
                <code className="goat-app-code-line">
                  {t("goatApps.import.sidecarCommand", {
                    command: `${sidecarSpec.command} ${sidecarSpec.args.join(" ")}`.trim(),
                    idleSecs: sidecarSpec.idleTimeoutSecs,
                  })}
                </code>
                <label className="goat-app-checkbox-row">
                  <input
                    type="checkbox"
                    data-sidecar-consent-checkbox=""
                    checked={sidecarConsent}
                    onChange={(e) => setSidecarConsent(e.target.checked)}
                  />
                  <span>{t("goatApps.import.sidecarConfirm")}</span>
                </label>
              </div>
            ) : null}
          </div>
        ) : null}

        <footer className="goat-app-modal-foot">
          <button type="button" className="goat-app-btn-secondary" onClick={props.onClose}>
            {t("goatApps.actions.cancel")}
          </button>
          <button
            type="button"
            className="goat-app-btn-primary"
            data-confirm-import=""
            disabled={installing || previewing || !preview || !shaValid || (isLevel2 && !sidecarConsent)}
            onClick={() => void handleInstall()}
          >
            {installing ? t("goatApps.import.installing") : t("goatApps.import.install")}
          </button>
        </footer>
      </div>
    </div>
  );
}
