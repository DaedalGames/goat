// Pure HTTP RPC client for GOAT Apps matching the finalized Track A-Core wire contract:
// POST /api/apps/rpc/{list|get|preview_github|install_github|update_sha|uninstall|set_permissions|remix_local|publish_prepare|open|close|tool_result}
// Headers: Authorization: Bearer <UI token>, Content-Type: application/json
// Zero fake localStorage fallbacks: real host errors are always surfaced cleanly.
// Tests inject a transport via `setAppsHttpTransportForTest` or the optional `transport` argument.
import type { ArtifactRenderShell } from "@goat2/contracts-rs";
import { authHeaders } from "../host/authHeaders.ts";
import { hostAuthToken, hostHttpBase } from "../host/hostHttpBase.ts";
import { hostedHttp, isHostedWeb } from "../hosted/hostedHttp.ts";
import {
  isValidCommitSha,
  type AppOpenRender,
  type AppToolResultPayload,
  type GitHubImportPreview,
  type GoatAppManifest,
  type GoatAppPermissions,
  type InstalledGoatApp,
  type LocalRemixResult,
  type PublishPrepareResult,
} from "./types.ts";

export interface AppsHttpTransport {
  readonly base: string;
  readonly token: string | null;
  readonly fetcher: typeof fetch;
}

export type AppsApiResult<T> =
  | { readonly ok: true; readonly value: T }
  | { readonly ok: false; readonly code: string; readonly message: string };

let testTransportOverride: AppsHttpTransport | null = null;

/** Test seam: injects a mock HTTP transport for unit/browser tests; null restores live host HTTP. */
export function setAppsHttpTransportForTest(transport: AppsHttpTransport | null): void {
  testTransportOverride = transport;
}

export function resolveAppsHttpTransport(override?: AppsHttpTransport | null): AppsHttpTransport | null {
  if (override) return override;
  if (testTransportOverride) return testTransportOverride;
  if (isHostedWeb()) {
    const hosted = hostedHttp();
    if (!hosted) return null;
    return { base: hosted.base, token: null, fetcher: hosted.fetch };
  }
  const base = hostHttpBase();
  if (!base) return null;
  return {
    base,
    token: hostAuthToken(),
    fetcher: fetch.bind(globalThis),
  };
}

type AppsRpcMethod =
  | "list"
  | "get"
  | "preview_github"
  | "install_github"
  | "update_sha"
  | "uninstall"
  | "set_permissions"
  | "remix_local"
  | "publish_prepare"
  | "open"
  | "close"
  | "tool_result";

async function callAppsRpc<T>(
  method: AppsRpcMethod,
  body: Record<string, unknown>,
  pick: (json: Record<string, unknown>) => T | undefined,
  options?: { readonly transport?: AppsHttpTransport | null | undefined; readonly signal?: AbortSignal | undefined },
): Promise<AppsApiResult<T>> {
  const transport = resolveAppsHttpTransport(options?.transport);
  if (!transport) {
    return {
      ok: false,
      code: "host_unavailable",
      message: "GOAT host HTTP endpoint is unavailable.",
    };
  }
  try {
    const response = await transport.fetcher(`${transport.base}/api/apps/rpc/${method}`, {
      method: "POST",
      headers: authHeaders(transport.token ?? "", true),
      body: JSON.stringify(body),
      credentials: "omit",
      cache: "no-store",
      ...(options?.signal ? { signal: options.signal } : {}),
    });
    const json = (await response.json().catch(() => null)) as Record<string, unknown> | null;
    if (!response.ok) {
      const code = typeof json?.code === "string" && json.code.length > 0 ? json.code : `http_${response.status}`;
      const message =
        typeof json?.message === "string" && json.message.length > 0
          ? json.message
          : `Host refused apps/${method} (${response.status}).`;
      return { ok: false, code, message };
    }
    const payload = json ?? {};
    const value = pick(payload);
    if (value === undefined) {
      return {
        ok: false,
        code: "invalid_response",
        message: `Unexpected host response for apps/${method}.`,
      };
    }
    return { ok: true, value };
  } catch (err) {
    if (err instanceof Error && err.name === "AbortError") {
      return { ok: false, code: "aborted", message: "Request aborted." };
    }
    return {
      ok: false,
      code: "network_error",
      message: err instanceof Error ? err.message : "Failed to reach GOAT host.",
    };
  }
}

