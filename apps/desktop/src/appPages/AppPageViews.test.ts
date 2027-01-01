// The rules of main for the pages of apps: what they may load, when they show, and who may move the keyboard.
import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import { beforeEach, describe, it, mock } from "node:test";
import { clipToWindow, createAppPageViews, FREE_FOR_MS, isAppPageUrl } from "./AppPageViews.ts";
import { APP_PAGE_EDGE, APP_PAGE_EVENT, APP_PAGE_HELLO, APP_PAGE_OPEN, APP_PAGE_PLACE, APP_PAGE_TAB_IN } from "./channels.ts";
import { isForAppPage, mayUseInAppPage } from "./appPageRelay.ts";

const URL_OF_APP = "http://127.0.0.1:4100/api/artifacts/render/abc";
const REQUEST = { page: "goat-app:goat2-local:thr_1:notes", app: "notes", name: "Notes", thread: "goat2-local:thr_1", url: URL_OF_APP, allowForms: false };
const RECT = { x: 10, y: 20, width: 300, height: 200 };

class Contents extends EventEmitter {
  focused = false;
  url = "";
  readonly id: number;
  readonly mainFrame = { url: "", frames: [] };
  readonly send = mock.fn();
  readonly postMessage = mock.fn();
  readonly sendInputEvent = mock.fn();
  constructor(id: number) { super(); this.id = id; }
  isFocused = () => this.focused;
  isDestroyed = () => false;
  focus = mock.fn(() => { this.focused = true; });
  getZoomFactor = () => 1;
  setZoomFactor = () => {};
  setWebRTCIPHandlingPolicy = () => {};
  openWindow: (() => unknown) | undefined;
  setWindowOpenHandler = (handler: () => unknown) => { this.openWindow = handler; };
  loadURL = async (url: string) => { this.url = this.mainFrame.url = url; };
  capturePage = async () => null;
  close = () => {};
}

async function setup() {
  const session = Object.assign(new EventEmitter(), {
    setPermissionRequestHandler: mock.fn(), setPermissionCheckHandler: mock.fn(), setDevicePermissionHandler: mock.fn(),
    webRequest: { onBeforeRequest: mock.fn() }, protocol: { handle: mock.fn() },
  });
  const ipcMain = Object.assign(new EventEmitter(), { handlers: new Map<string, (...args: unknown[]) => unknown>(), handle(channel: string, handler: (...args: unknown[]) => unknown) { this.handlers.set(channel, handler); } });
  const owner = new Contents(1), page = new Contents(7);
  owner.focused = true;
  const view = { webContents: page, visible: false, setVisible(on: boolean) { this.visible = on; }, setBounds: mock.fn() };
  const win = { contentView: { addChildView: () => {}, removeChildView: () => {}, getBounds: () => ({ x: 0, y: 0, width: 800, height: 600 }) } };
  const manage = { setMainWindow: () => {}, createTab: async () => {}, registerWebview: async () => {}, closeTab: async () => {}, setZoomFactor: async () => {} };
  createAppPageViews({
    session, ipcMain, applicationUrl: "goat2://app/", preload: "/preload.cjs", makeView: () => view, windowOf: () => win,
    trustedInvoke: (event: { sender: unknown }) => event.sender === owner, manage: () => manage, log: () => {},
  } as unknown as Parameters<typeof createAppPageViews>[0]);
  const open = (sender: Contents, request: object = REQUEST) => ipcMain.handlers.get(APP_PAGE_OPEN)!({ sender }, request);
  const place = (free: boolean, sender = owner) => ipcMain.emit(APP_PAGE_PLACE, { sender }, { page: REQUEST.page, rect: RECT, free });
  const loads = (details: object) => {
    let cancelled: unknown;
    session.webRequest.onBeforeRequest.mock.calls[0]!.arguments[0]({ webContentsId: page.id, ...details }, (answer: { cancel: boolean }) => { cancelled = answer.cancel; });
    return !cancelled;
  };
  return { session, ipcMain, owner, page, view, open, place, loads, shellFrame: page.mainFrame };
}

