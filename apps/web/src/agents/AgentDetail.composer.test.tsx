// @vitest-environment jsdom
import { act } from "react";
import { flushSync } from "react-dom";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { isKnownTurnItem } from "@goat2/contracts-rs";
import { HostProvider } from "../host/HostProvider.tsx";
import { HostClient } from "../host/client.ts";
import { FakeHost } from "../host/fakeHost.ts";
import { demoWorld, withRunningSubagents, AGENTS_SCENE_RUNNING_CHILD } from "../host/demoWorld.ts";
import { demoProviderEntries } from "../host/fakeProviders.ts";
import { memoryStorage } from "../host/outbox.ts";
import { ProvidersProvider } from "../providers/context.tsx";
import type { HostProviderPort } from "../providers/hostProviderPort.ts";
import type { ServerProviderEntry } from "../providers/wire.ts";
import { clearComposerStopStateForTests } from "../threads/usePersistentComposerStop.ts";
import { __resetComposerDraftStoreForTests, composerDraftKeyForThread, getComposerDraft } from "../composer/composerDraftStore.ts";
import { AgentsSurface } from "./AgentsSurface.tsx";
import { AgentDetail, type AgentDetailData, type LoadAgentDetail } from "./AgentDetail.tsx";
import { nativeLines } from "./AgentTranscript.tsx";
import type { AgentEntry, AgentProjection } from "./model.ts";

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

if (typeof window !== "undefined" && typeof window.matchMedia !== "function") {
  Object.defineProperty(window, "matchMedia", {
    writable: true,
    value: (query: string) => ({
      matches: false,
      media: query,
      onchange: null,
      addListener: () => {},
      removeListener: () => {},
      addEventListener: () => {},
      removeEventListener: () => {},
      dispatchEvent: () => false,
    }),
  });
}

vi.mock("./AgentTranscript", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./AgentTranscript")>();
  return {
    ...actual,
    AgentTranscript: ({ data }: { data: AgentDetailData }) => (
      <div data-testid="stub-transcript">
        {data.kind === "available" ? `${data.activity ?? ""} ${data.finalResponse ?? ""}` : null}
      </div>
    ),
  };
});

let root: Root | null = null;
let container: HTMLDivElement | null = null;
let activeClient: HostClient | null = null;

afterEach(() => {
  clearComposerStopStateForTests();
  __resetComposerDraftStoreForTests({ clearStorage: true });
  if (root) {
    act(() => root?.unmount());
    root = null;
  }
  activeClient?.close();
  activeClient = null;
  container?.remove();
  container = null;
  vi.restoreAllMocks();
});

function setTextareaValue(el: HTMLTextAreaElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set;
  setter?.call(el, value);
  el.dispatchEvent(new Event("input", { bubbles: true }));
}

function makeProviderPort(): HostProviderPort {
  const entries = demoProviderEntries("2026-12-01T10:00:00Z");
  return {
    subscribe: (listener: (list: ReadonlyArray<ServerProviderEntry>) => void) => {
      listener(entries);
      return () => {};
    },
    onRefused: () => () => {},
    watchState: (listener: (state: unknown) => void) => {
      listener({ ready: true, providerHandoff: false });
      return () => {};
    },
  } as unknown as HostProviderPort;
}

function makeNativeEntry(overrides: Partial<AgentEntry> = {}): AgentEntry {
  return {
    key: "native:t-1:codex:sub-1",
    origin: "provider_native",
    parentThreadId: "t-1",
    childThreadId: null,
    itemId: "call:sub-1",
    runId: "run-1",
    driver: "codex",
    subagentId: "sub-1",
    title: "Galileo",
    task: "Inspect crate",
    providerInstanceId: "codex",
    model: "gpt-5.4",
    effort: null,
    lifecycle: "done",
    needsYou: false,
    createdAt: Date.parse("2026-12-01T10:00:00Z"),
    updatedAt: Date.parse("2026-12-01T10:00:10Z"),
    summary: null,
    canOpen: false,
    canStop: false,
    canOpenDetail: true,
    ...overrides,
  };
}

