import { scopeThreadRef } from "@goat2/client/scoped-refs";
import { ThreadId } from "@goat2/contracts";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { HostClient } from "../host/client.ts";
import { memoryStorage } from "../host/outbox.ts";
import type { Transport } from "../host/transport.ts";
import type { ClientFrame, HostFrame, TerminalSummary } from "../host/wire.ts";
import { ensureLocalApi } from "../localApi.ts";
import { selectThreadRightPanelState, useRightPanelStore } from "../rightPanelStore";
import { useTerminalUiStateStore } from "../terminalUiStateStore";
import { installTerminalHost } from "../state/terminal";
import { threadTerminals } from "../state/threadTerminals";
import { GOAT2_ENVIRONMENT_ID } from "../environment";
import { terminalSurfaceCloses } from "./terminalSurfaceClose";

// Final review of a771557f, finding 2: a terminal_close that fails while its tab closes must not leave the terminal
// running where nothing draws it.

function host() {
  const sent: ClientFrame[] = [];
  const receivers = new Set<(frame: HostFrame) => void>();
  const transport: Transport = {
    state: "open",
    send: (frame) => { sent.push(frame); },
    onFrame(receive) {
      receivers.add(receive);
      return () => { receivers.delete(receive); };
    },
    onState: () => () => {},
    close: () => {},
  };
  const client = new HostClient(transport, { outbox: memoryStorage(), cache: null, demo: null });
  const emit = (frame: HostFrame) => { for (const receive of receivers) receive(frame); };
  return { client, sent, emit, removeHost: installTerminalHost(client) };
}

const summary = (threadId: string, terminalId: string): TerminalSummary => ({
  terminalId, threadId, cwd: "/w", argv: ["sh"], title: `Shell ${terminalId}`, cols: 80, rows: 24, live: true,
});
const reqIdOf = (frame: ClientFrame | undefined) => (frame as { reqId: string }).reqId;
const settle = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

beforeEach(() => {
  useTerminalUiStateStore.setState({ terminalUiStateByThreadKey: {}, suppressedTerminalIdsByThreadKey: {} });
  useRightPanelStore.setState({ byThreadKey: {} });
});

