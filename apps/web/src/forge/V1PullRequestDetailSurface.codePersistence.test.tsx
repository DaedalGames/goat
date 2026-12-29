// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PullRequestDetailTab } from "@goat2/contracts-rs";
import { V1Boundary } from "../V1Boundary.tsx";
import { installForgePort } from "./forgePort.ts";
import { createTestForgePort, PR_DETAIL } from "./forgeUi.fixtures.ts";
import { V1PullRequestDetailSurface } from "./V1PullRequestDetailSurface.tsx";

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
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
  if (typeof globalThis.ResizeObserver === "undefined") {
    globalThis.ResizeObserver = class {
      observe() {}
      unobserve() {}
      disconnect() {}
    } as unknown as typeof ResizeObserver;
  }
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});

afterEach(() => {
  act(() => {
    root.unmount();
  });
  container.remove();
  installForgePort(null);
  vi.restoreAllMocks();
});

async function flush() {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  });
}

describe("V1PullRequestDetailSurface keep-mounted Code tab (#11c)", () => {
  it("keeps V1PullRequestCode mounted and does not re-fetch diff when switching Code -> Summary -> Code", async () => {
    const basePort = createTestForgePort({ enabled: true, detail: PR_DETAIL });
    const getPullRequestDiff = vi.fn(async () => ({
      patch: [
        "diff --git a/src/example.ts b/src/example.ts",
        "--- a/src/example.ts",
        "+++ b/src/example.ts",
        "@@ -1,1 +1,2 @@",
        " export const a = 1;",
        "+export const b = 2;",
      ].join("\n"),
      truncated: false,
      nextCursor: null,
      omittedFileStats: [],
      revision: { baseSha: "1111111", headSha: "2222222" },
    }));
    installForgePort({
      ...basePort,
      supportsPullRequestDiff: () => true,
      getPullRequestDiff,
    });

    const renderTab = async (detailTab: PullRequestDetailTab, visible = true) => {
      await act(async () => {
        root.render(
          <V1Boundary>
            <V1PullRequestDetailSurface
              threadId="t-pr-keep"
              cwd="/repo"
              reference={{ host: "github.com", repository: "goat-si/goat", number: 7712 }}
              detailTab={detailTab}
              visible={visible}
              onChangeDetailTab={() => {}}
              onBackToList={() => {}}
            />
          </V1Boundary>,
        );
      });
      await flush();
    };

    // Open Code tab first.
    await renderTab("code", true);
    await vi.waitFor(() => expect(getPullRequestDiff).toHaveBeenCalledTimes(1));
    const codePanel = container.querySelector<HTMLElement>("[data-pr-code-tab-panel]");
    expect(codePanel).not.toBeNull();
    expect(codePanel?.getAttribute("data-pr-code-tab-panel")).toBe("visible");
    expect(codePanel?.getAttribute("aria-hidden")).toBeNull();

    // Switch to Summary tab: Code panel stays mounted off-flow (not display:none, so scrollTop survives).
    await renderTab("summary", true);
    const hiddenPanel = container.querySelector<HTMLElement>("[data-pr-code-tab-panel]");
    expect(hiddenPanel).toBe(codePanel);
    expect(hiddenPanel?.getAttribute("data-pr-code-tab-panel")).toBe("hidden");
    expect(hiddenPanel?.getAttribute("aria-hidden")).toBe("true");
    expect(hiddenPanel?.hasAttribute("inert")).toBe(true);

    // Hide the whole right-panel tab (visible=false) and bring it back to Code: still no re-fetch!
    await renderTab("code", false);
    await renderTab("code", true);
    expect(container.querySelector<HTMLElement>("[data-pr-code-tab-panel]")).toBe(codePanel);
    expect(codePanel?.getAttribute("data-pr-code-tab-panel")).toBe("visible");
    expect(codePanel?.hasAttribute("inert")).toBe(false);
    expect(getPullRequestDiff).toHaveBeenCalledTimes(1);
  });
});
