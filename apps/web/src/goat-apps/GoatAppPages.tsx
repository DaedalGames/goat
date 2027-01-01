// Draws the running pages of apps in one fixed place of the window, over the panel or the full tab that shows them, as
// Goat2BrowserHost.tsx does with browser tabs. They are not inside that panel, because it goes when the person looks elsewhere.
import { useRef, useState, type CSSProperties } from "react";
import { useShallow } from "zustand/react/shallow";
import { ARTIFACT_IFRAME_PERMISSIONS_POLICY, scheduleDoubleRafReveal } from "@goat2/client";
import type { ArtifactRender } from "@goat2/contracts-rs";
import "../i18n/groups/goatApps.ts";
import { artifactRenderShell } from "../artifacts/api.ts";
import {
  ARTIFACT_SHELL_PATH,
  attachHostedDocument,
  HOSTED_DOCUMENT_LOADS,
  readHostedRender,
  resolveRenderUrl,
} from "../artifacts/ArtifactFrame.tsx";
import { acquireBrowserSurfaceActivity, useBrowserSurfaceStore, type BrowserSurfaceRect } from "../browser/browserSurfaceStore.ts";
import { resolveHostedBrowserWebviewWrapperStyle } from "../browser/hostedBrowserWebviewStyle.ts";
import { composerDraftKeyForThread } from "../composer/composerDraftStore.ts";
import { useOptionalHostClient } from "../host/HostProvider.tsx";
import { hostedHttp, isHostedWeb } from "../hosted/hostedHttp.ts";
import { useWebT } from "../i18n/index.ts";
import { useStableCallback } from "../lib/useLatest.ts";
import { parseScopedThreadKey } from "../scopedThreadKey.ts";
import { GOAT2_NEW_THREAD_DRAFT_ID } from "../newThreadDraft.ts";
import { attachGoatAppBridge } from "./appBridge.ts";
import { appPageOpened, APPS_PAGE, noteAppPageCall, noteAppPageDead, noteUnsavedInput, pageKey, reloadAppPage, startAppPages, useAppPages, type AppPage } from "./appPages.ts";
import { closeGoatAppRender, getGoatApp, openGoatAppRender, resolveAppsHttpTransport, submitAppToolResult } from "./appsApi.ts";
import { attachAppComposerChip } from "./composerAppChips.ts";
import { goatAppsStore } from "./GoatAppsStore.ts";
import { keepTypingFocus } from "./keepTypingFocus.ts";
import { attachSidebarDocument } from "./sidebarFrame.ts";
import { sidebarDeclaration } from "./sidebarItems.ts";
import type { AppOpenRender } from "./types.ts";
import "./appPages.css";

/** The size of a page that was never on screen, as a browser tab of an agent has it. */
const UNSEEN = { width: 1280, height: 800 };

export function GoatAppPages() {
  const client = useOptionalHostClient();
  const pages = useAppPages((state) => state.pages);
  const attach = useStableCallback((node: HTMLDivElement | null) => {
    if (!node) return undefined;
    const stops = [startAppPages(client), keepTypingFocus(node)];
    return () => { for (const stop of stops) stop(); };
  });
  // Always in the same order: an iframe that moves in the document loads again.
  const inOrder = Object.values(pages).toSorted((a, b) => (a.id < b.id ? -1 : 1));
  return (
    <div ref={attach} data-goat-app-pages="" style={{ display: "contents" }}>
      {inOrder.map((page) => <HostedAppPage key={page.id} page={page} />)}
    </div>
  );
}

function HostedAppPage({ page }: { readonly page: AppPage }) {
  const { id } = page;
  const { rect, visible, zIndex } = useBrowserSurfaceStore(useShallow((state) => {
    const shown = state.byTabId[id];
    return { rect: shown?.rect ?? null, visible: shown?.visible ?? false, zIndex: shown?.zIndex ?? 30 };
  }));
  // A page that loads or answers a call has to be drawn, or its frames and timers stand still.
  const isBusy = useBrowserSurfaceStore((state) => (state.activityByTabId[id] ?? 0) > 0);
  const isLeft = useAppPages((state) => state.left[id] === true);
  const active = visible && rect !== null;
  const hiddenSize: Pick<BrowserSurfaceRect, "width" | "height"> = rect ?? UNSEEN;
  const style: CSSProperties = {
    ...resolveHostedBrowserWebviewWrapperStyle({ active, renderingActive: isBusy, rect, hiddenSize, zIndex }),
    ...(isLeft && !active && !isBusy && { display: "none" }),
  };
  return (
    <div className="goat-app-page" data-goat-app-page={id} data-goat-app-id={page.app.manifest.id} data-goat-app-place={page.place}
      data-goat-app-thread={page.threadId ?? undefined} data-goat-app-load={page.load} inert={!active} style={style}>
      <LoadedAppPage key={page.load} page={page} />
    </div>
  );
}