function extractRepoSlug(repoUrl: string): { readonly owner: string; readonly repo: string } | null {
  const trimmed = repoUrl.trim().replace(/\.git$/i, "").replace(/\/+$/, "");
  const match = /^https:\/\/github\.com\/([A-Za-z0-9_.-]+)\/([A-Za-z0-9_.-]+)$/i.exec(trimmed);
  if (!match || !match[1] || !match[2]) return null;
  return { owner: match[1], repo: match[2] };
}

function validateGitHubCoordinates(
  repoUrl: string,
  commitSha: string,
): AppsApiResult<{ readonly repoUrl: string; readonly commitSha: string }> {
  const parsed = extractRepoSlug(repoUrl);
  if (!parsed) {
    return {
      ok: false,
      code: "invalid_github_url",
      message: "Enter a valid https://github.com/<owner>/<repo> URL.",
    };
  }
  const normalizedSha = commitSha.trim().toLowerCase();
  if (!isValidCommitSha(normalizedSha)) {
    return {
      ok: false,
      code: "invalid_commit_sha",
      message: "Pin an exact 40-character hexadecimal Git commit SHA (INV-03).",
    };
  }
  return {
    ok: true,
    value: {
      repoUrl: `https://github.com/${parsed.owner}/${parsed.repo}`,
      commitSha: normalizedSha,
    },
  };
}

/**
 * POST /api/apps/rpc/preview_github — fetches the real manifest, slots, permissions, tools,
 * Level 2 sidecar spec, and bundleId from the host before installation (never guesses client-side).
 */
export async function previewGitHubApp(
  input: { readonly repoUrl: string; readonly commitSha: string },
  options?: { readonly transport?: AppsHttpTransport | null | undefined; readonly signal?: AbortSignal | undefined },
): Promise<AppsApiResult<GitHubImportPreview>> {
  const coords = validateGitHubCoordinates(input.repoUrl, input.commitSha);
  if (!coords.ok) return coords;
  return callAppsRpc(
    "preview_github",
    {
      repoUrl: coords.value.repoUrl,
      commitSha: coords.value.commitSha,
    },
    (json) => {
      const candidate =
        json.preview && typeof json.preview === "object"
          ? (json.preview as Record<string, unknown>)
          : json;
      const manifest = candidate.manifest;
      if (!manifest || typeof manifest !== "object") return undefined;
      const bundleId =
        typeof candidate.bundleId === "string" && candidate.bundleId.length > 0
          ? candidate.bundleId
          : typeof json.bundleId === "string" && json.bundleId.length > 0
            ? json.bundleId
            : undefined;
      const bundleBytes =
        typeof candidate.bundleBytes === "number"
          ? candidate.bundleBytes
          : typeof json.bundleBytes === "number"
            ? json.bundleBytes
            : undefined;
      const resolvedUrl =
        typeof candidate.repoUrl === "string" && candidate.repoUrl.length > 0
          ? candidate.repoUrl
          : coords.value.repoUrl;
      const resolvedSha =
        typeof candidate.commitSha === "string" && candidate.commitSha.length > 0
          ? candidate.commitSha
          : coords.value.commitSha;
      const shaVerified =
        typeof candidate.shaVerified === "boolean"
          ? candidate.shaVerified
          : typeof json.shaVerified === "boolean"
            ? json.shaVerified
            : true;
      return {
        repoUrl: resolvedUrl,
        commitSha: resolvedSha,
        manifest: manifest as GoatAppManifest,
        ...(bundleId !== undefined ? { bundleId } : {}),
        ...(bundleBytes !== undefined ? { bundleBytes } : {}),
        shaVerified,
      };
    },
    options,
  );
}

