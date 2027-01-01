// The pages of apps, each in a web contents of its own above GOAT's window. An agent's click there leaves the keyboard of
// the person where it is, which neither an iframe nor a <webview> does. Such a view covers what the window draws, so it
// shows only while the window keeps saying that its rectangle is free.
import { randomBytes } from "node:crypto";
import type { BrowserWindow, IpcMain, IpcMainEvent, Session, WebContents, WebContentsView, WebContentsViewConstructorOptions } from "electron";
import { APP_PAGE_CLOSE, APP_PAGE_EDGE, APP_PAGE_EVENT, APP_PAGE_HELLO, APP_PAGE_OPEN, APP_PAGE_PLACE, APP_PAGE_PORT, APP_PAGE_TAB_IN, APP_PAGE_TAB_ON } from "./channels.ts";
import type { PreviewManager } from "../preview/Manager.ts";
import { runtimeTabIdFor } from "../preview/automation/AutomationPortsContract.ts";
import { addressMask, appAddress } from "./appPageAddress.ts";
import { APP_TAB_PREFIX, type AppPageGuests } from "./appPageGuests.ts";
import type { AppPageEvent, AppPagePlace, AppPageRequest } from "./appPagesPreload.ts";

/** Memory only, and shared with no browser tab and not with GOAT's window. */
export const APP_PAGES_PARTITION = "goat2-app-pages";
/** How long a view stays without the window saying again that the rectangle is free. */
export const FREE_FOR_MS = 1_000;
/** The size of a page that was never on screen. */
const UNSEEN = { width: 1280, height: 800 };

interface Page {
  readonly request: AppPageRequest;
  readonly owner: WebContents;
  readonly view: WebContentsView;
  readonly shell: string;
  /** The id an agent of its thread reaches it by. */
  readonly tabId: string | null;
  shown: boolean;
  lease: ReturnType<typeof setTimeout> | undefined;
}

export interface AppPageViewsDeps {
  readonly session: Session;
  /** The address of GOAT's window. The host lets only its origin embed an app, and the app sends its port there. */
  readonly applicationUrl: string;
  readonly ipcMain: IpcMain;
  readonly preload: string;
  readonly makeView: (options: WebContentsViewConstructorOptions) => WebContentsView;
  readonly windowOf: (contents: WebContents) => BrowserWindow | null;
  readonly trustedInvoke: (event: { readonly sender: WebContents; readonly senderFrame: Electron.WebFrameMain | null }) => boolean;
  /** Makes what lets an agent work in the pages. */
  readonly manage: (guests: AppPageGuests) => Pick<PreviewManager, "setMainWindow" | "createTab" | "registerWebview" | "closeTab" | "setZoomFactor">;
  readonly log: (line: string) => void;
}

/** A page of an app on this computer's host, and nothing else. */
export function isAppPageUrl(value: string): boolean {
  try {
    const url = new URL(value);
    return url.protocol === "http:" && url.hostname === "127.0.0.1" && url.pathname.startsWith("/api/artifacts/render/") && url.username === "" && url.password === "";
  } catch {
    return false;
  }
}

/** Only whole pixels inside both rectangles, so that no edge of a page reaches beside its panel. */
export function clipToWindow(rect: AppPagePlace["rect"], zoom: number, size: { readonly width: number; readonly height: number }) {
  const left = Math.max(0, Math.ceil(rect.x * zoom)), top = Math.max(0, Math.ceil(rect.y * zoom));
  const right = Math.min(size.width, Math.floor((rect.x + rect.width) * zoom)), bottom = Math.min(size.height, Math.floor((rect.y + rect.height) * zoom));
  return right > left && bottom > top ? { x: left, y: top, width: right - left, height: bottom - top } : null;
}

const shellPage = ({ url, allowForms }: AppPageRequest) =>
  '<!doctype html><meta charset="utf-8"><style>html,body,iframe{margin:0;border:0;width:100%;height:100%;display:block}body{overflow:hidden}i{position:fixed;outline:0}</style><i id="start" tabindex="0"></i><iframe sandbox="allow-scripts' + (allowForms ? " allow-forms" : "") + '" referrerpolicy="no-referrer" src="' + url.replaceAll("&", "&amp;").replaceAll('"', "&quot;") + '"></iframe><i id="end" tabindex="0"></i>';

/** From where the focus is to the next place of that document, as the person's own Tab goes. */
function pressTab(contents: WebContents, backward: boolean) {
  for (const type of ["keyDown", "keyUp"] as const) contents.sendInputEvent({ type, keyCode: "Tab", modifiers: backward ? ["shift"] : [] });
}