/** One loaded page. Loading it again makes a new one. */
function LoadedAppPage({ page }: { readonly page: AppPage }) {
  const { app } = page;
  const t = useWebT();
  const { shown, openError, openRender, resolvedRenderSrc, attachSession, attachFrame } = useAppRender(page);
  return (
    <div ref={attachSession} className="goat-app-page-body">
      {openError ? (
        <div className="goat-app-dock-empty" role="alert" data-goat-app-open-error="">
          <p className="goat-app-dock-empty-title">{app.manifest.name}</p>
          <p className="goat-app-dock-empty-body">{openError}</p>
          <div className="goat-app-dock-empty-actions">
            <button type="button" className="goat-app-btn-secondary" onClick={() => reloadAppPage(page.id)}>
              {t("goatApps.actions.reload")}
            </button>
          </div>
        </div>
      ) : openRender && resolvedRenderSrc ? (
        <iframe key={openRender.frameGeneration} ref={attachFrame}
          className="goat-app-iframe" data-goat-app-frame={app.manifest.id}
          data-frame-generation={openRender.frameGeneration} data-shown={shown ? "true" : "false"}
          title={app.manifest.name}
          sandbox={app.permissions.network ? "allow-scripts allow-forms" : "allow-scripts"}
          allow={ARTIFACT_IFRAME_PERMISSIONS_POLICY} referrerPolicy="no-referrer" src={resolvedRenderSrc}/>
      ) : null}
    </div>
  );
}