export async function listGoatApps(
  transport?: AppsHttpTransport | null,
): Promise<AppsApiResult<readonly InstalledGoatApp[]>> {
  return callAppsRpc(
    "list",
    {},
    (json) => (Array.isArray(json.apps) ? (json.apps as InstalledGoatApp[]) : undefined),
    { transport },
  );
}

export async function getGoatApp(
  appId: string,
  transport?: AppsHttpTransport | null,
): Promise<AppsApiResult<InstalledGoatApp>> {
  return callAppsRpc(
    "get",
    { appId },
    (json) => (json.app && typeof json.app === "object" ? (json.app as InstalledGoatApp) : undefined),
    { transport },
  );
}

export async function installGitHubApp(
  input: {
    readonly repoUrl: string;
    readonly commitSha: string;
  },
  transport?: AppsHttpTransport | null,
): Promise<AppsApiResult<InstalledGoatApp>> {
  const coords = validateGitHubCoordinates(input.repoUrl, input.commitSha);
  if (!coords.ok) return coords;
  return callAppsRpc(
    "install_github",
    {
      repoUrl: coords.value.repoUrl,
      commitSha: coords.value.commitSha,
    },
    (json) => (json.app && typeof json.app === "object" ? (json.app as InstalledGoatApp) : undefined),
    { transport },
  );
}

export async function updateAppSha(
  input: { readonly appId: string; readonly commitSha: string },
  transport?: AppsHttpTransport | null,
): Promise<AppsApiResult<InstalledGoatApp>> {
  const normalizedSha = input.commitSha.trim().toLowerCase();
  if (!isValidCommitSha(normalizedSha)) {
    return {
      ok: false,
      code: "invalid_commit_sha",
      message: "Pin an exact 40-character hexadecimal Git commit SHA (INV-03).",
    };
  }
  return callAppsRpc(
    "update_sha",
    { appId: input.appId, commitSha: normalizedSha },
    (json) => (json.app && typeof json.app === "object" ? (json.app as InstalledGoatApp) : undefined),
    { transport },
  );
}

export async function uninstallGoatApp(
  appId: string,
  transport?: AppsHttpTransport | null,
): Promise<AppsApiResult<{ readonly appId: string }>> {
  return callAppsRpc(
    "uninstall",
    { appId },
    () => ({ appId }),
    { transport },
  );
}

export interface SetAppPermissionsOptions {
  readonly permissions?: Partial<Pick<GoatAppPermissions, "localAgent" | "bots" | "externalAcp" | "network">> | undefined;
  readonly sidecarConsent?: boolean | undefined;
  readonly bundleId?: string | undefined;
}

export async function setAppPermissions(
  appId: string,
  update: SetAppPermissionsOptions,
  transport?: AppsHttpTransport | null,
): Promise<AppsApiResult<InstalledGoatApp>> {
  const body: Record<string, unknown> = { appId };
  if (update.permissions !== undefined) body.permissions = update.permissions;
  if (typeof update.sidecarConsent === "boolean") body.sidecarConsent = update.sidecarConsent;
  if (typeof update.bundleId === "string" && update.bundleId.length > 0) body.bundleId = update.bundleId;
  return callAppsRpc(
    "set_permissions",
    body,
    (json) => (json.app && typeof json.app === "object" ? (json.app as InstalledGoatApp) : undefined),
    { transport },
  );
}

export async function remixLocalApp(
  appId: string,
  action: "enable" | "reset" = "enable",
  transport?: AppsHttpTransport | null,
): Promise<AppsApiResult<{ readonly remix: LocalRemixResult; readonly app?: InstalledGoatApp | undefined }>> {
  return callAppsRpc(
    "remix_local",
    { appId, action },
    (json) => {
      if (!json.remix || typeof json.remix !== "object") return undefined;
      return {
        remix: json.remix as LocalRemixResult,
        ...(json.app && typeof json.app === "object" ? { app: json.app as InstalledGoatApp } : {}),
      };
    },
    { transport },
  );
}