it("a terminal tab whose terminal_close fails comes back with the error, after v1's exit fallback", async () => {
  const { client, sent, emit, removeHost } = host();
  const threadId = ThreadId.make("t-close-fails");
  const ref = scopeThreadRef(GOAT2_ENVIRONMENT_ID, threadId);
  const registry = threadTerminals(client, threadId);
  const release = registry.acquire();
  try {
    emit({ type: "command_result", reqId: reqIdOf(sent.find((frame) => frame.type === "terminal_list")), ok: true,
      value: { terminals: [summary(threadId, "t1"), summary(threadId, "t2")] } } as HostFrame);
    await settle();
    useRightPanelStore.getState().openTerminal(ref, "t2");
    const surface = selectThreadRightPanelState(useRightPanelStore.getState().byThreadKey, ref).surfaces[0]!;
    expect(surface).toMatchObject({ kind: "terminal", terminalIds: ["t2"] });

    terminalSurfaceCloses(ref, registry).closeSurface(surface);
    await settle();
    // The tab left the store before the host answered (v1 finishClose).
    expect(selectThreadRightPanelState(useRightPanelStore.getState().byThreadKey, ref).surfaces).toEqual([]);
    const close = sent.find((frame) => frame.type === "terminal_close")!;
    expect(close).toMatchObject({ terminalId: "t2" });
    emit({ type: "command_result", reqId: reqIdOf(close), ok: false, error: { code: "internal", message: "close refused" } } as HostFrame);
    await settle();

    // v1 closeTerminalSession: a failed close types exit into the terminal.
    expect(sent.filter((frame) => frame.type === "terminal_input")).toMatchObject([{ terminalId: "t2", data: "exit\n" }]);
    // The terminal is shown again in an open, active terminal tab, and that tab's place carries the failure.
    const after = selectThreadRightPanelState(useRightPanelStore.getState().byThreadKey, ref);
    expect(after.isOpen).toBe(true);
    expect(after.surfaces).toMatchObject([{ kind: "terminal", terminalIds: ["t2"], activeTerminalId: "t2" }]);
    expect(after.activeSurfaceId).toBe(after.surfaces[0]!.id);
    expect(registry.getState().errors.panel).toContain("close refused");
    expect(registry.getState().summaries?.map(({ terminalId }) => terminalId)).toEqual(["t1", "t2"]);
  } finally {
    release();
    removeHost();
  }
});
it("closeListed (a multi-tab close with side chat tabs among the closed) closes the listed terminal tabs' host terminals when confirmed and leaves other tabs", async () => {
  vi.stubGlobal("window", globalThis);
  const confirm = vi.spyOn(ensureLocalApi().dialogs, "confirm").mockResolvedValue(true);
  const { client, sent, emit, removeHost } = host();
  const threadId = ThreadId.make("t-close-listed");
  const ref = scopeThreadRef(GOAT2_ENVIRONMENT_ID, threadId);
  const registry = threadTerminals(client, threadId);
  const release = registry.acquire();
  try {
    emit({ type: "command_result", reqId: reqIdOf(sent.find((frame) => frame.type === "terminal_list")), ok: true,
      value: { terminals: [summary(threadId, "t1"), summary(threadId, "t2")] } } as HostFrame);
    await settle();
    useRightPanelStore.getState().openTerminal(ref, "t1");
    useRightPanelStore.getState().openTerminal(ref, "t2");
    useRightPanelStore.getState().openSideChat(ref, { threadId: "side-1", title: "Side 1" });
    const surfaces = selectThreadRightPanelState(useRightPanelStore.getState().byThreadKey, ref).surfaces;
    const terminalTabs = surfaces.filter((surface) => surface.kind === "terminal");
    expect(terminalTabs.flatMap((surface) => surface.terminalIds)).toEqual(["t1", "t2"]);

    terminalSurfaceCloses(ref, registry).closeListed(terminalTabs);
    await settle();
    expect(confirm).toHaveBeenCalledTimes(1);
    expect(selectThreadRightPanelState(useRightPanelStore.getState().byThreadKey, ref).surfaces.map(({ id }) => id))
      .toEqual(["side-chat:side-1"]);
    expect(sent.filter((frame) => frame.type === "terminal_close").map((frame) => (frame as { terminalId: string }).terminalId).toSorted())
      .toEqual(["t1", "t2"]);
  } finally {
    release();
    removeHost();
  }
});

it("closeOtherSurfaces, closeSurfacesToRight, and closeAllSurfaces confirm before killing live PTYs and keep them when cancelled (#8)", async () => {
  vi.stubGlobal("window", globalThis);
  const confirm = vi.spyOn(ensureLocalApi().dialogs, "confirm").mockResolvedValue(false);
  const { client, sent, emit, removeHost } = host();
  const threadId = ThreadId.make("t-batch-confirm");
  const ref = scopeThreadRef(GOAT2_ENVIRONMENT_ID, threadId);
  const registry = threadTerminals(client, threadId);
  const release = registry.acquire();
  try {
    emit({
      type: "command_result",
      reqId: reqIdOf(sent.find((frame) => frame.type === "terminal_list")),
      ok: true,
      value: { terminals: [summary(threadId, "t1"), summary(threadId, "t2"), summary(threadId, "t3")] },
    } as HostFrame);
    await settle();
    useRightPanelStore.getState().openTerminal(ref, "t1");
    useRightPanelStore.getState().openTerminal(ref, "t2");
    useRightPanelStore.getState().openTerminal(ref, "t3");
    const surfaces = selectThreadRightPanelState(useRightPanelStore.getState().byThreadKey, ref).surfaces;
    const closes = terminalSurfaceCloses(ref, registry);

    // Cancel Close Others
    closes.closeOtherSurfaces(surfaces[0]!);
    await settle();
    expect(confirm).toHaveBeenCalledTimes(1);
    expect(selectThreadRightPanelState(useRightPanelStore.getState().byThreadKey, ref).surfaces).toHaveLength(3);
    expect(sent.filter((frame) => frame.type === "terminal_close")).toHaveLength(0);

    // Cancel Close to Right
    closes.closeSurfacesToRight(surfaces[0]!);
    await settle();
    expect(confirm).toHaveBeenCalledTimes(2);
    expect(selectThreadRightPanelState(useRightPanelStore.getState().byThreadKey, ref).surfaces).toHaveLength(3);

    // Cancel Close All
    closes.closeAllSurfaces();
    await settle();
    expect(confirm).toHaveBeenCalledTimes(3);
    expect(selectThreadRightPanelState(useRightPanelStore.getState().byThreadKey, ref).surfaces).toHaveLength(3);

    // Confirm Close All -> closes tabs and terminates live PTYs
    confirm.mockResolvedValueOnce(true);
    closes.closeAllSurfaces();
    await settle();
    expect(confirm).toHaveBeenCalledTimes(4);
    expect(selectThreadRightPanelState(useRightPanelStore.getState().byThreadKey, ref).surfaces).toHaveLength(0);
    expect(
      sent
        .filter((frame) => frame.type === "terminal_close")
        .map((frame) => (frame as { terminalId: string }).terminalId)
        .toSorted(),
    ).toEqual(["t1", "t2", "t3"]);
  } finally {
    release();
    removeHost();
  }
});