function useAppRender(page: AppPage) {
  const { id, app, place, threadId } = page;
  const t = useWebT();
  const appId = app.manifest.id;
  const thread = parseScopedThreadKey(place)?.threadId ?? null;
  // A chip of the full tab goes to the message on screen, and every other one to the message of the page's thread.
  const draftKey = place === APPS_PAGE ? null : composerDraftKeyForThread(thread === GOAT2_NEW_THREAD_DRAFT_ID ? null : thread);
  /** The page's number on the host, which changes when its session is renewed. */
  const generation = useRef<number | null>(null);
  /** Lets the page be drawn until it has loaded, also when nobody looks at it. */
  const loading = useRef<(() => void) | null>(null);
  const [shown, setShown] = useState(false);
  const [openRender, setOpenRender] = useState<AppOpenRender | null>(null);
  const [openError, setOpenError] = useState<string | null>(null);

  const transport = resolveAppsHttpTransport();
  const hosted = isHostedWeb() ? hostedHttp() : null;
  const inject = sidebarDeclaration(app) !== null;
  const resolvedRenderSrc =
    openRender === null
      ? null
      : hosted || inject
        ? ARTIFACT_SHELL_PATH
        : resolveRenderUrl(openRender.renderUrl, transport?.base ?? null);
  const open = (signal?: AbortSignal) =>
    openGoatAppRender(appId, artifactRenderShell(), { transport: resolveAppsHttpTransport(), signal, place: { slot: place === APPS_PAGE ? "tab" : "right_dock", threadId: goatAppsStore.getSnapshot().hostKnowsThreads ? threadId : null } });

  // React 19 ref cleanup with stable callback identity: runs once per session key (never re-runs on state updates).
  const attachSession = useStableCallback((container: HTMLDivElement | null) => {
    if (!container) return undefined;
    const controller = new AbortController();
    const loaded = acquireBrowserSurfaceActivity(id);
    loading.current = loaded;
    void open(controller.signal).then((res) => {
      if (controller.signal.aborted) return;
      if (!res.ok) {
        loaded();
        noteAppPageDead(id, page.load);
        setOpenError(res.message);
        return;
      }
      generation.current = res.value.frameGeneration;
      // This window may not have heard yet of the rights that the page was opened with. It has to know them to tell when
      // the page has to go.
      if (res.value.app) {
        appPageOpened(id, page.load, res.value.app);
      }
      setOpenRender(res.value);
    });
    const close = () => {
      if (generation.current !== null) void closeGoatAppRender(appId, generation.current, transport);
      generation.current = null;
    };
    // A window that loads again takes its pages with it, and the host would count them as open for a while.
    window.addEventListener("pagehide", close, { signal: controller.signal });
    return () => {
      controller.abort();
      loaded();
      close();
    };
  });

  // React 19 ref cleanup with stable callback identity: binds bridge v2 and the wait for events once per iframe key.
  const attachFrame = useStableCallback((iframe: HTMLIFrameElement | null) => {
    if (!iframe || !openRender) return undefined;
    const currentTransport = resolveAppsHttpTransport();
    const currentHosted = isHostedWeb() ? hostedHttp() : null;
    const targetLoads = currentHosted || inject ? HOSTED_DOCUMENT_LOADS : 1;
    const composerChipAllowed =
      (openRender.composerChip ?? openRender.capabilities.composerChip ?? app.permissions.composerChip) === true;
    const toolsAllowed = openRender.tools === true;
    const storageAllowed = (openRender.capabilities.storage ?? app.permissions.storage) === true;

    let cancelReveal: (() => void) | null = null;
    const detachBridge = attachGoatAppBridge(iframe, {
      appId,
      pageId: id,
      storageAllowed,
      composerChipAllowed,
      toolsAllowed,
      waitsTogether: goatAppsStore.getSnapshot().hostKnowsThreads,
      base: currentTransport?.base ?? null,
      bridgeHandle: openRender.bridgeHandle ?? "",
      frameGeneration: openRender.frameGeneration,
      renewSession: async () => {
        const owner = goatAppsStore.generation;
        const again = await open();
        if (!again.ok) {
          if (again.code === "network_error" || again.code === "host_unavailable") throw new Error(again.code);
          return null;
        }
        const transport = resolveAppsHttpTransport();
        const { bridgeHandle, frameGeneration, versionId, capabilities, app: opened } = again.value;
        // An older host is asked after the new session exists, so that a right that was taken away meanwhile counts.
        const asked = opened ? null : await getGoatApp(appId, transport);
        const installed = asked?.ok ? asked.value : opened;
        // Meanwhile the page can have gone, and the window can show the apps of another host.
        const isOpen = iframe.isConnected && owner === goatAppsStore.generation;
        if (isOpen && opened) goatAppsStore.show(opened);
        // The page on screen has to be the same app with the same rights. Any other opens as a new page.
        const same = installed && pageKey(installed) === pageKey(app) && versionId === openRender.versionId && JSON.stringify(capabilities) === JSON.stringify(openRender.capabilities);
        if (!isOpen || !same || !bridgeHandle) {
          void closeGoatAppRender(appId, frameGeneration, transport);
          if (isOpen) void goatAppsStore.refresh();
          return null;
        }
        generation.current = frameGeneration;
        return { bridgeHandle, frameGeneration };
      },
      fetcher: currentTransport?.fetcher,
      rpcTransport: currentTransport,
      documentLoads: targetLoads,
      onComposerChip: (chip) => {
        // The message on screen is not that of a full tab that nobody looks at.
        if (draftKey === null && !useBrowserSurfaceStore.getState().byTabId[id]?.visible) throw new Error("not_shown");
        attachAppComposerChip(chip, draftKey);
        goatAppsStore.noteSelectionChip(id, chip.label, chip.summary);
      },
      onUnsavedInput: (unsaved) => noteUnsavedInput(id, page.load, unsaved),
      onEnd: () => noteAppPageDead(id, page.load),
      onCall: () => {
        noteAppPageCall(id);
        return acquireBrowserSurfaceActivity(id);
      },
      onToolResultSubmit: (payload) => submitAppToolResult(payload, currentTransport),
    });

    const detachHostedDoc = inject && currentTransport
      ? attachSidebarDocument(iframe, app, place, currentTransport, openRender.renderUrl, () => setOpenError(t("goatApps.sidebar.paused")))
      : currentHosted
      ? attachHostedDocument(
          iframe,
          readHostedRender(currentHosted, openRender as unknown as ArtifactRender),
          (message) => setOpenError(message),
        )
      : null;

    let loads = 0;
    const onLoad = () => {
      loads += 1;
      if (loads === targetLoads) {
        loading.current?.();
        cancelReveal?.();
        cancelReveal = scheduleDoubleRafReveal(() => setShown(true));
      }
    };
    iframe.addEventListener("load", onLoad);
    return () => {
      cancelReveal?.();
      iframe.removeEventListener("load", onLoad);
      detachHostedDoc?.();
      detachBridge();
    };
  });

  return { shown, openError, openRender, resolvedRenderSrc, attachSession, attachFrame };
}
