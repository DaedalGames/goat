// @vitest-environment jsdom
import { act, createElement, createRef } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DateTime } from "effect";
import { EnvironmentId, RunId, ThreadId, TurnItemId, type OrchestrationV2ProjectedTurnItem } from "@goat2/contracts";
import { scopeThreadRef } from "@goat2/client/scoped-refs";
import { HostProvider } from "../../host/HostProvider.tsx";
import { HostClient } from "../../host/client.ts";
import { demoWorld } from "../../host/demoWorld.ts";
import { FakeHost } from "../../host/fakeHost.ts";
import { memoryStorage } from "../../host/outbox.ts";
import { V1Boundary } from "../../V1Boundary.tsx";
import {
  TimelineRowActivityCtx,
  TimelineRowCtx,
  type TimelineRow,
  type TimelineRowActivityState,
  type TimelineRowSharedState,
  type TimelineWorkEntry,
  type WorkGroupViewState,
} from "./timelineRowContext.ts";
import { SimpleWorkEntryRow } from "./TimelineWorkEntryRow.tsx";
import { V2EventTimelineRow } from "./TimelineV2EventRow.tsx";
import { FileChangeInlineDiff } from "./FileChangeInlineDiff.tsx";

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  if (typeof window.matchMedia !== "function") {
    Object.defineProperty(window, "matchMedia", {
      writable: true,
      value: () => ({
        matches: false,
        media: "",
        onchange: null,
        addListener: () => {},
        removeListener: () => {},
        addEventListener: () => {},
        removeEventListener: () => {},
        dispatchEvent: () => false,
      }),
    });
  }
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(() => {
  act(() => {
    root.unmount();
  });
  container.remove();
  vi.restoreAllMocks();
});

const envId = EnvironmentId.make("goat2-local");
const threadId = ThreadId.make("thread-persist");
const runId = RunId.make("run-1");
const threadRef = scopeThreadRef(envId, threadId);

function createSharedState(workGroupViewState: WorkGroupViewState): TimelineRowSharedState {
  return {
    citationRequest: null,
    listRef: createRef(),
    timestampFormat: "24-hour",
    routeThreadKey: "thread-persist",
    threadRef,
    markdownCwd: "/repo",
    resolvedTheme: "light",
    workspaceRoot: "/repo",
    skills: [],
    runs: [],
    activeThreadEnvironmentId: envId,
    onRevertToTurnCount: () => {},
    onUseArtifactTemplate: () => {},
    onSendAppMessage: undefined,
    onAppFullscreenChange: () => {},
    onRunShellCommand: undefined,
    findActive: false,
    onRevealMessage: () => false,
    onImageExpand: () => {},
    onOpenTurnDiff: () => {},
    renderHtmlRender: undefined,
    turnItemSource: undefined,
    onOpenThread: () => {},
    workflowOpening: null,
    onForkFromRun: undefined,
    onRollbackCheckpoint: () => {},
    onToggleTurnFold: () => {},
    onToggleAttemptFold: () => {},
    onFileOpen: () => {},
    onFileDownload: () => {},
    openPullRequest: () => {},
    onToggleWorkGroup: () => {},
    onToggleWorkEntry: () => {},
    onCancelWorktreeSetup: null,
    onRetryCloudRun: null,
    retryableWorkspacePreparationRunIds: new Set(),
    onRetryWorkspacePreparation: null,
    onWorktreeSetupWorkLocally: null,
    onOpenWorktreeSetupTerminal: null,
    workGroupViewState,
  };
}

const idleActivity: TimelineRowActivityState = {
  isWorking: false,
  isCompacting: false,
  isRevertingCheckpoint: false,
  activeTurnInProgress: false,
  awaitingUser: false,
  isPreparingWorktree: false,
  providerStartingLabel: null,
  latestRunId: null,
  liveAnswerPreview: null,
  backgroundWorktreeSetup: null,
};

