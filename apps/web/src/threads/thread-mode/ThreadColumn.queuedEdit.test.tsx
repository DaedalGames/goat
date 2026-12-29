// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@legendapp/list/react", () => ({
  LegendList: (props: {
    readonly data: ReadonlyArray<unknown>;
    readonly renderItem: (info: { readonly item: unknown; readonly index: number }) => unknown;
    readonly keyExtractor?: (item: unknown, index: number) => string;
    readonly ListFooterComponent?: unknown;
    readonly ref?: { current: unknown } | ((value: unknown) => void);
  }) => {
    const { createElement: h, Fragment, useLayoutEffect } = require("react");
    useLayoutEffect(() => {
      const handle = {
        scrollToEnd: () => {},
        scrollToIndex: () => {},
        scrollToOffset: () => {},
        getScrollableNode: () => null,
        getState: () => ({ listen: () => () => {}, scroll: 0, scrollLength: 0, contentLength: 0, isAtEnd: true }),
      };
      if (typeof props.ref === "function") props.ref(handle);
      else if (props.ref) props.ref.current = handle;
    }, [props.ref]);
    return h(
      "div",
      { "data-mock-legend-list": "" },
      props.data.map((item, index) =>
        h(Fragment, { key: props.keyExtractor ? props.keyExtractor(item, index) : String(index) }, props.renderItem({ item, index })),
      ),
      typeof props.ListFooterComponent === "function" ? h(props.ListFooterComponent) : (props.ListFooterComponent ?? null),
    );
  },
}));

import { HostClient } from "../../host/client.ts";
import { HostProvider } from "../../host/HostProvider.tsx";
import { memoryStorage } from "../../host/outbox.ts";
import type { ConnectionState, Transport } from "../../host/transport.ts";
import type { ClientFrame, HostFrame, LogLine, ThreadCard } from "../../host/wire.ts";
import { ProvidersProvider } from "../../providers/context.tsx";
import { __resetComposerDraftStoreForTests } from "../../composer/composerDraftStore.ts";
import { ThreadColumn } from "./ThreadColumn.tsx";

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

type ThreadEvent = LogLine extends infer L ? (L extends LogLine ? Omit<L, "seq" | "at"> : never) : never;

class TestTransport implements Transport {
  state: ConnectionState = "open";
  sent: ClientFrame[] = [];
  private frameCbs = new Set<(f: HostFrame) => void>();
  send(frame: ClientFrame) { this.sent.push(frame); }
  onFrame(cb: (f: HostFrame) => void) { this.frameCbs.add(cb); return () => { this.frameCbs.delete(cb); }; }
  onState() { return () => {}; }
  emit(frame: HostFrame) { for (const cb of this.frameCbs) cb(frame); }
  close() {}
}

const THREAD = "t-queued-edit";
const AT = "2026-12-29T12:00:00Z";

function makeCard(patch: Partial<ThreadCard> = {}): ThreadCard {
  return {
    id: THREAD, kind: "user", title: "Queued edit thread", projectId: null, botId: null, parent: null,
    engine: { providerInstanceId: "codex", modelSelection: { instanceId: "codex", model: "gpt-5" }, runtimeMode: "full-access", cwd: "/repo" },
    engineRef: null, status: "running", needsYou: null, latestAnswerExcerpt: "", children: { running: 0, total: 0 },
    followUpMode: "queue", archivedAt: null, updatedAt: AT, epoch: "e1", appliedSeq: 1, cardSeq: 1, ...patch,
  } as ThreadCard;
}

let cleanup: (() => void) | null = null;
let activeClient: HostClient | null = null;
let seq = 0;

function mount(transport: TestTransport, client: HostClient) {
  const el = document.createElement("div");
  document.body.appendChild(el);
  const root = createRoot(el);
  act(() => {
    root.render(
      <HostProvider value={{ client, desktop: false, build: null, now: () => new Date(AT) }}>
        <ProvidersProvider port={null}>
          <ThreadColumn card={makeCard()} onStarted={() => {}} />
        </ProvidersProvider>
      </HostProvider>,
    );
  });
  cleanup = () => { act(() => root.unmount()); el.remove(); };
  return el;
}

