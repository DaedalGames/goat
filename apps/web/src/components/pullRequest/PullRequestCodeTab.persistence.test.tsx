// @vitest-environment jsdom
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PullRequestDiffResult } from "@goat2/contracts-rs";
import type { ForgePort } from "../../forge/forgePort.ts";
import { V1Boundary } from "../../V1Boundary.tsx";
import { PullRequestCodeTab } from "./PullRequestCodeTab.tsx";

const scrollSpy = vi.fn();
const mockScrollTo = vi.fn();
let capturedOnScroll: ((scrollTop: number, source: object) => void) | undefined;
let capturedPostRender: (() => void) | undefined;
let capturedItems: Array<{ id: string; collapsed?: boolean }> = [];
let mockViewerInstance: { getHeight: () => number; getScrollHeight: () => number };

vi.mock("../diffs/StyledDiffCodeView", () => ({
  StyledDiffCodeView: ({
    items,
    viewerRef,
    onScroll,
    options,
  }: {
    items: Array<{ id: string; collapsed?: boolean }>;
    viewerRef?: (handle: unknown) => void;
    onScroll?: (scrollTop: number, source: object) => void;
    options?: { onPostRender?: () => void };
  }) => {
    capturedItems = items;
    capturedOnScroll = onScroll;
    capturedPostRender = options?.onPostRender;
    return createElement(
      "div",
      {
        "data-mock-code-view": "",
        ref: (el: HTMLDivElement | null) => {
          if (el) {
            viewerRef?.({
              getInstance: () => mockViewerInstance,
              scrollTo: mockScrollTo,
            });
          } else {
            viewerRef?.(null);
          }
        },
      },
      items.map((item) =>
        createElement(
          "div",
          {
            key: item.id,
            "data-diffs-header": "",
            "data-collapsed": String(Boolean(item.collapsed)),
          },
          createElement("span", { "data-title": "" }, item.id.split("\0").at(-1) ?? item.id),
        ),
      ),
    );
  },
}));

(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  scrollSpy.mockReset();
  mockScrollTo.mockReset();
  capturedOnScroll = undefined;
  capturedPostRender = undefined;
  capturedItems = [];
  mockViewerInstance = { getHeight: () => 500, getScrollHeight: () => 2500 };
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
});

const SAMPLE_PAGES: PullRequestDiffResult[] = [
  {
    patch: [
      "diff --git a/src/alpha.ts b/src/alpha.ts",
      "--- a/src/alpha.ts",
      "+++ b/src/alpha.ts",
      "@@ -1,1 +1,2 @@",
      " const x = 1;",
      "+const y = 2;",
    ].join("\n"),
    truncated: false,
    nextCursor: null,
    omittedFileStats: [],
    revision: { baseSha: "111", headSha: "222" },
  },
];

const fakePort = {} as unknown as ForgePort;

function renderCodeTab(number = 9001) {
  act(() => {
    root.render(
      createElement(
        V1Boundary,
        null,
        createElement(PullRequestCodeTab, {
          localViewedKey: null,
          viewed: null,
          viewedError: false,
          viewedPending: false,
          onViewedChange: undefined,
          pages: SAMPLE_PAGES,
          commits: [],
          reviewThreads: [],
          commit: null,
          onSelectedCommitChange: () => {},
          loading: false,
          error: null,
          nextCursor: null,
          withheld: {},
          onLoadWithheld: () => {},
          onLoadMore: () => {},
          onRetry: () => {},
          port: fakePort,
          input: {
            cwd: "/repo",
            pullRequest: { host: "github.com", repository: "goat-si/goat", number },
          },
        }),
      ),
    );
  });
}

describe("PullRequestCodeTab scroll restore & fold/whitespace persistence (#11c)", () => {
  it("persists ignoreWhitespace, fold choices, and scroll position across unmount/remount", () => {
    renderCodeTab(9001);
    expect(capturedItems).toHaveLength(1);
    const initialCollapsed = Boolean(capturedItems[0]!.collapsed);

    // Wire check: onScroll must be passed to StyledDiffCodeView for scroll restore.
    expect(capturedOnScroll).toBeTypeOf("function");
    act(() => {
      capturedOnScroll?.(420, mockViewerInstance);
    });

    // Toggle ignoreWhitespace ON.
    const wsToggle = container.querySelector<HTMLButtonElement>('button[aria-label*="whitespace" i]');
    expect(wsToggle).not.toBeNull();
    act(() => {
      wsToggle!.click();
    });
    expect(wsToggle?.getAttribute("aria-pressed")).toBe("true");

    // Flip fold-all (collapse if expanded, expand if collapsed).
    const foldAllBtn = container.querySelector<HTMLButtonElement>(
      initialCollapsed ? 'button[aria-label*="Expand" i]' : 'button[aria-label*="Collapse" i]',
    );
    expect(foldAllBtn).not.toBeNull();
    act(() => {
      foldAllBtn!.click();
    });
    expect(capturedItems[0]!.collapsed).toBe(!initialCollapsed);

    // Record scroll again after fold toggle (since collapse/expand discards previous scroll).
    act(() => {
      capturedOnScroll?.(320, mockViewerInstance);
    });

    // Unmount and remount with a fresh viewer instance -> restores ignoreWhitespace, fold, and scroll!
    act(() => {
      root.unmount();
    });
    mockViewerInstance = { getHeight: () => 500, getScrollHeight: () => 2500 };
    root = createRoot(container);
    renderCodeTab(9001);
    act(() => {
      capturedPostRender?.();
    });

    const remountedWs = container.querySelector<HTMLButtonElement>('button[aria-label*="whitespace" i]');
    expect(remountedWs?.getAttribute("aria-pressed")).toBe("true");
    expect(capturedItems[0]!.collapsed).toBe(!initialCollapsed);
    expect(mockScrollTo).toHaveBeenCalledWith({ type: "position", position: 352 });
  });
});