it("batch close skips confirmation when all closed terminals have already exited (live: false) (#8)", async () => {
  vi.stubGlobal("window", globalThis);
  const confirm = vi.spyOn(ensureLocalApi().dialogs, "confirm").mockResolvedValue(false);
  const { client, sent, emit, removeHost } = host();
  const threadId = ThreadId.make("t-batch-exited");
  const ref = scopeThreadRef(GOAT2_ENVIRONMENT_ID, threadId);
  const registry = threadTerminals(client, threadId);
  const release = registry.acquire();
  try {
    emit({
      type: "command_result",
      reqId: reqIdOf(sent.find((frame) => frame.type === "terminal_list")),
      ok: true,
      value: {
        terminals: [
          { ...summary(threadId, "t1"), live: false },
          { ...summary(threadId, "t2"), live: false },
        ],
      },
    } as HostFrame);
    await settle();
    useRightPanelStore.getState().openTerminal(ref, "t1");
    useRightPanelStore.getState().openTerminal(ref, "t2");

    terminalSurfaceCloses(ref, registry).closeAllSurfaces();
    await settle();
    expect(confirm).not.toHaveBeenCalled();
    expect(selectThreadRightPanelState(useRightPanelStore.getState().byThreadKey, ref).surfaces).toHaveLength(0);
  } finally {
    release();
    removeHost();
  }
});

it("batch close only closes the confirmed snapshot if another terminal opens while the confirm dialog is pending (#8)", async () => {
  vi.stubGlobal("window", globalThis);
  let resolveConfirm!: (value: boolean) => void;
  const confirm = vi
    .spyOn(ensureLocalApi().dialogs, "confirm")
    .mockImplementation(() => new Promise<boolean>((resolve) => { resolveConfirm = resolve; }));
  const { client, sent, emit, removeHost } = host();
  const threadId = ThreadId.make("t-batch-race");
  const ref = scopeThreadRef(GOAT2_ENVIRONMENT_ID, threadId);
  const registry = threadTerminals(client, threadId);
  const release = registry.acquire();
  try {
    emit({
      type: "command_result",
      reqId: reqIdOf(sent.find((frame) => frame.type === "terminal_list")),
      ok: true,
      value: { terminals: [summary(threadId, "t1"), summary(threadId, "t2")] },
    } as HostFrame);
    await settle();
    useRightPanelStore.getState().openTerminal(ref, "t1");

    terminalSurfaceCloses(ref, registry).closeAllSurfaces();
    expect(confirm).toHaveBeenCalledTimes(1);

    // While the confirmation dialog is open, a second terminal tab opens.
    useRightPanelStore.getState().openTerminal(ref, "t2");

    // User confirms closing the original snapshot (t1): t2 must remain open and alive!
    resolveConfirm(true);
    await settle();
    const remaining = selectThreadRightPanelState(useRightPanelStore.getState().byThreadKey, ref).surfaces;
    expect(remaining).toMatchObject([{ kind: "terminal", terminalIds: ["t2"] }]);
    expect(
      sent
        .filter((frame) => frame.type === "terminal_close")
        .map((frame) => (frame as { terminalId: string }).terminalId),
    ).toEqual(["t1"]);
  } finally {
    release();
    removeHost();
  }
});