export async function publishPrepareApp(
  input: {
    readonly appId: string;
    readonly visibility: "private" | "public";
    readonly repoName?: string | undefined;
    readonly confirmCodeOnly: boolean;
  },
  transport?: AppsHttpTransport | null,
): Promise<AppsApiResult<PublishPrepareResult>> {
  if (!input.confirmCodeOnly) {
    return {
      ok: false,
      code: "code_only_confirmation_required",
      message: "Confirm that only code and manifest files are published (zero user data, INV-02).",
    };
  }
  return callAppsRpc(
    "publish_prepare",
    {
      appId: input.appId,
      visibility: input.visibility,
      ...(input.repoName ? { repoName: input.repoName } : {}),
      confirmCodeOnly: true,
    },
    (json) =>
      json.publish && typeof json.publish === "object" ? (json.publish as PublishPrepareResult) : undefined,
    { transport },
  );
}

/** POST /api/apps/rpc/open — opens an app frame render handle + /api/artifacts/render URL + capabilities. */
export async function openGoatAppRender(
  appId: string,
  shell: ArtifactRenderShell,
  options?: { readonly transport?: AppsHttpTransport | null | undefined; readonly signal?: AbortSignal | undefined },
): Promise<AppsApiResult<AppOpenRender>> {
  return callAppsRpc(
    "open",
    { appId, shell },
    (json) => {
      const candidate = (json.render ?? json.artifactRender ?? json) as Record<string, unknown>;
      if (typeof candidate.renderUrl !== "string" || typeof candidate.frameGeneration !== "number") {
        return undefined;
      }
      const rawCaps =
        candidate.capabilities && typeof candidate.capabilities === "object"
          ? (candidate.capabilities as Record<string, unknown>)
          : {};
      const composerChip =
        typeof candidate.composerChip === "boolean"
          ? candidate.composerChip
          : typeof rawCaps.composerChip === "boolean"
            ? rawCaps.composerChip
            : false;
      const tools =
        typeof candidate.tools === "boolean"
          ? candidate.tools
          : typeof rawCaps.tools === "boolean"
            ? rawCaps.tools
            : false;
      return {
        renderUrl: candidate.renderUrl,
        expiresAt: typeof candidate.expiresAt === "number" ? candidate.expiresAt : 0,
        artifactId: typeof candidate.artifactId === "string" ? candidate.artifactId : appId,
        version: typeof candidate.version === "number" ? candidate.version : 1,
        versionId: typeof candidate.versionId === "string" ? candidate.versionId : "live",
        contentSha256: typeof candidate.contentSha256 === "string" ? candidate.contentSha256 : "",
        frameGeneration: candidate.frameGeneration,
        ...(typeof candidate.bridgeHandle === "string" ? { bridgeHandle: candidate.bridgeHandle } : {}),
        capabilities: {
          storage: rawCaps.storage === true,
          ...(rawCaps.ai === true ? { ai: true } : {}),
          composerChip,
          tools,
        },
        composerChip,
        tools,
      };
    },
    options,
  );
}

/** POST /api/apps/rpc/close — closes an opened app frame generation on unmount. */
export async function closeGoatAppRender(
  appId: string,
  frameGeneration: number,
  transport?: AppsHttpTransport | null,
): Promise<AppsApiResult<{ readonly appId: string }>> {
  return callAppsRpc(
    "close",
    { appId, frameGeneration },
    () => ({ appId }),
    { transport },
  );
}

/** POST /api/apps/rpc/tool_result — submits a Level 1 iframe `goat.tool.result` back to the host. */
export async function submitAppToolResult(
  payload: AppToolResultPayload,
  transport?: AppsHttpTransport | null,
): Promise<AppsApiResult<{ readonly callId: string }>> {
  return callAppsRpc(
    "tool_result",
    {
      callId: payload.callId,
      ok: payload.ok,
      ...(payload.value !== undefined ? { value: payload.value } : {}),
      ...(payload.code !== undefined ? { code: payload.code } : {}),
      ...(payload.message !== undefined ? { message: payload.message } : {}),
    },
    () => ({ callId: payload.callId }),
    { transport },
  );
}