function seedCard(transport: TestTransport) {
  const sub = transport.sent.find((f) => f.type === "subscribe_cards");
  if (!sub || sub.type !== "subscribe_cards") throw new Error("no cards subscription");
  act(() => {
    transport.emit({ type: "card_changed", subId: sub.subId, card: makeCard() });
    transport.emit({ type: "cards_caught_up", subId: sub.subId, cursor: { epoch: "e1", cardSeq: 1 } });
  });
}

function threadSub(transport: TestTransport): string {
  const sub = transport.sent.find((f): f is Extract<ClientFrame, { type: "subscribe_thread" }> => f.type === "subscribe_thread" && f.threadId === THREAD);
  if (!sub) throw new Error("no thread subscription");
  return sub.subId;
}

function emitLine(transport: TestTransport, event: ThreadEvent) {
  seq += 1;
  act(() => {
    transport.emit({ type: "thread_event", subId: threadSub(transport), threadId: THREAD, line: { seq, at: AT, ...event } as never });
  });
}

function startRunningWithQueued(transport: TestTransport, queuedText = "initial queued") {
  emitLine(transport, { type: "input.accepted", inputId: "i-0", from: { kind: "user" }, mode: "followup", text: "Start", clientRequestId: "c-0" } as ThreadEvent);
  emitLine(transport, { type: "run.started", runId: "r-1", inputIds: ["i-0"], generation: 1, engineRef: null } as ThreadEvent);
  emitLine(transport, { type: "input.accepted", inputId: "q-1", from: { kind: "user" }, mode: "followup", text: queuedText, clientRequestId: "c-1" } as ThreadEvent);
  act(() => {
    transport.emit({ type: "thread_caught_up", subId: threadSub(transport), threadId: THREAD, cursor: { epoch: "e1", seq } });
  });
}

function findEditButton(el: HTMLElement): HTMLButtonElement {
  const btn = el.querySelector<HTMLButtonElement>('button[aria-label="Edit queued message"]');
  if (!btn) throw new Error("Expected Edit queued message button");
  return btn;
}

const origRAF = globalThis.requestAnimationFrame;
const origRO = globalThis.ResizeObserver;
const origMatchMedia = window.matchMedia;
const origGetClientRects = Range.prototype.getClientRects;
const origGetBoundingClientRect = Range.prototype.getBoundingClientRect;
const origTextGetClientRects = (Text.prototype as unknown as { getClientRects?: unknown }).getClientRects;
const origTextGetBoundingClientRect = (Text.prototype as unknown as { getBoundingClientRect?: unknown }).getBoundingClientRect;
const ZERO_RECT = { top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0, x: 0, y: 0, toJSON: () => ({}) } as DOMRect;

beforeEach(() => {
  seq = 0;
  window.localStorage.clear();
  __resetComposerDraftStoreForTests({ clearStorage: true });
  globalThis.requestAnimationFrame = ((cb: FrameRequestCallback) => { cb(0); return 1; }) as typeof requestAnimationFrame;
  if (typeof globalThis.ResizeObserver === "undefined") {
    globalThis.ResizeObserver = class { observe() {} unobserve() {} disconnect() {} } as unknown as typeof ResizeObserver;
  }
  Range.prototype.getClientRects = (() => []) as unknown as typeof Range.prototype.getClientRects;
  Range.prototype.getBoundingClientRect = () => ZERO_RECT;
  (Text.prototype as unknown as { getClientRects?: () => DOMRect[] }).getClientRects = () => [];
  (Text.prototype as unknown as { getBoundingClientRect?: () => DOMRect }).getBoundingClientRect = () => ZERO_RECT;
  window.matchMedia = vi.fn((query: string) => ({
    matches: false, media: query, onchange: null,
    addEventListener: vi.fn(), removeEventListener: vi.fn(),
    addListener: vi.fn(), removeListener: vi.fn(), dispatchEvent: vi.fn(() => false),
  })) as unknown as typeof window.matchMedia;
});

afterEach(() => {
  cleanup?.();
  cleanup = null;
  activeClient?.close();
  activeClient = null;
  globalThis.requestAnimationFrame = origRAF;
  globalThis.ResizeObserver = origRO;
  window.matchMedia = origMatchMedia;
  Range.prototype.getClientRects = origGetClientRects;
  Range.prototype.getBoundingClientRect = origGetBoundingClientRect;
  if (origTextGetClientRects === undefined) delete (Text.prototype as unknown as { getClientRects?: unknown }).getClientRects;
  else (Text.prototype as unknown as { getClientRects?: unknown }).getClientRects = origTextGetClientRects;
  if (origTextGetBoundingClientRect === undefined) delete (Text.prototype as unknown as { getBoundingClientRect?: unknown }).getBoundingClientRect;
  else (Text.prototype as unknown as { getBoundingClientRect?: unknown }).getBoundingClientRect = origTextGetBoundingClientRect;
  document.body.innerHTML = "";
  vi.restoreAllMocks();
});