describe("AgentDetail interactive composer (ModelChip + unified Stop/Send)", () => {
  it("renders interactive ModelChip for app_owned child thread and dispatches change_thread_model", async () => {
    const world = withRunningSubagents(demoWorld());
    const childId = AGENTS_SCENE_RUNNING_CHILD;
    const fake = new FakeHost(world, { connect: "open" });
    const client = new HostClient(fake, { outbox: memoryStorage(), cache: null, demo: "test" });
    activeClient = client;
    const commandSpy = vi.spyOn(client, "command");

    const loadDetail = vi.fn<LoadAgentDetail>(async () => ({
      kind: "available",
      activity: null,
      finalResponse: null,
    }));

    const agent: AgentEntry = {
      key: `thread:${childId}`,
      origin: "app_owned",
      parentThreadId: "t-coordinator",
      childThreadId: childId,
      viewThreadId: childId,
      itemId: null,
      runId: "run-a2",
      driver: "codex",
      subagentId: null,
      title: "Audit Worker",
      task: "Audit panel",
      providerInstanceId: "codex",
      model: "gpt-6.1-sol",
      effort: null,
      lifecycle: "running",
      needsYou: false,
      createdAt: Date.parse("2026-12-01T10:00:00Z"),
      updatedAt: Date.parse("2026-12-01T10:05:00Z"),
      summary: null,
      canOpen: true,
      canStop: true,
      canOpenDetail: true,
    };
    const { displayName: _name, ...baseProvider } = demoProviderEntries("2026-12-01T10:00:00Z")[0]!;
    const provider = { ...baseProvider, accountName: "a•••@example.com" };

    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);

    await act(async () => {
      root?.render(
        <HostProvider value={{ client, now: () => new Date(), desktop: false, build: null }}>
          <ProvidersProvider port={makeProviderPort()}>
            <AgentDetail
              agent={agent}
              provider={provider}
              visible
              loadDetail={loadDetail}
              onBack={() => {}}
              onOpenThread={() => {}}
              sendMessage={async () => {}}
            />
          </ProvidersProvider>
        </HostProvider>,
      );
    });

    // Interactive ModelChip button renders instead of the static dead span
    await vi.waitFor(() => {
      expect(container?.querySelector("[data-model-chip]")).not.toBeNull();
    });
    expect(container?.textContent).toContain("a•••@example.com");
    expect(container.querySelector("[data-agent-composer-model]")).toBeNull();

    // Click ModelChip trigger to open picker and switch child thread model
    const chipButton = container.querySelector<HTMLButtonElement>("button[data-model-chip-trigger]");
    expect(chipButton).not.toBeNull();
    await act(async () => {
      chipButton?.click();
    });

    await vi.waitFor(() => {
      const targetBtn = [...document.querySelectorAll<HTMLButtonElement>("button[data-model-row]:not(:disabled)")].find(
        (b) => b.getAttribute("aria-pressed") !== "true",
      );
      expect(targetBtn).toBeDefined();
    });

    const targetBtn = [...document.querySelectorAll<HTMLButtonElement>("button[data-model-row]:not(:disabled)")].find(
      (b) => b.getAttribute("aria-pressed") !== "true",
    );
    await act(async () => {
      targetBtn?.click();
    });
    await vi.waitFor(() => {
      expect(commandSpy).toHaveBeenCalledWith(
        expect.objectContaining({
          type: "change_thread",
          threadId: childId,
        }),
      );
    });
  });

  it("shows ONLY Stop when running with empty draft, switches to ONLY Send when draft is typed, and stops child thread on click", async () => {
    const world = withRunningSubagents(demoWorld());
    const childId = AGENTS_SCENE_RUNNING_CHILD;
    const fake = new FakeHost(world, { connect: "open" });
    const client = new HostClient(fake, { outbox: memoryStorage(), cache: null, demo: "test" });
    activeClient = client;
    const commandSpy = vi.spyOn(client, "command");

    const loadDetail = vi.fn<LoadAgentDetail>(async () => ({
      kind: "available",
      activity: null,
      finalResponse: null,
    }));

    const agent: AgentEntry = {
      key: `thread:${childId}`,
      origin: "app_owned",
      parentThreadId: "t-coordinator",
      childThreadId: childId,
      viewThreadId: childId,
      itemId: null,
      runId: "run-a2",
      driver: "codex",
      subagentId: null,
      title: "Audit Worker",
      task: "Audit panel",
      providerInstanceId: "codex",
      model: "gpt-6.1-sol",
      effort: null,
      lifecycle: "running",
      needsYou: false,
      createdAt: Date.parse("2026-12-01T10:00:00Z"),
      updatedAt: Date.parse("2026-12-01T10:05:00Z"),
      summary: null,
      canOpen: true,
      canStop: true,
      canOpenDetail: true,
    };

    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);

    await act(async () => {
      root?.render(
        <HostProvider value={{ client, now: () => new Date(), desktop: false, build: null }}>
          <ProvidersProvider port={makeProviderPort()}>
            <AgentDetail
              agent={agent}
              visible
              loadDetail={loadDetail}
              onBack={() => {}}
              onOpenThread={() => {}}
              sendMessage={async () => {}}
            />
          </ProvidersProvider>
        </HostProvider>,
      );
    });

    // Running + empty draft -> ONLY Stop circle visible, no Send button
    await vi.waitFor(() => {
      expect(container?.querySelector("[data-stop]")).not.toBeNull();
    });
    expect(container.querySelector("[data-send]")).toBeNull();

    // Type a follow-up message -> switches to ONLY Send circle, no Stop button
    const editor = container.querySelector<HTMLTextAreaElement>("textarea");
    if (editor) {
      await act(async () => {
        setTextareaValue(editor, "Focus on dark mode");
      });
      expect(container.querySelector("[data-send]")).not.toBeNull();
      expect(container.querySelector("[data-stop]")).toBeNull();

      // Clear draft -> returns to ONLY Stop circle
      await act(async () => {
        setTextareaValue(editor, "");
      });
    }

    const stopBtn = container.querySelector<HTMLElement>("[data-stop]");
    expect(stopBtn).not.toBeNull();
    await act(async () => {
      stopBtn?.click();
    });
    expect(commandSpy).toHaveBeenCalledWith(
      expect.objectContaining({
        type: "stop_thread",
        threadId: childId,
      }),
    );
  });

  it("keeps app_owned AgentDetail mounted across runId turn completion and persists drafts in composerDraftStore (P0 #3)", async () => {
    const world = withRunningSubagents(demoWorld());
    const childId = AGENTS_SCENE_RUNNING_CHILD;
    const fake = new FakeHost(world, { connect: "open" });
    const client = new HostClient(fake, { outbox: memoryStorage(), cache: null, demo: "test" });
    activeClient = client;
    const sendMessage = vi.fn(async () => {});
    const loadDetail = vi.fn<LoadAgentDetail>(async () => ({
      kind: "available",
      activity: null,
      finalResponse: "First turn done.",
    }));
    const baseAgent: AgentEntry = {
      key: `thread:${childId}`,
      origin: "app_owned",
      parentThreadId: "t-coordinator",
      childThreadId: childId,
      viewThreadId: childId,
      itemId: null,
      runId: "run-a2",
      driver: "codex",
      subagentId: null,
      title: "Audit Worker",
      task: "Audit panel",
      providerInstanceId: "codex",
      model: "gpt-6.1-sol",
      effort: null,
      lifecycle: "running",
      needsYou: false,
      createdAt: Date.parse("2026-12-01T10:00:00Z"),
      updatedAt: Date.parse("2026-12-01T10:05:00Z"),
      summary: null,
      canOpen: true,
      canStop: true,
      canOpenDetail: true,
    };
    const makeProjection = (entry: AgentEntry): AgentProjection => ({
      entries: [entry],
      counts: { total: 1, running: entry.lifecycle === "running" ? 1 : 0, needsYou: 0, failed: 0, done: entry.lifecycle === "done" ? 1 : 0 },
      loading: false,
      stale: false,
      complete: true,
      nativeAgentsTruncated: false,
      nativeAgentsDropped: 0,
      sourceRevision: 1,
    });
    const providerPort = makeProviderPort();
    const providers = demoProviderEntries("2026-12-01T10:00:00Z");

    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);

    const renderSurface = (entry: AgentEntry) => (
      <HostProvider value={{ client, now: () => new Date(), desktop: false, build: null }}>
        <ProvidersProvider port={providerPort}>
          <AgentsSurface
            projection={makeProjection(entry)}
            providers={providers}
            visible
            selectedAgentKey={entry.key}
            loadDetail={loadDetail}
            onOpenThread={() => {}}
            sendMessage={sendMessage}
          />
        </ProvidersProvider>
      </HostProvider>
    );

    const origGetClientRects = Range.prototype.getClientRects;
    const origGetBoundingClientRect = Range.prototype.getBoundingClientRect;
    const origTextGetClientRects = (Text.prototype as unknown as { getClientRects?: unknown }).getClientRects;
    const origTextGetBoundingClientRect = (Text.prototype as unknown as { getBoundingClientRect?: unknown }).getBoundingClientRect;
    const zeroRect = { top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0, x: 0, y: 0, toJSON: () => ({}) } as DOMRect;
    Range.prototype.getClientRects = (() => []) as unknown as typeof Range.prototype.getClientRects;
    Range.prototype.getBoundingClientRect = () => zeroRect;
    (Text.prototype as unknown as { getClientRects?: () => DOMRect[] }).getClientRects = () => [];
    (Text.prototype as unknown as { getBoundingClientRect?: () => DOMRect }).getBoundingClientRect = () => zeroRect;

    try {
      await act(async () => {
        root?.render(renderSurface(baseAgent));
      });
      await vi.waitFor(() => {
        expect(container?.querySelector('[role="textbox"]')).not.toBeNull();
      });

      const sectionBefore = container.querySelector('[data-agent-detail-status]')?.closest('section') ?? null;
      const textboxBefore = container.querySelector<HTMLElement>('[role="textbox"]')!;
      expect(sectionBefore).not.toBeNull();
      textboxBefore.focus();

      // Paste text into the child agent composer to populate draft while the turn is running
      const paste = new Event("paste", { bubbles: true, cancelable: true }) as ClipboardEvent;
      Object.defineProperty(paste, "clipboardData", {
        value: { getData: (t: string) => (t === "text/plain" ? "Keep typing this follow-up" : ""), files: [], items: [], types: ["text/plain"] },
      });
      await act(async () => {
        textboxBefore.dispatchEvent(paste);
      });
      expect(textboxBefore.textContent).toContain("Keep typing this follow-up");

      // Child turn finishes -> runId transitions "run-a2" -> null, lifecycle "running" -> "done"
      const completedAgent: AgentEntry = { ...baseAgent, runId: null, lifecycle: "done", canStop: false };
      await act(async () => {
        root?.render(renderSurface(completedAgent));
      });

      // AgentDetail and its composer MUST remain mounted with the exact same DOM nodes, focus, and draft
      expect(container.querySelector('[data-agent-detail-status]')?.closest('section')).toBe(sectionBefore);
      expect(container.querySelector('[role="textbox"]')).toBe(textboxBefore);
      expect(document.activeElement).toBe(textboxBefore);
      expect(textboxBefore.textContent).toContain("Keep typing this follow-up");
      expect(loadDetail).toHaveBeenCalledTimes(1);

      // Draft MUST be persisted in composerDraftStore and survive a full unmount/remount
      expect(getComposerDraft(composerDraftKeyForThread(childId)).text).toBe("Keep typing this follow-up");
      await act(async () => {
        root?.unmount();
      });
      root = createRoot(container);
      await act(async () => {
        root?.render(renderSurface(completedAgent));
      });
      await vi.waitFor(() => {
        expect(container?.querySelector('[role="textbox"]')?.textContent).toContain("Keep typing this follow-up");
      });

      // Submitting clears the persisted draft
      const textboxAfterRemount = container.querySelector<HTMLElement>('[role="textbox"]')!;
      await act(async () => {
        textboxAfterRemount.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
        await Promise.resolve();
      });
      expect(sendMessage).toHaveBeenCalledWith(childId, "Keep typing this follow-up");
      expect(getComposerDraft(composerDraftKeyForThread(childId)).text).toBe("");
    } finally {
      Range.prototype.getClientRects = origGetClientRects;
      Range.prototype.getBoundingClientRect = origGetBoundingClientRect;
      if (origTextGetClientRects === undefined) delete (Text.prototype as unknown as { getClientRects?: unknown }).getClientRects;
      else (Text.prototype as unknown as { getClientRects?: unknown }).getClientRects = origTextGetClientRects;
      if (origTextGetBoundingClientRect === undefined) delete (Text.prototype as unknown as { getBoundingClientRect?: unknown }).getBoundingClientRect;
      else (Text.prototype as unknown as { getBoundingClientRect?: unknown }).getBoundingClientRect = origTextGetBoundingClientRect;
    }
  });

  it("immediately clears stale detail and reloads when an app_owned agent switches to a replacement non-null runId", async () => {
    const childId = AGENTS_SCENE_RUNNING_CHILD;
    const signals: AbortSignal[] = [];
    const loadDetail = vi.fn<LoadAgentDetail>((_agent, signal) => {
      signals.push(signal);
      return signals.length === 1
        ? Promise.resolve({ kind: "available", activity: "Previous activity", finalResponse: "Previous response" })
        : new Promise(() => {});
    });
    const baseAgent: AgentEntry = {
      key: "agent-000",
      origin: "app_owned",
      parentThreadId: "t-coordinator",
      childThreadId: childId,
      viewThreadId: childId,
      itemId: null,
      runId: "run-0",
      driver: "codex",
      subagentId: null,
      title: "Agent 000",
      task: "Inspect task 0",
      providerInstanceId: "codex",
      model: "gpt-6.1-sol",
      effort: null,
      lifecycle: "running",
      needsYou: false,
      createdAt: Date.parse("2026-12-01T10:00:00Z"),
      updatedAt: Date.parse("2026-12-01T10:05:00Z"),
      summary: null,
      canOpen: true,
      canStop: true,
      canOpenDetail: true,
    };
    const makeProjection = (entry: AgentEntry): AgentProjection => ({
      entries: [entry],
      counts: { total: 1, running: 1, needsYou: 0, failed: 0, done: 0 },
      loading: false,
      stale: false,
      complete: true,
      nativeAgentsTruncated: false,
      nativeAgentsDropped: 0,
      sourceRevision: 1,
    });

    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);

    const renderWith = (entry: AgentEntry) =>
      flushSync(() =>
        root?.render(
          <AgentsSurface
            projection={makeProjection(entry)}
            providers={[]}
            visible
            selectedAgentKey={entry.key}
            loadDetail={loadDetail}
            onOpenThread={() => {}}
          />,
        ),
      );

    renderWith(baseAgent);
    await vi.waitFor(() => {
      expect(container?.textContent).toContain("Previous response");
    });

    // Replace non-null runId synchronously via flushSync: old detail must clear immediately before passive effects
    renderWith({ ...baseAgent, runId: "replacement-run" });
    expect(container.textContent).not.toContain("Previous activity");
    expect(container.textContent).not.toContain("Previous response");
    expect(container.querySelector("[data-agent-detail-skeleton]")).not.toBeNull();

    await vi.waitFor(() => {
      expect(signals).toHaveLength(2);
    });
    expect(signals[0]?.aborted).toBe(true);
    expect(loadDetail.mock.calls[1]?.[0].runId).toBe("replacement-run");
  });
});