export function createAppPageViews(deps: AppPageViewsDeps) {
  const { session, ipcMain } = deps;
  // Not URL.origin, which Node gives as "null" for a scheme of our own. This session serves nothing else there.
  const { protocol, host } = new URL(deps.applicationUrl);
  const shellOrigin = protocol + "//" + host;
  const pages = new Map<string, Page>();
  const byContents = new Map<number, Page>();
  const byTab = new Map<string, Page>();
  const agents = deps.manage({
    ownerOf: (contents) => byContents.get(contents.id)?.owner ?? null,
    shownAs: (tabId) => {
      const request = byTab.get(tabId)?.request;
      return request ? { url: appAddress(request.app), title: request.name } : null;
    },
    maskOf: (contents) => {
      const request = byContents.get(contents.id)?.request;
      return request ? addressMask([shellOrigin + "/app-page", new URL(request.url).origin + "/"], appAddress(request.app)) : null;
    },
  });
  const failed = (what: string) => (error: unknown) => deps.log("app page: " + what + " failed: " + String(error));
  const keyOf = (owner: WebContents, page: string) => owner.id + ":" + page;
  const tell = (page: Page, event: AppPageEvent) => {
    if (!page.owner.isDestroyed()) page.owner.send(APP_PAGE_EVENT, event);
  };

  session.setPermissionRequestHandler((_contents, _permission, callback) => callback(false));
  session.setPermissionCheckHandler(() => false);
  session.setDevicePermissionHandler(() => false);
  session.on("will-download", (event) => event.preventDefault());
  session.webRequest.onBeforeRequest((details, callback) => {
    const page = details.webContentsId === undefined ? undefined : byContents.get(details.webContentsId);
    const isOwn = (details.resourceType === "mainFrame" && details.url === page?.shell) || (details.resourceType === "subFrame" && details.url === page?.request.url);
    callback({ cancel: !isOwn });
  });
  session.protocol.handle(protocol.slice(0, -1), (request) => {
    const page = [...byContents.values()].find((each) => each.shell === request.url);
    if (!page) return new Response(null, { status: 404 });
    return new Response(shellPage(page.request), {
      headers: {
        "content-type": "text/html; charset=utf-8", "cache-control": "no-store", "x-content-type-options": "nosniff",
        "content-security-policy": "default-src 'none'; base-uri 'none'; form-action 'none'; style-src 'unsafe-inline'; frame-src " + new URL(page.request.url).origin,
      },
    });
  });

  const hide = (page: Page) => {
    clearTimeout(page.lease);
    page.lease = undefined;
    if (!page.shown) return;
    page.shown = false;
    page.view.setVisible(false);
  };
  /** What the page looked like, for the window to show in its place. It never touches the disk. */
  const sendPicture = async (page: Page) => {
    const taken = await page.view.webContents.capturePage(undefined, { stayHidden: true }).catch(() => null);
    if (!page.shown) tell(page, { page: page.request.page, type: "picture", picture: taken && !taken.isEmpty() ? taken.toDataURL() : null });
  };
  const end = (page: Page) => {
    hide(page);
    pages.delete(keyOf(page.owner, page.request.page));
    if (page.tabId !== null && byTab.get(page.tabId) === page) {
      byTab.delete(page.tabId);
      void agents.closeTab(page.tabId).catch(failed("letting go of a page"));
    }
    byContents.delete(page.view.webContents.id);
    const win = page.owner.isDestroyed() ? null : deps.windowOf(page.owner);
    win?.contentView.removeChildView(page.view);
    page.view.webContents.close();
  };

  const open = async (owner: WebContents, request: AppPageRequest): Promise<boolean> => {
    const win = deps.windowOf(owner);
    if (!win || !isAppPageUrl(request.url)) return false;
    const old = pages.get(keyOf(owner, request.page));
    if (old) end(old);
    const view = deps.makeView({ webPreferences: { session, preload: deps.preload, sandbox: true, contextIsolation: true, nodeIntegration: false, nodeIntegrationInSubFrames: false, webSecurity: true, webviewTag: false, navigateOnDragDrop: false, focusOnNavigation: false, backgroundThrottling: false, spellcheck: false } });
    const contents = view.webContents;
    const page: Page = { request, owner, view, shell: shellOrigin + "/app-page?" + randomBytes(16).toString("hex"), tabId: request.thread === null ? null : runtimeTabIdFor(request.thread, APP_TAB_PREFIX + request.app), shown: false, lease: undefined };
    pages.set(keyOf(owner, request.page), page);
    byContents.set(contents.id, page);
    contents.setWebRTCIPHandlingPolicy("disable_non_proxied_udp");
    contents.setWindowOpenHandler(() => ({ action: "deny" }));
    let hasApp = false;
    contents.on("will-frame-navigate", (event) => {
      if (!hasApp && !event.isMainFrame && event.url === request.url) hasApp = true;
      else event.preventDefault();
    });
    contents.on("will-redirect", (event) => event.preventDefault());
    contents.on("did-frame-finish-load", (_event, _isMainFrame, process, routing) => {
      // The app's own document, and none of the frames that the app makes for itself.
      const isApp = contents.mainFrame.frames.some((frame) => frame.processId === process && frame.routingId === routing);
      if (isApp) tell(page, { page: request.page, type: "load" });
    });
    contents.on("render-process-gone", () => tell(page, { page: request.page, type: "gone" }));
    view.setVisible(false);
    view.setBounds({ x: 0, y: 0, ...UNSEEN });
    win.contentView.addChildView(view);
    await contents.loadURL(page.shell).catch((error: unknown) => deps.log("app page did not load: " + String(error)));
    const isOpen = () => pages.get(keyOf(owner, request.page)) === page;
    const { tabId } = page;
    if (isOpen() && tabId !== null) {
      // Two windows can show one thread. Its agent works in the page that opened last.
      if (byTab.has(tabId)) await agents.closeTab(tabId).catch(failed("replacing a page"));
      byTab.set(tabId, page);
      agents.setMainWindow(win);
      await agents.createTab(tabId, { zoomFactor: owner.getZoomFactor() }).then(() => agents.registerWebview(tabId, contents.id)).catch(failed("opening a page for agents"));
    }
    return isOpen();
  };

  const place = (owner: WebContents, { page: id, rect, free }: AppPagePlace) => {
    const page = pages.get(keyOf(owner, id));
    const win = deps.windowOf(owner);
    if (!page || !win) return;
    const bounds = clipToWindow(rect, owner.getZoomFactor(), win.contentView.getBounds());
    if (!free || !bounds) {
      const was = page.shown;
      hide(page);
      if (was) void sendPicture(page);
      return;
    }
    page.view.setBounds(bounds);
    const zoom = owner.getZoomFactor();
    if (Math.abs(page.view.webContents.getZoomFactor() - zoom) > 0.001) {
      if (page.tabId === null) page.view.webContents.setZoomFactor(zoom);
      else void agents.setZoomFactor(page.tabId, zoom).catch(failed("zooming"));
    }
    clearTimeout(page.lease);
    page.lease = setTimeout(() => hide(page), FREE_FOR_MS);
    if (page.shown) return;
    page.shown = true;
    page.view.setVisible(true);
  };

  ipcMain.handle(APP_PAGE_OPEN, (event, request: AppPageRequest) => (deps.trustedInvoke(event) ? open(event.sender, request) : false));
  ipcMain.on(APP_PAGE_CLOSE, (event: IpcMainEvent, id: string) => {
    const page = deps.trustedInvoke(event) ? pages.get(keyOf(event.sender, id)) : undefined;
    if (page) end(page);
  });
  ipcMain.on(APP_PAGE_PLACE, (event: IpcMainEvent, to: AppPagePlace) => {
    if (deps.trustedInvoke(event)) place(event.sender, to);
  });
  /** The page that a message came from, if GOAT's own document around the app sent it. */
  const shellOf = (event: IpcMainEvent): Page | undefined => {
    const page = byContents.get(event.sender.id);
    const isShell = page !== undefined && event.senderFrame === event.sender.mainFrame && event.senderFrame?.url === page.shell;
    return isShell && !page.owner.isDestroyed() ? page : undefined;
  };
  ipcMain.on(APP_PAGE_TAB_IN, (event: IpcMainEvent, id: string, backward: boolean) => {
    const page = deps.trustedInvoke(event) ? pages.get(keyOf(event.sender, id)) : undefined;
    if (!page?.shown || !page.owner.isFocused()) return;
    page.view.webContents.focus();
    page.view.webContents.send(APP_PAGE_TAB_IN, backward === true);
  });
  ipcMain.on(APP_PAGE_TAB_ON, (event: IpcMainEvent, id: string, backward: boolean) => {
    if (deps.trustedInvoke(event) && pages.has(keyOf(event.sender, id)) && event.sender.isFocused()) pressTab(event.sender, backward === true);
  });
  ipcMain.on(APP_PAGE_EDGE, (event: IpcMainEvent, at: { readonly way: "in" | "out"; readonly backward: boolean }) => {
    const page = shellOf(event);
    // An agent's Tab gets here too. It has no real focus, and must not move that of the person.
    if (!page?.shown || !event.sender.isFocused()) return;
    if (at.way === "in") return pressTab(event.sender, at.backward);
    page.owner.focus();
    tell(page, { page: page.request.page, type: "tabOut", backward: at.backward });
  });
  ipcMain.on(APP_PAGE_HELLO, (event: IpcMainEvent, hello: { readonly bridges: readonly string[] }) => {
    const page = shellOf(event);
    if (!page) return event.ports.forEach((port) => port.close());
    page.owner.postMessage(APP_PAGE_PORT, { page: page.request.page, bridges: hello.bridges }, event.ports);
  });

  return { pageOf: (id: string) => [...pages.values()].find((page) => page.request.page === id), pages };
}