describe("ThreadColumn queued-message edit mode escape & recovery (P0 #2)", () => {
  it("keeps the editing Cancel bar visible alongside a host error alert", async () => {
    const transport = new TestTransport();
    const client = new HostClient(transport, { outbox: memoryStorage(), cache: null, demo: null });
    activeClient = client;
    const el = mount(transport, client);
    seedCard(transport);
    startRunningWithQueued(transport, "queued alpha");

    act(() => { findEditButton(el).click(); });
    expect(el.querySelector("[data-volatile-composer-edit]")).not.toBeNull();
    expect(el.querySelector('button[aria-label="Cancel editing"]')).not.toBeNull();

    // Submit the edit via Enter and answer with a host failure
    const textbox = el.querySelector<HTMLElement>('[role="textbox"]')!;
    act(() => {
      textbox.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    });
    const cmd = transport.sent.find((f) => f.type === "edit_queued");
    expect(cmd).toBeDefined();
    await act(async () => {
      transport.emit({
        type: "command_result",
        reqId: cmd!.reqId,
        ok: false,
        error: { code: "conflict", message: "Queued message changed", retryable: false },
      } as HostFrame);
      await Promise.resolve();
    });

    // Both the error alert AND the editing Cancel bar must be rendered simultaneously
    expect(el.querySelector('[role="alert"]')?.textContent).toContain("Queued message changed");
    expect(el.querySelector("[data-volatile-composer-edit]")).not.toBeNull();
    const cancelBtn = el.querySelector<HTMLButtonElement>('button[aria-label="Cancel editing"]');
    expect(cancelBtn).not.toBeNull();

    // Clicking Cancel exits edit mode cleanly
    act(() => { cancelBtn!.click(); });
    expect(el.querySelector("[data-volatile-composer-edit]")).toBeNull();
  });

  it("cancels queued edit mode on bare Escape without stopping the running turn", () => {
    const transport = new TestTransport();
    const client = new HostClient(transport, { outbox: memoryStorage(), cache: null, demo: null });
    activeClient = client;
    const el = mount(transport, client);
    seedCard(transport);
    startRunningWithQueued(transport, "queued beta");

    act(() => { findEditButton(el).click(); });
    expect(el.querySelector("[data-volatile-composer-edit]")).not.toBeNull();

    const windowEscapes: boolean[] = [];
    const onWinKey = (e: KeyboardEvent) => { if (e.key === "Escape") windowEscapes.push(e.defaultPrevented); };
    window.addEventListener("keydown", onWinKey);
    try {
      const textbox = el.querySelector<HTMLElement>('[role="textbox"]')!;
      textbox.focus();
      const esc = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true });
      act(() => { textbox.dispatchEvent(esc); });
      expect(esc.defaultPrevented).toBe(true);
      expect(el.querySelector("[data-volatile-composer-edit]")).toBeNull();
      expect(transport.sent.some((f) => f.type === "stop_thread")).toBe(false);
      // Consumed Escape must not bubble unconsumed to window stop-turn listeners
      expect(windowEscapes).toEqual([]);
    } finally {
      window.removeEventListener("keydown", onWinKey);
    }
  });

  it("auto-exits edit mode when the queued inputId dequeues and offers recovery for unsaved edits", () => {
    const transport = new TestTransport();
    const client = new HostClient(transport, { outbox: memoryStorage(), cache: null, demo: null });
    activeClient = client;
    const el = mount(transport, client);
    seedCard(transport);
    startRunningWithQueued(transport, "original queued");

    act(() => { findEditButton(el).click(); });
    expect(el.querySelector("[data-volatile-composer-edit]")).not.toBeNull();

    // Simulate user typing unsaved edits into the composer while in edit mode
    const textbox = el.querySelector<HTMLElement>('[role="textbox"]')!;
    act(() => {
      textbox.focus();
      const p = textbox.querySelector("p");
      if (p) p.textContent = "my precious unsaved edit";
      textbox.dispatchEvent(new InputEvent("input", { bubbles: true, data: "my precious unsaved edit" }));
    });
    // Also dispatch a TipTap-compatible paste to guarantee ProseMirror updates editingDraft
    const paste = new Event("paste", { bubbles: true, cancelable: true }) as ClipboardEvent;
    Object.defineProperty(paste, "clipboardData", {
      value: { getData: (t: string) => (t === "text/plain" ? " + extra" : ""), files: [], items: [], types: ["text/plain"] },
    });
    act(() => { textbox.dispatchEvent(paste); });

    // Now the host dequeues q-1 (turn finishes and starts a new run consuming q-1)
    emitLine(transport, { type: "run.finished", runId: "r-1", outcome: "completed" } as ThreadEvent);
    emitLine(transport, { type: "run.started", runId: "r-2", inputIds: ["q-1"], generation: 2, engineRef: null } as ThreadEvent);

    // Edit mode MUST auto-exit immediately
    expect(el.querySelector("[data-volatile-composer-edit]")).toBeNull();
    // Recovery bar MUST offer restoring the unsaved edits
    const recovery = el.querySelector<HTMLElement>("[data-queued-edit-recovery]");
    expect(recovery).not.toBeNull();
    const restoreBtn = recovery!.querySelector<HTMLButtonElement>("[data-queued-edit-restore]");
    expect(restoreBtn).not.toBeNull();

    act(() => { restoreBtn!.click(); });
    expect(el.querySelector("[data-queued-edit-recovery]")).toBeNull();
    expect(el.querySelector<HTMLElement>('[role="textbox"]')?.textContent).toContain("+ extra");
  });

  it("auto-exits cleanly without a recovery bar when an unmodified queued message dequeues", () => {
    const transport = new TestTransport();
    const client = new HostClient(transport, { outbox: memoryStorage(), cache: null, demo: null });
    activeClient = client;
    const el = mount(transport, client);
    seedCard(transport);
    startRunningWithQueued(transport, "unchanged queued");

    act(() => { findEditButton(el).click(); });
    expect(el.querySelector("[data-volatile-composer-edit]")).not.toBeNull();

    emitLine(transport, { type: "run.finished", runId: "r-1", outcome: "completed" } as ThreadEvent);
    emitLine(transport, { type: "run.started", runId: "r-2", inputIds: ["q-1"], generation: 2, engineRef: null } as ThreadEvent);

    expect(el.querySelector("[data-volatile-composer-edit]")).toBeNull();
    expect(el.querySelector("[data-queued-edit-recovery]")).toBeNull();
  });

  it("routes Finder-pasted local workspace non-media files through splitDroppedComposerFiles as mention chips (P1 #6)", async () => {
    const transport = new TestTransport();
    const client = new HostClient(transport, { outbox: memoryStorage(), cache: null, demo: null });
    activeClient = client;
    const el = mount(transport, client);
    seedCard(transport);
    startRunningWithQueued(transport, "queued");

    const prevDesktop = (window as unknown as { goat2Desktop?: unknown }).goat2Desktop;
    (window as unknown as { goat2Desktop?: unknown }).goat2Desktop = {
      getPathForFile: (file: File) => (file.name === "app.ts" ? "/repo/src/app.ts" : null),
    };
    try {
      const textbox = el.querySelector<HTMLElement>('[role="textbox"]')!;
      const wsFile = new File(["export const a = 1;"], "app.ts", { type: "text/plain" });
      const paste = new Event("paste", { bubbles: true, cancelable: true }) as ClipboardEvent;
      Object.defineProperty(paste, "clipboardData", {
        value: {
          getData: (t: string) => (t === "text/plain" ? "app.ts" : ""),
          files: [wsFile],
          items: [],
          types: ["text/plain", "Files"],
        },
      });
      await act(async () => {
        textbox.dispatchEvent(paste);
        await Promise.resolve();
      });
      expect(paste.defaultPrevented).toBe(true);
      // Workspace file must become a zero-copy @file mention chip rather than an HTTP upload attachment
      expect(el.querySelector('[data-composer-chip="mention"]')).not.toBeNull();
      expect(el.textContent).toContain("app.ts");
    } finally {
      if (prevDesktop === undefined) delete (window as unknown as { goat2Desktop?: unknown }).goat2Desktop;
      else (window as unknown as { goat2Desktop?: unknown }).goat2Desktop = prevDesktop;
    }
  });
});