describe("AgentTranscript nativeLines projection", () => {
  it("suppresses empty input.accepted bubble when prompt is blank", () => {
    const lines = nativeLines(
      makeNativeEntry({ task: "   " }),
      { kind: "available", activity: null, finalResponse: "Done.", task: "" },
    );
    expect(lines.some((l) => l.type === "input.accepted")).toBe(false);
    expect(lines.some((l) => l.type === "run.started")).toBe(true);
    expect(lines.some((l) => l.type === "item.completed" && l.item.type === "assistant_message")).toBe(true);
  });

  it("projects progress activity as a structured timeline work item when subagentActivity.steps is empty", () => {
    const lines = nativeLines(
      makeNativeEntry({ lifecycle: "running", task: "Check tests" }),
      { kind: "available", activity: "Running cargo test -p goat2-engine-codex", finalResponse: null },
    );
    const workItem = lines.find(
      (l) => l.type === "item.completed" && l.item.id === "native-progress" && l.item.type === "dynamic_tool",
    );
    expect(workItem).toBeDefined();
    if (workItem?.type === "item.completed") {
      expect(workItem.item.title).toBe("Running cargo test -p goat2-engine-codex");
      expect(workItem.item.status).toBe("running");
    }
    expect(lines.some((l) => l.type === "run.finished")).toBe(false);
  });

  it("folds adjacent model tool call and matching tool_output into one dynamic_tool item without duplication", () => {
    const data: Extract<AgentDetailData, { kind: "available" }> = {
      kind: "available",
      activity: null,
      finalResponse: "All checks passed.",
      model: "gemini-3-pro",
      durationMs: 12_000,
      subagentActivity: {
        truncated: false,
        steps: [
          { kind: "input", text: "Inspect crate" },
          { kind: "model", model: "gemini-3-pro", tools: ["read_file"] },
          { kind: "tool_output", tools: ["read_file"], text: "Cargo.toml contents" },
          { kind: "model", model: "gemini-3-pro", text: "All checks passed." },
        ],
      },
    };
    const lines = nativeLines(makeNativeEntry({ driver: "antigravity" }), data);
    const toolItems = lines.filter(
      (l) => l.type === "item.completed" && l.item.type === "dynamic_tool",
    );
    expect(toolItems).toHaveLength(1);
    if (toolItems[0]?.type === "item.completed" && isKnownTurnItem(toolItems[0].item) && toolItems[0].item.type === "dynamic_tool") {
      expect(toolItems[0].item.toolName).toBe("read_file");
      expect(toolItems[0].item.output).toBe("Cargo.toml contents");
    }
    const assistantItems = lines.filter(
      (l) => l.type === "item.completed" && l.item.type === "assistant_message",
    );
    expect(assistantItems).toHaveLength(1);
  });

  it("folds parallel tool calls with GENERIC outputs in FIFO order and strips timestamp/raw dumps", () => {
    const data: Extract<AgentDetailData, { kind: "available" }> = {
      kind: "available",
      activity: null,
      finalResponse: "Audit complete.",
      model: "gemini-4-neon",
      durationMs: 4_000,
      subagentActivity: {
        truncated: false,
        steps: [
          { kind: "model", model: "gemini-4-neon", tools: ["read_file", "goat-direct.goat_call"] },
          {
            kind: "tool_output",
            text: "Created At: 2026-12-09T11:48:00Z\nCompleted At: 2026-12-09T11:48:01Z\nShowing lines 1-40 of 200\nconst x = 1;",
          },
          {
            kind: "tool_output",
            text: "Created At: 2026-12-09T11:48:01Z\n{\"ok\":true}",
          },
          { kind: "model", model: "gemini-4-neon", text: "Audit complete." },
        ],
      },
    };
    const lines = nativeLines(makeNativeEntry({ driver: "antigravity" }), data);
    const toolItems = lines.filter(
      (l) => l.type === "item.completed" && l.item.type === "dynamic_tool",
    );
    expect(toolItems).toHaveLength(2);
    if (toolItems[0]?.type === "item.completed" && isKnownTurnItem(toolItems[0].item) && toolItems[0].item.type === "dynamic_tool") {
      expect(toolItems[0].item.toolName).toBe("read_file");
      expect(toolItems[0].item.title).toBe("Read file");
      expect(toolItems[0].item.output).not.toContain("Created At:");
      expect(toolItems[0].item.toolSummary).toBeUndefined();
    }
    if (toolItems[1]?.type === "item.completed" && isKnownTurnItem(toolItems[1].item) && toolItems[1].item.type === "dynamic_tool") {
      expect(toolItems[1].item.toolName).toBe("goat-direct.goat_call");
      expect(toolItems[1].item.title).not.toContain("goat-direct");
      expect(toolItems[1].item.output).toBe('{"ok":true}');
      expect(toolItems[1].item.toolSummary).toBeUndefined();
    }
  });

  it("preserves FIFO tool folding when a model step carries both commentary text and tools, and omits timestamp-only output", () => {
    const data: Extract<AgentDetailData, { kind: "available" }> = {
      kind: "available",
      activity: null,
      finalResponse: "All good.",
      model: "gemini-4-neon",
      durationMs: 3_000,
      subagentActivity: {
        truncated: false,
        steps: [
          { kind: "model", model: "gemini-4-neon", text: "Checking both files.", tools: ["read_file", "run_command"] },
          { kind: "tool_output", text: "Created At: 2026-12-09T11:48:00Z\nCompleted At: 2026-12-09T11:48:01Z\n" },
          { kind: "tool_output", text: "Created At: 2026-12-09T11:48:01Z\nAll tests passed." },
          { kind: "model", model: "gemini-4-neon", text: "All good." },
        ],
      },
    };
    const lines = nativeLines(makeNativeEntry({ driver: "antigravity" }), data);
    const toolItems = lines.filter(
      (l) => l.type === "item.completed" && l.item.type === "dynamic_tool",
    );
    // Exactly 2 folded tool items — zero orphan Tool output rows!
    expect(toolItems).toHaveLength(2);
    if (toolItems[0]?.type === "item.completed" && isKnownTurnItem(toolItems[0].item) && toolItems[0].item.type === "dynamic_tool") {
      expect(toolItems[0].item.toolName).toBe("read_file");
      expect(toolItems[0].item.output).toBeUndefined();
    }
    if (toolItems[1]?.type === "item.completed" && isKnownTurnItem(toolItems[1].item) && toolItems[1].item.type === "dynamic_tool") {
      expect(toolItems[1].item.toolName).toBe("run_command");
      expect(toolItems[1].item.output).toBe("All tests passed.");
    }
  });
});