describe("Standalone work/error row persistence and inline diff retry (#11e)", () => {
  it("persists standalone SimpleWorkEntryRow expanded state in shared workGroupViewState across remounts", () => {
    const viewState: WorkGroupViewState = {
      scrollPositions: new Map(),
      expandedEntries: new Set(),
    };
    const shared = createSharedState(viewState);
    const workEntry: TimelineWorkEntry = {
      id: "work-standalone-1",
      createdAt: "2026-12-29T01:00:00.000Z",
      label: "Ran ls -la",
      detail: "file-a.ts\nfile-b.ts",
      command: "ls -la",
      tone: "tool",
      itemType: "command_execution",
    };

    const hostClient = new HostClient(new FakeHost(demoWorld(), {}), {
      outbox: memoryStorage(),
      cache: null,
      demo: "test",
    });
    const renderRow = () =>
      act(() => {
        root.render(
          <HostProvider value={{ client: hostClient, now: () => new Date(), desktop: false, build: null }}>
            <V1Boundary>
              <TimelineRowCtx.Provider value={shared}>
                <TimelineRowActivityCtx.Provider value={idleActivity}>
                  <SimpleWorkEntryRow workEntry={workEntry} workspaceRoot="/repo" />
                </TimelineRowActivityCtx.Provider>
              </TimelineRowCtx.Provider>
            </V1Boundary>
          </HostProvider>,
        );
      });

    try {
      renderRow();
      const toggle = container.querySelector<HTMLElement>('[role="button"]');
      expect(toggle?.getAttribute("aria-expanded")).toBe("false");

      act(() => {
        toggle?.click();
      });
      expect(container.querySelector<HTMLElement>('[role="button"]')?.getAttribute("aria-expanded")).toBe("true");
      expect(viewState.expandedEntries.has(workEntry.id)).toBe(true);

      // Unmount (simulate LegendList recycling or thread switch) and remount with same workGroupViewState.
      act(() => {
        root.unmount();
      });
      root = createRoot(container);
      renderRow();
      expect(container.querySelector<HTMLElement>('[role="button"]')?.getAttribute("aria-expanded")).toBe("true");
    } finally {
      hostClient.close();
    }
  });

  it("persists V2EventTimelineRow error disclosure state in shared workGroupViewState across remounts", () => {
    const viewState: WorkGroupViewState = {
      scrollPositions: new Map(),
      expandedEntries: new Set(),
    };
    const shared = createSharedState(viewState);
    const ts = DateTime.makeUnsafe("2026-12-29T01:00:00.000Z");
    const errorItem: OrchestrationV2ProjectedTurnItem = {
      position: 0,
      visibility: "local",
      sourceThreadId: threadId,
      sourceItemId: TurnItemId.make("err-1"),
      item: {
        id: TurnItemId.make("err-1"),
        threadId,
        runId,
        nodeId: null,
        providerThreadId: null,
        providerTurnId: null,
        nativeItemRef: null,
        parentItemId: null,
        ordinal: 0,
        title: null,
        type: "error",
        status: "failed",
        startedAt: ts,
        completedAt: ts,
        updatedAt: ts,
        failure: {
          class: "provider_error",
          code: "boom",
          message: "Something broke",
          retryable: false,
          resetAt: null,
        },
      },
    };
    const row: Extract<TimelineRow, { kind: "event" }> = {
      kind: "event",
      id: "event-err-1",
      createdAt: "2026-12-29T01:00:00.000Z",
      projectedItem: errorItem,
    };

    const renderRow = () =>
      act(() => {
        root.render(
          createElement(
            V1Boundary,
            null,
            createElement(
              TimelineRowCtx.Provider,
              { value: shared },
              createElement(
                TimelineRowActivityCtx.Provider,
                { value: idleActivity },
                createElement(V2EventTimelineRow, { row }),
              ),
            ),
          ),
        );
      });

    renderRow();
    const details = container.querySelector<HTMLDetailsElement>("[data-v2-event-disclosure='true']");
    expect(details).not.toBeNull();
    expect(details?.open).toBe(false);

    act(() => {
      details!.open = true;
      details!.dispatchEvent(new Event("toggle"));
    });
    expect(details?.open).toBe(true);

    // Unmount and remount with same workGroupViewState: disclosure must stay open.
    act(() => {
      root.unmount();
    });
    root = createRoot(container);
    renderRow();
    const remounted = container.querySelector<HTMLDetailsElement>("[data-v2-event-disclosure='true']");
    expect(remounted?.open).toBe(true);
  });

  it("shows a Retry button on FileChangeInlineDiff load failure and reloads the diff on click", async () => {
    let attempts = 0;
    const vcsDiff = vi.fn(async () => {
      attempts += 1;
      if (attempts === 1) throw new Error("network hiccup");
      return {
        state: "ready",
        from: "aaa",
        to: "bbb",
        files: [{ path: "src/app.ts", additions: 1, deletions: 0 }],
      };
    });
    const vcsPatch = vi.fn(async () => ({
      patch: [
        "diff --git a/src/app.ts b/src/app.ts",
        "--- a/src/app.ts",
        "+++ b/src/app.ts",
        "@@ -1,1 +1,2 @@",
        " const a = 1;",
        "+const b = 2;",
      ].join("\n"),
    }));
    const fakeClient = {
      vcsDiff,
      vcsPatch,
      setDocumentHidden: () => {},
    } as unknown as HostClient;
    const ts = DateTime.makeUnsafe("2026-12-29T01:00:00.000Z");
    const projectedItem: OrchestrationV2ProjectedTurnItem = {
      position: 0,
      visibility: "local",
      sourceThreadId: threadId,
      sourceItemId: TurnItemId.make("fc-1"),
      item: {
        id: TurnItemId.make("fc-1"),
        threadId,
        runId,
        nodeId: null,
        providerThreadId: null,
        providerTurnId: null,
        nativeItemRef: null,
        parentItemId: null,
        ordinal: 0,
        title: null,
        type: "file_change",
        status: "completed",
        startedAt: ts,
        completedAt: ts,
        updatedAt: ts,
        fileName: "src/app.ts",
        changes: [{ path: "src/app.ts", operation: "update" }],
        patchOmitted: false,
      },
    };

    await act(async () => {
      root.render(
        <HostProvider value={{ client: fakeClient, now: () => new Date(), desktop: false, build: null }}>
          <V1Boundary>
            <FileChangeInlineDiff
              threadRef={threadRef}
              projectedItem={projectedItem}
              runId={runId}
              workspaceRoot="/repo"
              resolvedTheme="light"
              onOpenTurnDiff={() => {}}
            />
          </V1Boundary>
        </HostProvider>,
      );
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(container.textContent).toContain("network hiccup");
    const retryButton = [...container.querySelectorAll("button")].find((btn) =>
      btn.textContent?.toLowerCase().includes("retry"),
    );
    expect(retryButton).toBeDefined();

    await act(async () => {
      retryButton!.click();
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(vcsDiff).toHaveBeenCalledTimes(2);
    expect(vcsPatch).toHaveBeenCalledTimes(1);
    expect(container.querySelector("[data-file-change-inline-diff]")).not.toBeNull();
  });
});