describe("the pages of apps", () => {
  let now: Awaited<ReturnType<typeof setup>>;
  beforeEach(async () => { now = await setup(); });

  it("open only for GOAT's own window, and only what this computer's host serves as an app", async () => {
    assert.equal(await now.open(now.page), false);
    for (const url of ["https://example.com/", "http://127.0.0.1:4100/api/settings", "http://u:p@127.0.0.1:4100/api/artifacts/render/abc", "file:///etc/passwd"]) {
      assert.equal(isAppPageUrl(url), false, url);
      assert.equal(await now.open(now.owner, { ...REQUEST, url }), false, url);
    }
    assert.equal(await now.open(now.owner), true);
  });

  it("load nothing but the app itself, and get no window, download or permission", async () => {
    await now.open(now.owner);
    assert.equal(now.loads({ resourceType: "mainFrame", url: now.page.url }), true);
    assert.equal(now.loads({ resourceType: "subFrame", url: URL_OF_APP }), true);
    for (const details of [{ resourceType: "xhr", url: URL_OF_APP }, { resourceType: "image", url: "https://example.com/a.png" }, { resourceType: "subFrame", url: "https://example.com/" }, { resourceType: "mainFrame", url: URL_OF_APP }, { resourceType: "subFrame", url: URL_OF_APP, webContentsId: 99 }])
      assert.equal(now.loads(details), false, JSON.stringify(details));
    const preventDefault = mock.fn();
    now.session.emit("will-download", { preventDefault });
    assert.equal(preventDefault.mock.callCount(), 1);
    assert.deepEqual(now.page.openWindow?.(), { action: "deny" });
    now.session.setPermissionRequestHandler.mock.calls[0]!.arguments[0](now.page, "media", (granted: boolean) => assert.equal(granted, false));
    // The app is loaded once. Its frame goes nowhere after that.
    const goes = (url: string) => { let stopped = false; now.page.emit("will-frame-navigate", { url, isMainFrame: false, preventDefault: () => { stopped = true; } }); return !stopped; };
    assert.deepEqual([goes(URL_OF_APP), goes(URL_OF_APP), goes("https://example.com/")], [true, false, false]);
  });

  it("show only while GOAT's window keeps saying that nothing lies over them", async (t) => {
    t.mock.timers.enable({ apis: ["setTimeout"] });
    await now.open(now.owner);
    assert.equal(now.view.visible, false, "not before the window said so");
    now.place(true, now.page);
    assert.equal(now.view.visible, false, "nobody else can say so");
    now.place(true);
    assert.equal(now.view.visible, true);
    now.place(false);
    assert.equal(now.view.visible, false);
    now.place(true);
    t.mock.timers.tick(FREE_FOR_MS - 1);
    now.place(true);
    t.mock.timers.tick(FREE_FOR_MS - 1);
    assert.equal(now.view.visible, true);
    t.mock.timers.tick(1);
    assert.equal(now.view.visible, false, "a window that hangs says nothing");
  });

  it("stay inside the panel and the window", () => {
    const size = { width: 800, height: 600 };
    assert.deepEqual(clipToWindow({ x: 10.2, y: 20.7, width: 100.5, height: 50 }, 1, size), { x: 11, y: 21, width: 99, height: 49 });
    assert.deepEqual(clipToWindow({ x: -50, y: 500, width: 2_000, height: 500 }, 1, size), { x: 0, y: 500, width: 800, height: 100 });
    assert.deepEqual(clipToWindow({ x: 10, y: 10, width: 100, height: 100 }, 1.5, size), { x: 15, y: 15, width: 150, height: 150 });
    assert.equal(clipToWindow({ x: 900, y: 0, width: 100, height: 100 }, 1, size), null);
  });

  it("take the person in and out by Tab, and never by the Tab of an agent", async () => {
    await now.open(now.owner);
    const tabIn = () => now.ipcMain.emit(APP_PAGE_TAB_IN, { sender: now.owner }, REQUEST.page, false);
    const edge = (way: "in" | "out", senderFrame: object = now.shellFrame) => now.ipcMain.emit(APP_PAGE_EDGE, { sender: now.page, senderFrame }, { way, backward: false });
    const movedOut = () => now.owner.send.mock.calls.some((call) => (call.arguments[0] === APP_PAGE_EVENT && (call.arguments[1] as { type: string }).type === "tabOut"));
    tabIn();
    assert.equal(now.page.focus.mock.callCount(), 0, "not into a page that is not on screen");
    now.place(true);
    // The focus of an agent is emulated, so the page has no real one.
    edge("out");
    assert.equal(now.owner.focus.mock.callCount(), 0);
    assert.equal(movedOut(), false);
    tabIn();
    assert.equal(now.page.focused, true);
    edge("in");
    assert.deepEqual(now.page.sendInputEvent.mock.calls.map((call) => (call.arguments[0] as { type: string }).type), ["keyDown", "keyUp"]);
    edge("out", { url: URL_OF_APP });
    assert.equal(movedOut(), false, "the app itself cannot say so");
    edge("out");
    assert.equal(now.owner.focus.mock.callCount(), 1);
    assert.equal(movedOut(), true);
    now.place(false);
  });

  it("give the port of an app to GOAT's window only from the document around the app", async () => {
    await now.open(now.owner);
    const hello = (senderFrame: object) => { const port = { close: mock.fn() }; now.ipcMain.emit(APP_PAGE_HELLO, { sender: now.page, senderFrame, ports: [port] }, { bridges: [] }); return port.close.mock.callCount(); };
    assert.equal(hello({ url: now.page.url }), 1, "a frame that only has the same address");
    assert.equal(now.owner.postMessage.mock.callCount(), 0);
    assert.equal(hello(now.shellFrame), 0);
    assert.equal(now.owner.postMessage.mock.callCount(), 1);
  });
});

describe("what an agent may do in the page of an app", () => {
  it("is to look and to use the mouse and the keyboard", () => {
    for (const op of ["observe", "click", "drag", "type_text", "press_key", "screenshot"]) assert.equal(mayUseInAppPage(op), true, op);
    for (const op of ["navigate_tab", "reload_tab", "close_tab", "tab_evaluate", "read_network", "some_later_op", undefined]) assert.equal(mayUseInAppPage(op), false, String(op));
  });
  it("is asked about by the id of the tab, with and without its thread", () => {
    assert.equal(isForAppPage({ tabId: "app:notes" }), true);
    assert.equal(isForAppPage({ tabRef: { tabId: JSON.stringify(["t", "e", "thr_1", "app:notes"]) } }), true);
    assert.equal(isForAppPage({ tabId: "tab_1" }), false);
    assert.equal(isForAppPage({}), false);
  });
});
